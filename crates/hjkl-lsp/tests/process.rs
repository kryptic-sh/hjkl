//! Servers that are real child processes, here shell scripts.
#![cfg(unix)]

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::{
    Duration,
    Instant,
};

use hjkl_lsp::{
    LspConfig,
    LspEvent,
    LspManager,
    Server,
    ServerConfig,
    ServerKey,
};

/// Bounds every wait. `a_server_that_exits_at_the_end_of_its_input_is_not_killed`
/// also needs its server to exit within `Server::shutdown`'s grace period.
const DEADLINE: Duration = Duration::from_secs(20);

/// A server that answers `initialize` with no capabilities, then runs `then`,
/// in which `$0` is `log`.
fn shell_server(then: &str, log: &Path) -> ServerConfig {
    let answer = r#"{"jsonrpc":"2.0","id":0,"result":{"capabilities":{}}}"#;
    ServerConfig {
        command: "sh".to_string(),
        args: vec![
            "-c".to_string(),
            format!(r#"printf 'Content-Length: %s\r\n\r\n%s' "$1" "$2"; {then}"#),
            log.display().to_string(),
            answer.len().to_string(),
            answer.to_string(),
        ],
        root_markers: Vec::new(),
        shutdown_idle_after_secs: 0,
        initialization_options: None,
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_server_that_exits_at_the_end_of_its_input_is_not_killed() {
    let dir = tempfile::tempdir().unwrap();
    let config = shell_server("exec cat > /dev/null", &dir.path().join("unused"));
    let key = ServerKey {
        language: "rust".to_string(),
        root: dir.path().to_path_buf(),
    };
    let (evt_tx, evt_rx) = crossbeam_channel::unbounded::<LspEvent>();
    let server = tokio::time::timeout(DEADLINE, Server::spawn(key, &config, evt_tx))
        .await
        .expect("spawn timed out")
        .expect("spawn failed");

    tokio::time::timeout(DEADLINE, server.shutdown())
        .await
        .expect("shutdown timed out");

    let status = evt_rx
        .try_iter()
        .find_map(|event| match event {
            LspEvent::ServerExited { status, .. } => Some(status),
            _ => None,
        })
        .expect("shutdown returns after the exit is reported");
    assert!(status.success(), "the server was killed: {status}");
}

/// A manager with one buffer attached to a `shell_server`, and that server's
/// key once it is initialized.
fn attached(then: &str, dir: &Path) -> (LspManager, ServerKey) {
    let config = LspConfig {
        enabled: true,
        servers: HashMap::from([(
            "rust".to_string(),
            shell_server(then, &dir.join("received")),
        )]),
    };
    let manager = LspManager::spawn(config);
    attach(&manager, dir);
    let key = wait_for(&manager, "the server to start", |event| match event {
        LspEvent::ServerInitialized { key, .. } => Some(key),
        _ => None,
    });
    (manager, key)
}

fn attach(manager: &LspManager, dir: &Path) {
    manager.attach_buffer(1, &dir.join("main.rs"), "rust", Arc::new(String::new()));
}

/// The first event `pick` accepts. Events before it are dropped.
fn wait_for<T>(manager: &LspManager, what: &str, pick: impl Fn(LspEvent) -> Option<T>) -> T {
    let deadline = Instant::now() + DEADLINE;
    loop {
        if let Some(found) = manager.try_recv_event().and_then(&pick) {
            return found;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn an_exit_of_a_replaced_server_leaves_the_new_one_its_buffers() {
    let dir = tempfile::tempdir().unwrap();
    let (manager, key) = attached(r#"exec cat >> "$0""#, dir.path());

    manager.detach_buffer(1);
    attach(&manager, dir.path());
    wait_for(&manager, "the old server's exit", |event| {
        matches!(event, LspEvent::ServerExited { .. }).then_some(())
    });
    wait_for(&manager, "the new server to start", |event| {
        matches!(event, LspEvent::ServerInitialized { .. }).then_some(())
    });
    // What a host does on that exit.
    manager.server_exited(key);
    // Sent only for a buffer the runtime still holds.
    manager.send_request(1, 1, "test/after", serde_json::Value::Null);

    let log = dir.path().join("received");
    let deadline = Instant::now() + DEADLINE;
    while !std::fs::read_to_string(&log)
        .unwrap_or_default()
        .contains("test/after")
    {
        assert!(
            Instant::now() < deadline,
            "the new server never got the request"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    manager.shutdown();
}

#[test]
fn a_server_that_exits_by_itself_is_replaced_at_the_next_attach() {
    let dir = tempfile::tempdir().unwrap();
    let (manager, key) = attached("exit 0", dir.path());

    wait_for(&manager, "the server's exit", |event| {
        matches!(event, LspEvent::ServerExited { .. }).then_some(())
    });
    manager.server_exited(key);
    // Ignored for a buffer the runtime still holds.
    attach(&manager, dir.path());

    wait_for(&manager, "a second server to start", |event| {
        matches!(event, LspEvent::ServerInitialized { .. }).then_some(())
    });
    manager.shutdown();
}
