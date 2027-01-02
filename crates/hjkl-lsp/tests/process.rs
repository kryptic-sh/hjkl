//! Servers that are real child processes, here shell scripts.
#![cfg(unix)]

use std::path::Path;
use std::time::Duration;

use hjkl_lsp::{
    LspEvent,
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
