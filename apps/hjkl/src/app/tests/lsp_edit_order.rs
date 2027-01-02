//! The text a server's edits leave: where several meet, and past the end of a
//! line or of the file.

use super::*;

/// An edit of row 0: start column, end column, new text.
type Edit = (u32, u32, &'static str);

fn text_edit((start, end, new_text): Edit) -> lsp_types::TextEdit {
    lsp_types::TextEdit {
        range: lsp_types::Range::new(
            lsp_types::Position::new(0, start),
            lsp_types::Position::new(0, end),
        ),
        new_text: new_text.to_string(),
    }
}

/// A file holding `content`, opened in an app.
fn file_app(content: &str) -> (tempfile::TempDir, std::path::PathBuf, App) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("order.txt");
    std::fs::write(&path, content).unwrap();
    let app = App::new(Some(path.clone()), false, None, None).unwrap();
    (dir, path, app)
}

fn first_line(app: &App) -> String {
    rope_to_lines_vec(&app.active_editor().buffer().rope())[0].clone()
}

/// The line left by a workspace edit holding one document entry per item of
/// `entries`, all naming the same file.
fn through_workspace_edit(entries: &[&[Edit]]) -> String {
    let (_dir, path, mut app) = file_app("abcdef\n");
    let uri: lsp_types::Uri = file_url(&path).parse().expect("valid file URI");
    let documents = entries
        .iter()
        .map(|edits| lsp_types::TextDocumentEdit {
            text_document: lsp_types::OptionalVersionedTextDocumentIdentifier {
                uri: uri.clone(),
                version: None,
            },
            edits: edits
                .iter()
                .map(|&e| lsp_types::OneOf::Left(text_edit(e)))
                .collect(),
        })
        .collect();
    let edit = lsp_types::WorkspaceEdit {
        document_changes: Some(lsp_types::DocumentChanges::Edits(documents)),
        ..Default::default()
    };
    app.apply_workspace_edit(edit, &hjkl_lsp::PositionEncoding::Utf8.into())
        .expect("apply failed");
    first_line(&app)
}

/// The line left by a formatting response holding `edits`.
fn through_format(edits: &[Edit]) -> String {
    let (_dir, _path, mut app) = file_app("abcdef\n");
    let edits: Vec<_> = edits.iter().map(|&e| text_edit(e)).collect();
    let pending = LspPendingRequest::Format {
        buffer_id: app.active().buffer_id as hjkl_lsp::BufferId,
        range: None,
        basis: app.lsp_edit_basis(hjkl_lsp::PositionEncoding::Utf8),
    };
    app.handle_lsp_response(pending, Ok(serde_json::to_value(&edits).unwrap()));
    first_line(&app)
}

/// Both ways of applying `edits` must leave `want`.
#[track_caller]
fn assert_edits_leave(edits: &[Edit], want: &str) {
    assert_eq!(
        (through_workspace_edit(&[edits]), through_format(edits)),
        (want.to_string(), want.to_string()),
        "(workspace edit, format) of {edits:?}"
    );
}

#[test]
fn inserts_at_one_position_appear_in_array_order() {
    assert_edits_leave(&[(3, 3, "X"), (3, 3, "Y")], "abcXYdef");
}

#[test]
fn an_insert_where_a_replacement_ends_follows_the_replacement_text() {
    assert_edits_leave(&[(1, 3, "R"), (3, 3, "I")], "aRIdef");
    assert_edits_leave(&[(3, 3, "I"), (1, 3, "R")], "aRIdef");
}

#[test]
fn an_insert_where_a_deletion_ends_lands_at_the_deleted_range() {
    assert_edits_leave(&[(1, 3, ""), (3, 3, "I")], "aIdef");
    assert_edits_leave(&[(3, 3, "I"), (1, 3, "")], "aIdef");
}

#[test]
fn an_insert_where_a_replacement_starts_precedes_the_replacement_text() {
    assert_edits_leave(&[(3, 3, "I"), (3, 5, "R")], "abcIRf");
    assert_edits_leave(&[(3, 5, "R"), (3, 3, "I")], "abcIRf");
}

#[test]
fn inserts_before_a_replacement_at_one_position_keep_their_array_order() {
    assert_edits_leave(&[(3, 3, "1"), (3, 3, "2"), (3, 5, "R")], "abc12Rf");
}

#[test]
fn inserts_from_two_entries_for_one_file_keep_the_entry_order() {
    assert_eq!(
        through_workspace_edit(&[&[(3, 3, "X")], &[(3, 3, "Y")]]),
        "abcXYdef"
    );
}

/// An edit from `(row, column)` to `(row, column)`.
type Span = ((u32, u32), (u32, u32), &'static str);

/// The buffer rows left by formatting a file holding `content` with `edits`.
fn rows_after_format(content: &str, edits: &[Span]) -> Vec<String> {
    rope_to_lines_vec(
        &app_after_format(content, edits)
            .active_editor()
            .buffer()
            .rope(),
    )
}

/// The buffer text left by formatting a file holding `content` with `edits`,
/// line endings included.
fn text_after_format(content: &str, edits: &[Span]) -> String {
    app_after_format(content, edits)
        .active_editor()
        .buffer()
        .as_string()
}

/// A file holding `content`, opened and then formatted with `edits`.
fn app_after_format(content: &str, edits: &[Span]) -> App {
    let (_dir, _path, mut app) = file_app(content);
    let edits: Vec<_> = edits
        .iter()
        .map(|&(start, end, new_text)| lsp_types::TextEdit {
            range: lsp_types::Range::new(
                lsp_types::Position::new(start.0, start.1),
                lsp_types::Position::new(end.0, end.1),
            ),
            new_text: new_text.to_string(),
        })
        .collect();
    let pending = LspPendingRequest::Format {
        buffer_id: app.active().buffer_id as hjkl_lsp::BufferId,
        range: None,
        basis: app.lsp_edit_basis(hjkl_lsp::PositionEncoding::Utf8),
    };
    app.handle_lsp_response(pending, Ok(serde_json::to_value(&edits).unwrap()));
    app
}

#[test]
fn an_insert_past_a_line_end_follows_a_replacement_reaching_past_it() {
    assert_edits_leave(&[(3, 99, "LONGER"), (7, 7, "I")], "abcLONGERI");
}

#[test]
fn an_insert_past_a_line_end_survives_a_deletion_reaching_past_it() {
    assert_edits_leave(&[(3, 50, ""), (60, 60, "I")], "abcI");
}

#[test]
fn inserts_past_a_line_end_keep_their_array_order() {
    assert_edits_leave(&[(99, 99, "X"), (6, 6, "Y")], "abcdefXY");
}

#[test]
fn an_inverted_range_inserts_at_its_start() {
    assert_edits_leave(&[(4, 2, "I")], "abcdIef");
}

#[test]
fn a_whole_document_replacement_counting_the_final_newline_adds_no_row() {
    assert_eq!(
        rows_after_format("a\nb\n", &[((0, 0), (2, 0), "A\nB\n")]),
        ["A", "B"]
    );
}

#[test]
fn an_insert_after_the_final_newline_starts_a_row() {
    assert_eq!(
        rows_after_format("a\nb\n", &[((2, 0), (2, 0), "c\n")]),
        ["a", "b", "c"]
    );
}

#[test]
fn deleting_the_last_line_with_its_newline_leaves_no_empty_row() {
    assert_eq!(rows_after_format("a\nb\n", &[((1, 0), (2, 0), "")]), ["a"]);
}

#[test]
fn a_whole_document_replacement_of_crlf_text_leaves_what_loading_it_would() {
    let text = text_after_format("a\r\nb\r\n", &[((0, 0), (2, 0), "A\r\nB\r\n")]);
    // Loading drops the file's final `\n` and nothing else.
    assert_eq!(text, "A\r\nB\r");
}

#[test]
fn a_deletion_past_a_crlf_line_end_keeps_the_line_break() {
    let text = text_after_format("ab\r\ncd\r\n", &[((0, 2), (0, 99), "")]);
    assert_eq!(text, "ab\r\ncd\r");
}

#[test]
fn an_insert_past_a_crlf_line_end_stays_before_the_carriage_return() {
    // Column 3 is between the `\r` and the `\n`.
    for column in [3, 99] {
        let text = text_after_format("ab\r\ncd\r\n", &[((0, column), (0, column), "X")]);
        assert_eq!(text, "abX\r\ncd\r", "column {column}");
    }
}

#[test]
fn an_edit_of_mixed_line_endings_keeps_every_break() {
    let text = text_after_format("a\rb\r\nc\n", &[((1, 99), (1, 99), "X")]);
    assert_eq!(text, "a\rbX\r\nc");
}

#[test]
fn a_replacement_of_an_empty_crlf_file_adds_no_row() {
    let text = text_after_format("\r\n", &[((0, 0), (1, 0), "A\r\n")]);
    assert_eq!(text, "A\r");
}

#[test]
fn a_newline_added_to_a_file_ending_without_one_adds_no_row() {
    assert_eq!(
        rows_after_format("a\nb", &[((1, 1), (1, 1), "\n")]),
        ["a", "b"]
    );
}

#[test]
fn a_saved_file_counts_the_newline_its_save_added() {
    let (_dir, path, mut app) = file_app("a");
    app.dispatch_ex("w");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "a\n");
    let edits = vec![lsp_types::TextEdit {
        range: lsp_types::Range::new(
            lsp_types::Position::new(1, 0),
            lsp_types::Position::new(1, 0),
        ),
        new_text: "b\n".to_string(),
    }];
    let pending = LspPendingRequest::Format {
        buffer_id: app.active().buffer_id as hjkl_lsp::BufferId,
        range: None,
        basis: app.lsp_edit_basis(hjkl_lsp::PositionEncoding::Utf8),
    };

    app.handle_lsp_response(pending, Ok(serde_json::to_value(&edits).unwrap()));

    assert_eq!(
        rope_to_lines_vec(&app.active_editor().buffer().rope()),
        ["a", "b"]
    );
}
