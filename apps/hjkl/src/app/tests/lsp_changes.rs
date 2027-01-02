//! The changes a language server is sent leave it with the buffer's text.
//!
//! The server is the shell script of [`super::lsp_final_newline`].

use super::lsp_final_newline::Wire;

/// Write a one-line file named `name` beside the one `wire` opened.
fn line_file(wire: &Wire, name: &str) -> std::path::PathBuf {
    let path = wire.dir.path().join(name);
    std::fs::write(&path, "read\n").unwrap();
    path
}

#[test]
fn a_read_after_a_substitute_on_one_line_sends_both() {
    let mut wire = Wire::open("a\nold\nb\nc\n");
    let path = line_file(&wire, "read.txt");

    wire.app
        .dispatch_ex(&format!("2s/old/new/ | 0r {}", path.display()));

    assert_eq!(wire.server_text(), "read\na\nnew\nb\nc\n");
}

#[test]
fn an_undo_of_a_change_not_yet_sent_leaves_the_server_in_step() {
    let mut wire = Wire::open("a\nb\nc\n");
    let path = line_file(&wire, "read.txt");

    wire.app
        .dispatch_ex(&format!("0r {} | undo", path.display()));

    assert_eq!(wire.server_text(), "a\nb\nc\n");
}

#[test]
fn several_undo_steps_at_once_send_every_difference() {
    let mut wire = Wire::open("a\nb\nc\n");
    let path = line_file(&wire, "read.txt");
    for _ in 0..2 {
        wire.app.dispatch_ex(&format!("0r {}", path.display()));
    }

    wire.app.dispatch_ex("earlier 2");

    assert_eq!(wire.server_text(), "a\nb\nc\n");
}

#[test]
fn an_undo_of_a_sent_change_is_sent_as_a_change() {
    let mut wire = Wire::open("a\nb\nc\n");
    let path = line_file(&wire, "read.txt");
    wire.app.dispatch_ex(&format!("0r {}", path.display()));

    wire.app.dispatch_ex("undo");

    assert_eq!(wire.server_text(), "a\nb\nc\n");
    let messages = wire.received();
    let change = messages
        .iter()
        .rfind(|m| m["method"] == "textDocument/didChange")
        .expect("the undo was sent");
    assert!(change["params"]["contentChanges"][0].get("range").is_some());
}
