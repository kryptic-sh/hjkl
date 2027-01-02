//! Run-loop teardown and non-interactive swap recovery tests.

use super::super::server::run_with_io;
use super::*;
use rmpv::Value;

// ── run loop teardown (audit R2, fix 2) ────────────────────────────────

/// Regression: the nvim-api run loop used to `return Ok(0)` straight out
/// of `run` on every exit path (client closed stdin, protocol error, a
/// `should_quit` request) WITHOUT calling `app.shutdown()` — orphaning
/// any attached LSP server — or `app.cleanup_swaps_on_exit()` — leaving
/// stale swap files that trigger false recovery prompts next launch.
/// `run_with_io` (the testable body of `run`, parameterized over the
/// transport) must tear down on every exit path instead.
#[test]
fn test_run_with_io_shuts_down_lsp_on_stdin_eof() {
    let mut app = build_app(None).unwrap();
    app.lsp = Some(hjkl_lsp::LspManager::spawn(hjkl_lsp::LspConfig::default()));

    // An empty reader hits EOF on the very first read, exactly like a
    // client that closed stdin before sending anything.
    let mut reader: &[u8] = &[];
    let mut sink = std::io::sink();
    let result = run_with_io(&mut app, &mut reader, &mut sink);

    assert!(
        result.is_ok(),
        "stdin EOF must be a clean exit, got {result:?}"
    );
    assert!(
        app.lsp.is_none(),
        "run_with_io must call app.shutdown() on every exit path — \
         including stdin EOF — so an attached LSP server is never orphaned"
    );
}

/// Same regression, but for the `should_quit` exit path (a client sends
/// a request whose dispatch sets `exit_requested`, e.g. `nvim_command`
/// with `:q!`) rather than stdin EOF.
#[test]
fn test_run_with_io_shuts_down_lsp_on_quit_request() {
    let mut app = build_app(None).unwrap();
    app.lsp = Some(hjkl_lsp::LspManager::spawn(hjkl_lsp::LspConfig::default()));

    // One msgpack-rpc request: nvim_command(":q!") — msgid=1, no
    // trailing bytes, so the SECOND read (if the loop kept going) would
    // hit EOF anyway; the point is that should_quit's `break` must be
    // the path that exits, and teardown must still run.
    let req = Value::Array(vec![
        Value::from(0u64), // request
        Value::from(1u64), // msgid
        Value::from("nvim_command"),
        Value::Array(vec![Value::from("q!")]),
    ]);
    let mut bytes = Vec::new();
    rmpv::encode::write_value(&mut bytes, &req).unwrap();
    let mut reader: &[u8] = bytes.as_slice();
    let mut out = Vec::new();
    let result = run_with_io(&mut app, &mut reader, &mut out);

    assert!(
        result.is_ok(),
        "quit request must be a clean exit, got {result:?}"
    );
    assert!(
        app.lsp.is_none(),
        "run_with_io must call app.shutdown() on the should_quit exit path too"
    );
}

#[test]
fn non_interactive_nvim_api_keeps_dead_swap_intact_and_recovers_via_ex_recover() {
    let dir = tempfile::tempdir().unwrap();
    let file_path = dir.path().join("api_recover.txt");
    std::fs::write(&file_path, "on disk\n").unwrap();
    let canonical = std::fs::canonicalize(&file_path).unwrap();

    let mut app = build_app(None).unwrap();
    assert!(app.non_interactive);
    app.swap_root = hjkl_app::swap::SwapRoot::At(dir.path().join("swap"));

    let swap_path = hjkl_app::swap::swap_path_in(&app.swap_root, &canonical).unwrap();
    let header = hjkl_app::swap::SwapHeader {
        magic: hjkl_app::swap::SwapHeader::MAGIC,
        version: hjkl_app::swap::SwapHeader::VERSION,
        canonical_path: canonical.to_string_lossy().into_owned(),
        file_mtime_unix_ms: 0,
        write_time_unix_ms: hjkl_app::swap::now_unix_ms() + 10_000,
        cursor: (0, 2),
        writer_pid: 999_999_999,
    };
    hjkl_app::swap::write_swap(
        &swap_path,
        &header,
        &ropey::Rope::from_str("recovered via api"),
    )
    .unwrap();

    app.dispatch_ex(&format!("e {}", file_path.display()));

    assert!(
        app.pending_recovery.is_none(),
        "non-interactive mode must not set an unanswerable pending_recovery"
    );
    assert_eq!(
        hjkl_app::swap::read_swap(&swap_path).unwrap().1,
        "recovered via api",
        "declined swap must remain intact on disk"
    );
    let msgs: Vec<&str> = app.bus.history().map(|h| h.body.as_str()).collect();
    assert!(
        msgs.iter().any(|m| m.contains("E325")),
        "E325 warning must be emitted; got: {msgs:?}"
    );

    // Explicit `:recover` in `--nvim-api` applies recovery directly.
    app.dispatch_ex("recover");
    assert!(app.pending_recovery.is_none());
    assert_eq!(
        *app.active_editor().buffer().content_joined(),
        "recovered via api"
    );
}
