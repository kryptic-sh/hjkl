//! LSP requests built from rows the buffer does not have.
//!
//! A diagnostic or a window's cursor can be left past the last line. Such a
//! row is sent as kept.

use super::lsp::server_with_caps;
use super::*;

/// An app whose focused buffer is a Rust file holding `content`.
fn rust_app(content: &str) -> (App, std::path::PathBuf) {
    let mut app = App::new(None, false, None, None).unwrap();
    let path = tmp_path("hjkl_lsp_rows.rs");
    app.active_mut().filename = Some(path.clone());
    seed_buffer(&mut app, content);
    (app, path)
}

/// Publish one error diagnostic from `(0, 0)` to the start of `end_row`.
fn publish_from_top(app: &mut App, path: &std::path::Path, end_row: u32) {
    let params = pub_diags_params(
        &file_url(path),
        serde_json::json!([{
            "range": {
                "start": { "line": 0, "character": 0 },
                "end":   { "line": end_row, "character": 0 }
            },
            "severity": 1,
            "message": "spans rows"
        }]),
    );
    app.handle_publish_diagnostics(params, hjkl_lsp::PositionEncoding::Utf8);
}

/// An app whose window cursor is on row 5 of a buffer holding one line.
fn app_with_cursor_past_the_end() -> App {
    let (mut app, _) = rust_app("a\nb\nc\nd\ne\nf");
    app.active_editor_mut().jump_cursor(5, 0);
    BufferEdit::replace_all(app.slots[0].buffer_mut(), "a");
    assert_eq!(app.active_editor().buffer().cursor().row, 5);
    app
}

/// The cursor position recorded for the pending code-action request.
fn code_action_anchor(app: &App) -> Option<(usize, usize)> {
    app.lsp_pending.values().find_map(|p| match p {
        LspPendingRequest::CodeAction {
            anchor_row,
            anchor_col,
            ..
        } => Some((*anchor_row, *anchor_col)),
        _ => None,
    })
}

#[test]
fn a_code_action_request_takes_a_diagnostic_ending_past_the_last_line() {
    let (mut app, path) = rust_app("fn a() {}\nfn b() {}");
    server_with_caps(
        &mut app,
        "rust",
        serde_json::json!({ "codeActionProvider": true }),
    );
    publish_from_top(&mut app, &path, 10);
    app.active_editor_mut().jump_cursor(0, 3);

    app.lsp_code_actions();

    assert_eq!(code_action_anchor(&app), Some((0, 3)));
    app.shutdown();
}

#[test]
fn a_code_action_request_takes_a_diagnostic_whose_lines_were_deleted() {
    let (mut app, path) = rust_app("a\nb\nc\nd\ne\nf");
    server_with_caps(
        &mut app,
        "rust",
        serde_json::json!({ "codeActionProvider": true }),
    );
    publish_from_top(&mut app, &path, 5);
    seed_buffer(&mut app, "a");
    app.active_editor_mut().jump_cursor(0, 0);

    app.lsp_code_actions();

    assert_eq!(code_action_anchor(&app), Some((0, 0)));
    app.shutdown();
}

#[test]
fn a_code_action_request_takes_a_cursor_past_the_last_line() {
    let mut app = app_with_cursor_past_the_end();
    server_with_caps(
        &mut app,
        "rust",
        serde_json::json!({ "codeActionProvider": true }),
    );

    app.lsp_code_actions();

    assert_eq!(code_action_anchor(&app), Some((5, 0)));
    app.shutdown();
}

#[test]
fn a_rename_request_takes_a_cursor_past_the_last_line() {
    let mut app = app_with_cursor_past_the_end();
    server_with_caps(
        &mut app,
        "rust",
        serde_json::json!({ "renameProvider": true }),
    );

    app.lsp_rename("renamed".to_string());

    assert!(app.lsp_pending.values().any(|p| matches!(
        p,
        LspPendingRequest::Rename {
            anchor_row: 5,
            anchor_col: 0,
            ..
        }
    )));
    app.shutdown();
}

#[test]
fn a_position_request_takes_a_cursor_past_the_last_line() {
    let mut app = app_with_cursor_past_the_end();
    server_with_caps(
        &mut app,
        "rust",
        serde_json::json!({ "definitionProvider": true }),
    );

    app.lsp_goto_definition();

    assert!(
        app.lsp_pending
            .values()
            .any(|p| matches!(p, LspPendingRequest::GotoDefinition { origin: (5, 0), .. }))
    );
    app.shutdown();
}

#[test]
fn a_mouse_hover_request_takes_a_row_past_the_last_line() {
    let (mut app, _) = rust_app("a");
    server_with_caps(
        &mut app,
        "rust",
        serde_json::json!({ "hoverProvider": true }),
    );

    app.lsp_hover_at_doc(10, 0);

    assert!(app.lsp_pending.values().any(|p| matches!(
        p,
        LspPendingRequest::HoverAtMouse {
            origin: (10, 0),
            ..
        }
    )));
    app.shutdown();
}

#[test]
fn a_locations_picker_takes_the_largest_line_number() {
    let (mut app, path) = rust_app("a");
    let url = file_url(&path);
    let locations = vec![make_location(&url, 0, 0), make_location(&url, u32::MAX, 0)];
    let pending = LspPendingRequest::GotoDefinition {
        buffer_id: app.active().buffer_id as hjkl_lsp::BufferId,
        origin: (0, 0),
        encoding: hjkl_lsp::PositionEncoding::Utf8,
    };

    app.handle_lsp_response(pending, Ok(serde_json::to_value(&locations).unwrap()));

    assert!(app.picker.is_some());
}

#[test]
fn a_diagnostic_on_the_row_after_the_final_newline_shows_on_the_last_row() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("eof.rs");
    std::fs::write(&path, "a\nbc\n").unwrap();
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();
    let params = pub_diags_params(
        &file_url(&path),
        serde_json::json!([{
            "range": {
                "start": { "line": 2, "character": 0 },
                "end":   { "line": 2, "character": 0 }
            },
            "severity": 1,
            "message": "at the end of the file"
        }]),
    );

    app.handle_publish_diagnostics(params, hjkl_lsp::PositionEncoding::Utf8);

    let diag = &app.active().lsp_diags[0];
    assert_eq!((diag.start_row, diag.start_col), (1, 2));
    assert_eq!((diag.end_row, diag.end_col), (1, 2));
    assert_eq!(app.active().diag_signs_lsp[0].row, 1);
}
