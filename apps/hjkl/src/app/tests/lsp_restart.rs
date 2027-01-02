//! Restarting a language server, against the fake server of
//! [`lsp_final_newline`](super::lsp_final_newline).

use super::lsp_final_newline::Wire;
use super::*;

#[test]
fn a_restarted_server_is_sent_later_changes() {
    let mut wire = Wire::open("a\n");
    wire.app.restart_lsp();
    // The new server has its document, so the old one's exit is queued.
    wire.received();
    wire.app.drain_lsp_events();

    wire.insert(0, 1, "b");

    assert_eq!(wire.server_text(), "ab\n");
}

#[test]
fn a_restart_stops_the_server_other_buffers_share() {
    let mut wire = Wire::open("a\n");
    let other = wire.dir.path().join("other.rs");
    std::fs::write(&other, "b\n").unwrap();
    wire.app.open_new_slot(other.clone()).unwrap();
    wire.received();

    wire.app.restart_lsp();

    let messages = wire.received();
    let shutdown = messages
        .iter()
        .position(|m| m["method"] == "shutdown")
        .expect("the server is shut down");
    let reopened: Vec<_> = messages[shutdown..]
        .iter()
        .filter(|m| m["method"] == "textDocument/didOpen")
        .map(|m| m["params"]["textDocument"]["uri"].as_str().unwrap())
        .collect();
    assert_eq!(reopened, [file_url(&wire.path), file_url(&other)]);
}

#[test]
fn a_restart_stops_a_server_shared_with_a_buffer_whose_filetype_changed() {
    let mut wire = Wire::open("a\n");
    let other = wire.dir.path().join("other.rs");
    std::fs::write(&other, "b\n").unwrap();
    wire.app.dispatch_ex(&format!("e {}", other.display()));
    // No server is configured for it, and the buffer stays attached to this one.
    wire.app.dispatch_ex("set filetype=text");
    wire.app.dispatch_ex("bp");
    wire.received();

    wire.app.restart_lsp();

    let messages = wire.received();
    let shutdown = messages
        .iter()
        .position(|m| m["method"] == "shutdown")
        .expect("the server is shut down");
    let reopened: Vec<_> = messages[shutdown..]
        .iter()
        .filter(|m| m["method"] == "textDocument/didOpen")
        .map(|m| m["params"]["textDocument"]["uri"].as_str().unwrap())
        .collect();
    assert_eq!(reopened, [file_url(&wire.path)]);
}
