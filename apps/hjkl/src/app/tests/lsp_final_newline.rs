//! The text a language server is sent, which ends as a save would end it.
//!
//! A shell script stands in for the server and keeps what it receives.

use serde_json::Value;

use super::*;

/// Answers `initialize` with `$2`, which is `$1` bytes long, then appends all
/// it receives to `$0`.
const FAKE_SERVER: &str = r#"printf 'Content-Length: %s\r\n\r\n%s' "$1" "$2"; exec cat >> "$0""#;

/// An app on a Rust file with the fake server attached, which offers
/// incremental sync in UTF-8 and code actions. Dropping the app tells the
/// server to shut down without waiting for it; it reads end of input at the
/// latest when the test process exits.
pub(super) struct Wire {
    pub(super) dir: tempfile::TempDir,
    pub(super) path: std::path::PathBuf,
    log: std::path::PathBuf,
    pub(super) app: App,
    barriers: usize,
}

impl Wire {
    pub(super) fn open(content: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wire.rs");
        std::fs::write(&path, content).unwrap();
        let log = dir.path().join("received");
        let answer = r#"{"jsonrpc":"2.0","id":0,"result":{"capabilities":{"positionEncoding":"utf-8","textDocumentSync":2,"codeActionProvider":true}}}"#;
        let server = hjkl_lsp::ServerConfig {
            command: "sh".to_string(),
            args: vec![
                "-c".to_string(),
                FAKE_SERVER.to_string(),
                log.display().to_string(),
                answer.len().to_string(),
                answer.to_string(),
            ],
            root_markers: Vec::new(),
            shutdown_idle_after_secs: 0,
            initialization_options: None,
        };
        let config = hjkl_lsp::LspConfig {
            enabled: true,
            servers: std::collections::HashMap::from([("rust".to_string(), server)]),
        };
        let mut app = App::new(Some(path.clone()), false, None, None).unwrap();
        app.config.lsp = config.clone();
        let mut app = app.with_lsp(hjkl_lsp::LspManager::spawn(config));

        // The capabilities decide how changes are sent.
        let deadline = Instant::now() + Duration::from_secs(20);
        while app.lsp_state.is_empty() {
            assert!(Instant::now() < deadline, "the fake server never answered");
            std::thread::sleep(Duration::from_millis(10));
            app.drain_lsp_events();
        }
        Self {
            dir,
            path,
            log,
            app,
            barriers: 0,
        }
    }

    /// Every message the server has received so far. Commands reach it in the
    /// order they are sent, so a request sent now marks the end of them.
    pub(super) fn received(&mut self) -> Vec<Value> {
        self.barriers += 1;
        let barrier = format!("test/barrier{}", self.barriers);
        let buffer_id = self.app.active().buffer_id as hjkl_lsp::BufferId;
        self.app
            .lsp
            .as_ref()
            .unwrap()
            .send_request(0, buffer_id, &barrier, Value::Null);
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let mut messages = frames(&std::fs::read(&self.log).unwrap_or_default());
            if let Some(end) = messages
                .iter()
                .position(|m| m["method"] == barrier.as_str())
            {
                messages.truncate(end);
                return messages;
            }
            assert!(Instant::now() < deadline, "{barrier} never arrived");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// The document the server holds.
    pub(super) fn server_text(&mut self) -> String {
        let mut text = String::new();
        for message in self.received() {
            let params = &message["params"];
            match message["method"].as_str() {
                Some("textDocument/didOpen") => {
                    text = params["textDocument"]["text"].as_str().unwrap().to_string();
                }
                Some("textDocument/didChange") => {
                    for change in params["contentChanges"].as_array().unwrap() {
                        apply(&mut text, change);
                    }
                }
                _ => {}
            }
        }
        text
    }

    fn buffer_text(&self) -> String {
        self.app.active_editor().buffer().as_string()
    }

    fn edit(&mut self, edit: hjkl_buffer::Edit) {
        self.app.active_editor_mut().mutate_edit(edit);
        self.app.settle();
    }

    pub(super) fn insert(&mut self, row: usize, col: usize, text: &str) {
        self.edit(hjkl_buffer::Edit::InsertStr {
            at: hjkl_buffer::Position::new(row, col),
            text: text.to_string(),
        });
    }

    fn delete(&mut self, start: (usize, usize), end: (usize, usize)) {
        self.edit(hjkl_buffer::Edit::DeleteRange {
            start: hjkl_buffer::Position::new(start.0, start.1),
            end: hjkl_buffer::Position::new(end.0, end.1),
            kind: hjkl_buffer::MotionKind::Char,
        });
    }

    /// Answer a formatting request with `edits`.
    fn format(&mut self, edits: &[lsp_types::TextEdit]) {
        let pending = LspPendingRequest::Format {
            buffer_id: self.app.active().buffer_id as hjkl_lsp::BufferId,
            range: None,
            basis: self.app.lsp_edit_basis(hjkl_lsp::PositionEncoding::Utf8),
        };
        self.app
            .handle_lsp_response(pending, Ok(serde_json::to_value(edits).unwrap()));
    }

    /// A formatter that ends the document it was sent with `line_break`.
    fn format_adding_a_final_newline(&mut self, line_break: &str) {
        let text = self.server_text();
        let end = end_of(&text);
        let edits: Vec<_> = (!text.ends_with('\n'))
            .then(|| lsp_types::TextEdit {
                range: lsp_types::Range::new(end, end),
                new_text: line_break.to_string(),
            })
            .into_iter()
            .collect();
        self.format(&edits);
    }

    /// The same formatter, answering with the whole document.
    fn format_rewriting_with_a_final_newline(&mut self, line_break: &str) {
        let text = self.server_text();
        let range = lsp_types::Range::new(lsp_types::Position::new(0, 0), end_of(&text));
        let new_text = if text.ends_with('\n') {
            text
        } else {
            text + line_break
        };
        self.format(&[lsp_types::TextEdit { range, new_text }]);
    }
}

/// The complete messages in `bytes`.
fn frames(mut bytes: &[u8]) -> Vec<Value> {
    let mut messages = Vec::new();
    while let Some(head) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
        let length: usize = std::str::from_utf8(&bytes[..head])
            .ok()
            .and_then(|h| h.strip_prefix("Content-Length: "))
            .and_then(|n| n.parse().ok())
            .expect("a frame header");
        let Some(body) = bytes.get(head + 4..head + 4 + length) else {
            break;
        };
        messages.push(serde_json::from_slice(body).unwrap());
        bytes = &bytes[head + 4 + length..];
    }
    messages
}

/// Apply one `contentChanges` entry, as a server does.
fn apply(text: &mut String, change: &Value) {
    let new_text = change["text"].as_str().unwrap();
    match change.get("range") {
        None => *text = new_text.to_string(),
        Some(range) => {
            let start = offset(text, &range["start"]);
            let end = offset(text, &range["end"]);
            text.replace_range(start..end, new_text);
        }
    }
}

/// The byte a UTF-8 position names. Lines end at `\n`, `\r\n` or `\r`.
fn offset(text: &str, position: &Value) -> usize {
    let mut at = 0;
    for _ in 0..position["line"].as_u64().unwrap() {
        let found = text[at..]
            .find(['\n', '\r'])
            .expect("a position inside the text");
        at += found;
        at += if text[at..].starts_with("\r\n") { 2 } else { 1 };
    }
    at + position["character"].as_u64().unwrap() as usize
}

/// The position after the last byte of `text`.
fn end_of(text: &str) -> lsp_types::Position {
    let breaks = text.replace("\r\n", "\n").replace('\r', "\n");
    let line = breaks.matches('\n').count();
    let last = breaks.rsplit('\n').next().unwrap_or_default();
    lsp_types::Position::new(line as u32, last.len() as u32)
}

#[test]
fn the_opened_document_ends_in_the_newline_a_save_adds() {
    for (content, want) in [("a\nb\n", "a\nb\n"), ("a\nb", "a\nb\n"), ("", "")] {
        let mut wire = Wire::open(content);
        assert_eq!(wire.server_text(), want, "opening {content:?}");
    }
}

#[test]
fn the_text_sent_in_full_and_before_a_save_ends_in_the_final_newline() {
    let mut wire = Wire::open("fn a() {}\n");

    // A raw edit queues no changes, so the whole text is sent.
    BufferEdit::replace_all(wire.app.active_editor_mut().buffer_mut(), "fn c() {}");
    wire.app.settle();
    assert_eq!(wire.server_text(), "fn c() {}\n");

    wire.app.dispatch_ex("w");
    let messages = wire.received();
    let save = messages
        .iter()
        .position(|m| m["method"] == "textDocument/didSave")
        .expect("a didSave");
    assert_eq!(
        messages[save - 1]["params"]["contentChanges"][0]["text"],
        "fn c() {}\n"
    );
}

#[test]
fn a_restarted_server_is_sent_the_final_newline() {
    let mut wire = Wire::open("a\n");
    wire.received();

    wire.app.restart_lsp();

    let opened: Vec<_> = wire
        .received()
        .iter()
        .filter(|m| m["method"] == "textDocument/didOpen")
        .map(|m| m["params"]["textDocument"]["text"].clone())
        .collect();
    assert_eq!(opened, ["a\n", "a\n"]);
}

#[test]
fn changes_at_the_end_of_the_text_leave_the_server_as_a_full_sync_would() {
    let mut wire = Wire::open("a\nb\n");
    #[track_caller]
    fn check(wire: &mut Wire) {
        let want = wire.buffer_text() + "\n";
        assert_eq!(wire.server_text(), want);
    }

    // Append a line, then delete it.
    wire.insert(1, 1, "\nc");
    check(&mut wire);
    wire.delete((1, 1), (2, 1));
    check(&mut wire);
    // Add an empty last row, then delete the last two rows' breaks.
    wire.insert(1, 1, "\n");
    check(&mut wire);
    wire.delete((0, 1), (2, 0));
    check(&mut wire);
    // Delete everything, then fill the buffer again.
    wire.delete((0, 0), (0, 1));
    check(&mut wire);
    wire.insert(0, 0, "x");
    check(&mut wire);

    assert!(
        wire.received()
            .iter()
            .any(|m| m["params"]["contentChanges"][0].get("range").is_some()),
        "changes at the end must still be sent as changes"
    );
}

#[test]
fn changes_at_the_end_of_crlf_text_leave_the_server_as_a_full_sync_would() {
    let mut wire = Wire::open("a\r\nb\r\n");
    #[track_caller]
    fn check(wire: &mut Wire) {
        let want = wire.buffer_text() + "\n";
        assert_eq!(wire.server_text(), want);
    }

    wire.insert(1, 1, "X");
    check(&mut wire);
    assert!(
        wire.received()
            .iter()
            .any(|m| m["params"]["contentChanges"][0].get("range").is_some()),
        "a change before the final break must be sent as a change"
    );
    // The buffer's empty row after the final `\r`.
    wire.insert(2, 0, "Y");
    check(&mut wire);
    wire.delete((2, 0), (2, 1));
    check(&mut wire);
}

#[test]
fn filling_and_emptying_an_empty_file_keeps_the_server_in_step() {
    let mut wire = Wire::open("");

    wire.insert(0, 0, "a");
    assert_eq!(wire.server_text(), "a\n");

    // Loaded with no lines, so an empty buffer saves as no bytes.
    wire.delete((0, 0), (0, 1));
    assert_eq!(wire.server_text(), "");
}

#[test]
fn changing_an_end_of_line_option_alone_resends_the_text() {
    let mut wire = Wire::open("a");
    assert_eq!(wire.server_text(), "a\n");

    wire.app.dispatch_ex("set nofixendofline");
    assert_eq!(wire.server_text(), "a");

    wire.app.dispatch_ex("set endofline");
    assert_eq!(wire.server_text(), "a\n");
}

#[test]
fn a_formatter_adding_a_final_newline_leaves_no_empty_row() {
    for (content, line_break, want) in
        [("a\nb\n", "\n", "a\nb"), ("a\r\nb\r\n", "\r\n", "a\r\nb\r")]
    {
        let mut wire = Wire::open(content);
        wire.format_adding_a_final_newline(line_break);
        assert_eq!(wire.buffer_text(), want, "formatting {content:?}");
    }
}

#[test]
fn a_formatter_returning_the_text_with_a_final_newline_leaves_no_empty_row() {
    for (content, line_break, want) in
        [("a\nb\n", "\n", "a\nb"), ("a\r\nb\r\n", "\r\n", "a\r\nb\r")]
    {
        let mut wire = Wire::open(content);
        wire.format_rewriting_with_a_final_newline(line_break);
        assert_eq!(wire.buffer_text(), want, "formatting {content:?}");
    }
}

#[test]
fn a_formatter_adding_a_newline_that_saves_omit_leaves_no_empty_row() {
    let mut wire = Wire::open("a\nb\n");
    wire.app.dispatch_ex("set noendofline nofixendofline");
    assert_eq!(wire.server_text(), "a\nb");

    wire.format_adding_a_final_newline("\n");

    assert_eq!(wire.buffer_text(), "a\nb");
}

#[test]
#[allow(clippy::mutable_key_type)] // lsp_types::Uri interns via Cell internally
fn a_file_a_workspace_edit_opens_takes_the_edit_as_the_disk_holds_it() {
    let mut wire = Wire::open("a\n");
    let other = wire.dir.path().join("other.rs");
    std::fs::write(&other, "a").unwrap();
    let end_of_a = lsp_types::Position::new(0, 1);
    let edit = lsp_types::WorkspaceEdit {
        changes: Some(std::collections::HashMap::from([(
            file_url(&other).parse::<lsp_types::Uri>().unwrap(),
            vec![lsp_types::TextEdit {
                range: lsp_types::Range::new(end_of_a, end_of_a),
                new_text: "\n".to_string(),
            }],
        )])),
        ..Default::default()
    };

    wire.app
        .apply_workspace_edit(edit, &hjkl_lsp::PositionEncoding::Utf8.into())
        .unwrap();

    let slot = wire
        .app
        .slots
        .iter()
        .find(|s| s.filename.as_deref() == Some(other.as_path()))
        .expect("the edit opens the file");
    assert_eq!(rope_to_lines_vec(&slot.buffer().rope()), ["a"]);
}

#[test]
fn a_code_action_sends_a_diagnostic_range_as_the_server_gave_it() {
    let mut wire = Wire::open("a\nbc\n");
    let range = serde_json::json!({
        "start": { "line": 1, "character": 0 },
        "end":   { "line": 2, "character": 0 }
    });
    let params = pub_diags_params(
        &file_url(&wire.path),
        serde_json::json!([{ "range": range, "severity": 1, "message": "to the end" }]),
    );
    wire.app
        .handle_publish_diagnostics(params, hjkl_lsp::PositionEncoding::Utf8);
    wire.app.active_editor_mut().jump_cursor(1, 0);

    wire.app.lsp_code_actions();

    let messages = wire.received();
    let request = messages
        .iter()
        .find(|m| m["method"] == "textDocument/codeAction")
        .expect("a code action request");
    assert_eq!(
        request["params"]["context"]["diagnostics"][0]["range"],
        range
    );
}
