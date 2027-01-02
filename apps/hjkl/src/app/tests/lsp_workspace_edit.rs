//! What a server's edit is checked for before it changes a buffer.

use std::path::{
    Path,
    PathBuf,
};

use super::*;

/// A replacement of columns `start..end` of row 0.
fn te(start: u32, end: u32, new_text: &str) -> lsp_types::TextEdit {
    lsp_types::TextEdit {
        range: lsp_types::Range::new(
            lsp_types::Position::new(0, start),
            lsp_types::Position::new(0, end),
        ),
        new_text: new_text.to_string(),
    }
}

fn document(
    path: &Path,
    version: Option<i32>,
    edits: Vec<lsp_types::TextEdit>,
) -> lsp_types::TextDocumentEdit {
    lsp_types::TextDocumentEdit {
        text_document: lsp_types::OptionalVersionedTextDocumentIdentifier {
            uri: file_url(path).parse().expect("valid file URI"),
            version,
        },
        edits: edits.into_iter().map(lsp_types::OneOf::Left).collect(),
    }
}

fn workspace_edit(documents: Vec<lsp_types::TextDocumentEdit>) -> lsp_types::WorkspaceEdit {
    lsp_types::WorkspaceEdit {
        document_changes: Some(lsp_types::DocumentChanges::Edits(documents)),
        ..Default::default()
    }
}

/// The basis of a request sent now.
fn basis(app: &App) -> crate::app::EditBasis {
    app.lsp_edit_basis(hjkl_lsp::PositionEncoding::Utf8)
}

/// Apply `edit` as the answer to a request sent just now.
fn apply(app: &mut App, edit: lsp_types::WorkspaceEdit) -> Result<usize, String> {
    let basis = basis(app);
    app.apply_workspace_edit(edit, &basis)
}

/// An edit replacing the first three columns of `path` with `new`.
fn rewrite(path: &Path, version: Option<i32>) -> lsp_types::WorkspaceEdit {
    workspace_edit(vec![document(path, version, vec![te(0, 3, "new")])])
}

/// Write `name` under `dir`, holding one row of `text`.
fn file(dir: &Path, name: &str, text: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, format!("{text}\n")).unwrap();
    path
}

fn open(path: &Path) -> App {
    App::new(Some(path.to_path_buf()), false, None, None).unwrap()
}

/// The first row of every buffer, in the order they were opened.
fn rows(app: &App) -> Vec<String> {
    app.slots
        .iter()
        .map(|slot| rope_to_lines_vec(&slot.buffer().rope())[0].clone())
        .collect()
}

fn type_at_start(app: &mut App, text: &str) {
    BufferEdit::insert_at(
        app.active_editor_mut().buffer_mut(),
        hjkl_engine::Pos::ORIGIN,
        text,
    );
    app.settle();
}

/// Run a server for `root`, so that files outside it are warned about.
fn workspace_at(app: &mut App, root: &Path) {
    app.lsp_state.insert(
        hjkl_lsp::ServerKey {
            language: "rust".into(),
            root: root.to_path_buf(),
        },
        crate::app::LspServerInfo {
            initialized: true,
            capabilities: serde_json::Value::Null,
        },
    );
}

fn warned_about(app: &App, name: &str) -> bool {
    app.bus
        .history()
        .any(|h| h.severity == hjkl_holler::Severity::Warn && h.body.contains(name))
}

#[test]
fn a_refused_file_leaves_the_files_before_it_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let first = file(dir.path(), "first.txt", "old");
    let second = file(dir.path(), "second.txt", "old");
    let mut app = open(&second);
    app.dispatch_ex("set nomodifiable");
    app.dispatch_ex(&format!("e {}", first.display()));

    let result = apply(
        &mut app,
        workspace_edit(vec![
            document(&first, None, vec![te(0, 3, "new")]),
            document(&second, None, vec![te(0, 3, "new")]),
        ]),
    );

    assert!(result.is_err());
    assert_eq!(rows(&app), ["old", "old"]);
}

#[test]
fn an_edit_inside_the_workspace_does_not_warn() {
    let root = tempfile::tempdir().unwrap();
    let path = file(root.path(), "inside.txt", "old");
    let mut app = open(&path);
    workspace_at(&mut app, root.path());

    apply(
        &mut app,
        workspace_edit(vec![document(&path, None, vec![te(0, 3, "new")])]),
    )
    .unwrap();

    assert!(!warned_about(&app, "inside.txt"));
}

#[cfg(unix)]
#[test]
fn a_symlink_leading_out_of_the_workspace_warns() {
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    file(outside.path(), "victim.txt", "old");
    std::os::unix::fs::symlink(outside.path(), root.path().join("linked")).unwrap();
    let path = root.path().join("linked").join("victim.txt");
    let mut app = App::new(None, false, None, None).unwrap();
    workspace_at(&mut app, root.path());

    apply(
        &mut app,
        workspace_edit(vec![document(&path, None, vec![te(0, 3, "new")])]),
    )
    .unwrap();

    assert!(warned_about(&app, "victim.txt"));
}

#[cfg(unix)]
#[test]
fn a_link_to_a_missing_file_outside_the_workspace_warns() {
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let link = root.path().join("dangling.txt");
    std::os::unix::fs::symlink(outside.path().join("missing.txt"), &link).unwrap();
    let mut app = App::new(None, false, None, None).unwrap();
    workspace_at(&mut app, root.path());

    apply(
        &mut app,
        workspace_edit(vec![document(&link, None, vec![te(0, 0, "new")])]),
    )
    .unwrap();

    assert!(warned_about(&app, "dangling.txt"));
}

#[cfg(unix)]
#[test]
fn a_workspace_reached_through_a_symlink_does_not_warn() {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("real");
    std::fs::create_dir(&real).unwrap();
    let path = file(&real, "inside.txt", "old");
    let root = dir.path().join("root");
    std::os::unix::fs::symlink(&real, &root).unwrap();
    let mut app = open(&path);
    workspace_at(&mut app, &root);

    apply(
        &mut app,
        workspace_edit(vec![document(&path, None, vec![te(0, 3, "new")])]),
    )
    .unwrap();

    assert!(!warned_about(&app, "inside.txt"));
}

#[test]
fn a_file_open_under_a_spelling_with_dots_is_edited_in_its_buffer() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("sub")).unwrap();
    let path = file(dir.path(), "dotted.txt", "old");
    let mut app = open(&dir.path().join("sub").join("..").join("dotted.txt"));

    apply(
        &mut app,
        workspace_edit(vec![document(&path, None, vec![te(0, 3, "new")])]),
    )
    .unwrap();

    assert_eq!(rows(&app), ["new"]);
}

#[cfg(unix)]
#[test]
fn two_names_of_one_file_are_one_change_to_its_buffer() {
    let dir = tempfile::tempdir().unwrap();
    let path = file(dir.path(), "real.txt", "one two");
    let link = dir.path().join("link.txt");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    let mut app = open(&path);

    let count = apply(
        &mut app,
        workspace_edit(vec![
            document(&link, None, vec![te(0, 3, "1")]),
            document(&path, None, vec![te(4, 7, "2")]),
        ]),
    );

    assert_eq!(count, Ok(1));
    assert_eq!(rows(&app), ["1 2"]);
}

#[cfg(unix)]
#[test]
fn a_goto_to_another_name_of_an_open_file_stays_in_its_buffer() {
    let dir = tempfile::tempdir().unwrap();
    let path = file(dir.path(), "real.txt", "old");
    let link = dir.path().join("link.txt");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    let mut app = open(&path);

    let pending = LspPendingRequest::GotoDefinition {
        buffer_id: app.active().buffer_id as hjkl_lsp::BufferId,
        origin: (0, 0),
        encoding: hjkl_lsp::PositionEncoding::Utf8,
    };
    let location = make_location(&file_url(&link), 0, 1);
    app.handle_lsp_response(pending, Ok(serde_json::to_value(location).unwrap()));

    assert_eq!(app.slots.len(), 1);
}

#[test]
fn a_rename_of_text_changed_since_the_request_changes_no_file() {
    let dir = tempfile::tempdir().unwrap();
    let typed = file(dir.path(), "typed.txt", "old");
    let other = file(dir.path(), "other.txt", "old");
    let mut app = open(&typed);
    let pending = LspPendingRequest::Rename {
        buffer_id: app.active().buffer_id as hjkl_lsp::BufferId,
        anchor_row: 0,
        anchor_col: 0,
        new_name: "new".to_string(),
        basis: basis(&app),
    };
    type_at_start(&mut app, "x");

    let edit = workspace_edit(vec![
        document(&other, None, vec![te(0, 3, "new")]),
        document(&typed, None, vec![te(0, 3, "new")]),
    ]);
    app.handle_lsp_response(pending, Ok(serde_json::to_value(edit).unwrap()));

    assert!(
        app.bus
            .last_body_or_empty()
            .contains("changed since the request")
    );
    assert_eq!(rows(&app), ["xold"]);
}

#[test]
fn a_format_of_text_changed_since_the_request_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = file(dir.path(), "typed.txt", "old");
    let mut app = open(&path);
    let pending = LspPendingRequest::Format {
        buffer_id: app.active().buffer_id as hjkl_lsp::BufferId,
        range: None,
        basis: basis(&app),
    };
    type_at_start(&mut app, "x");

    let edits = vec![te(0, 3, "new")];
    app.handle_lsp_response(pending, Ok(serde_json::to_value(edits).unwrap()));

    assert!(
        app.bus
            .last_body_or_empty()
            .contains("changed since the request")
    );
    assert_eq!(rows(&app), ["xold"]);
}

#[test]
fn a_picked_code_action_is_checked_against_the_text_at_its_request() {
    let dir = tempfile::tempdir().unwrap();
    let path = file(dir.path(), "typed.txt", "old");
    let mut app = open(&path);
    let pending = LspPendingRequest::CodeAction {
        buffer_id: app.active().buffer_id as hjkl_lsp::BufferId,
        anchor_row: 0,
        anchor_col: 0,
        basis: basis(&app),
    };
    let action = lsp_types::CodeActionOrCommand::CodeAction(lsp_types::CodeAction {
        title: "replace".to_string(),
        edit: Some(workspace_edit(vec![document(
            &path,
            None,
            vec![te(0, 3, "new")],
        )])),
        ..Default::default()
    });
    let actions = vec![action.clone(), action];
    app.handle_lsp_response(pending, Ok(serde_json::to_value(actions).unwrap()));
    type_at_start(&mut app, "x");

    app.picker_accept();

    assert!(
        app.bus
            .last_body_or_empty()
            .contains("changed since the request")
    );
    assert_eq!(rows(&app), ["xold"]);
}

#[test]
fn a_closed_picker_drops_the_code_actions_and_their_texts() {
    let dir = tempfile::tempdir().unwrap();
    let path = file(dir.path(), "closed.txt", "old");
    let mut app = open(&path);
    let pending = LspPendingRequest::CodeAction {
        buffer_id: app.active().buffer_id as hjkl_lsp::BufferId,
        anchor_row: 0,
        anchor_col: 0,
        basis: basis(&app),
    };
    let action = lsp_types::CodeActionOrCommand::CodeAction(lsp_types::CodeAction {
        title: "replace".to_string(),
        edit: Some(rewrite(&path, None)),
        ..Default::default()
    });
    let actions = vec![action.clone(), action];
    app.handle_lsp_response(pending, Ok(serde_json::to_value(actions).unwrap()));

    app.close_picker();

    assert!(app.pending_code_actions.is_empty());
    assert!(app.pending_code_actions_basis.is_empty());
}

#[test]
fn a_refused_format_says_it_is_one() {
    let dir = tempfile::tempdir().unwrap();
    let path = file(dir.path(), "format.txt", "old");
    let mut app = open(&path);
    let pending = LspPendingRequest::Format {
        buffer_id: app.active().buffer_id as hjkl_lsp::BufferId,
        range: None,
        basis: basis(&app),
    };

    let edits = vec![te(0, 3, "X"), te(1, 2, "Y")];
    app.handle_lsp_response(pending, Ok(serde_json::to_value(edits).unwrap()));

    assert!(app.bus.last_body_or_empty().starts_with("LSP format: "));
    assert_eq!(rows(&app), ["old"]);
}

#[test]
fn unsaved_text_of_a_file_no_request_saw_is_not_edited() {
    let dir = tempfile::tempdir().unwrap();
    let path = file(dir.path(), "late.txt", "old");
    let mut app = open(&path);
    type_at_start(&mut app, "x");

    let result = app.apply_workspace_edit(
        rewrite(&path, None),
        &hjkl_lsp::PositionEncoding::Utf8.into(),
    );

    assert!(result.is_err());
    assert_eq!(rows(&app), ["xold"]);
}

#[test]
fn a_file_written_since_the_request_and_not_open_at_it_is_not_edited() {
    let dir = tempfile::tempdir().unwrap();
    let path = file(dir.path(), "open.txt", "old");
    let later = file(dir.path(), "later.txt", "old");
    let mut app = open(&path);
    let basis = basis(&app);
    std::fs::File::options()
        .write(true)
        .open(&later)
        .unwrap()
        .set_modified(std::time::SystemTime::now() + Duration::from_secs(60))
        .unwrap();

    let result = app.apply_workspace_edit(rewrite(&later, None), &basis);

    assert!(result.unwrap_err().contains("written since the request"));
    assert_eq!(rows(&app), ["old", "old"]);
}

/// An app on `requester.txt` with `target.txt`, holding unsaved text, in a
/// buffer that is not focused.
fn with_a_modified_target(dir: &Path) -> (App, PathBuf, PathBuf) {
    let requester = file(dir, "requester.txt", "old");
    let target = file(dir, "target.txt", "old");
    let mut app = open(&requester);
    let idx = app.open_new_slot(target.clone()).unwrap();
    BufferEdit::insert_at(app.slots[idx].buffer_mut(), hjkl_engine::Pos::ORIGIN, "x");
    app.settle();
    (app, requester, target)
}

#[test]
fn unsaved_text_the_answering_server_did_not_hold_is_not_edited() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, requester, target) = with_a_modified_target(dir.path());
    let basis = basis(&app).server_holds(&[(&requester, 1)]);

    let result = app.apply_workspace_edit(rewrite(&target, None), &basis);

    assert!(result.unwrap_err().contains("did not see"));
    assert_eq!(rows(&app), ["old", "xold"]);
}

#[test]
fn a_save_since_the_request_does_not_hide_unsaved_text_a_server_did_not_hold() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, requester, target) = with_a_modified_target(dir.path());
    let basis = basis(&app).server_holds(&[(&requester, 1)]);
    app.dispatch_ex("wall");

    let result = app.apply_workspace_edit(rewrite(&target, None), &basis);

    assert!(result.unwrap_err().contains("did not see"));
    assert_eq!(rows(&app), ["old", "xold"]);
}

#[test]
fn unsaved_text_the_answering_server_held_is_edited() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _, target) = with_a_modified_target(dir.path());
    let basis = basis(&app).server_holds(&[(&target, 2)]);

    let result = app.apply_workspace_edit(rewrite(&target, Some(2)), &basis);

    assert_eq!(result, Ok(1));
    assert_eq!(rows(&app), ["old", "newd"]);
}

#[test]
fn a_version_is_compared_only_with_what_the_answering_server_held() {
    let dir = tempfile::tempdir().unwrap();
    let path = file(dir.path(), "versioned.txt", "old");
    let mut app = open(&path);
    let held = basis(&app).server_holds(&[(&path, 4)]);
    let not_held = basis(&app).server_holds(&[]);

    let result = app.apply_workspace_edit(rewrite(&path, Some(0)), &held);
    assert!(result.unwrap_err().contains("another version"));
    assert_eq!(rows(&app), ["old"]);

    // A server that did not hold the file counts for itself.
    let result = app.apply_workspace_edit(rewrite(&path, Some(0)), &not_held);
    assert_eq!(result, Ok(1));
    assert_eq!(rows(&app), ["new"]);
}

#[test]
fn unsaved_text_of_the_asking_buffer_is_not_edited_unless_the_server_held_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = file(dir.path(), "closed-on-server.txt", "old");
    let mut app = open(&path);
    type_at_start(&mut app, "x");
    let basis = basis(&app).server_holds(&[]);

    let result = app.apply_workspace_edit(rewrite(&path, None), &basis);

    assert!(result.unwrap_err().contains("did not see"));
    assert_eq!(rows(&app), ["xold"]);
}

#[test]
fn a_buffer_differing_from_the_one_the_server_holds_is_not_edited() {
    let dir = tempfile::tempdir().unwrap();
    let path = file(dir.path(), "twice.txt", "old");
    let mut app = open(&path);
    app.dispatch_ex(&format!("tabnew {}", path.display()));
    BufferEdit::insert_at(app.slots[0].buffer_mut(), hjkl_engine::Pos::ORIGIN, "x");
    app.settle();
    // The server holds the text of the first buffer; the second asks.
    let basis = basis(&app).server_holds(&[(&path, 2)]);

    let result = app.apply_workspace_edit(rewrite(&path, None), &basis);

    assert!(result.unwrap_err().contains("the language server holds"));
    assert_eq!(rows(&app), ["xold", "old"]);
}

/// A Rust app of `content` whose server can hover, in a view 20 columns by 10
/// rows, with a change that no settle has sent.
fn hover_app(content: &str) -> (tempfile::TempDir, App) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hover.rs");
    std::fs::write(&path, content).unwrap();
    let mut app = open(&path);
    super::lsp::server_with_caps(
        &mut app,
        "rust",
        serde_json::json!({ "hoverProvider": true }),
    );
    let vp = app.active_editor_mut().host_mut().viewport_mut();
    vp.width = 20;
    vp.height = 10;
    vp.text_width = 20;
    app.active_editor_mut().set_viewport_height(10);
    BufferEdit::insert_at(
        app.active_editor_mut().buffer_mut(),
        hjkl_engine::Pos::ORIGIN,
        "x",
    );
    (dir, app)
}

/// The top row and left column of the focused view.
fn view_origin(app: &App) -> (usize, usize) {
    let vp = app.active_editor().host().viewport();
    (vp.top_row, vp.top_col)
}

#[test]
fn a_mouse_hover_leaves_a_sideways_scroll_where_it_is() {
    let (_dir, mut app) = hover_app(&format!("{}\n", "a".repeat(100)));
    app.active_editor_mut().scroll_right(40);
    let before = view_origin(&app);

    app.lsp_hover_at_doc(0, 45);

    assert!(!app.lsp_pending.is_empty(), "a request was made");
    assert_eq!(view_origin(&app), before);
    app.shutdown();
}

#[test]
fn a_mouse_hover_leaves_a_scroll_past_the_end_where_it_is() {
    let (_dir, mut app) = hover_app(&"a\n".repeat(30));
    app.active_editor_mut().scroll_down(100);
    let before = view_origin(&app);

    app.lsp_hover_at_doc(29, 0);

    assert!(!app.lsp_pending.is_empty(), "a request was made");
    assert_eq!(view_origin(&app), before);
    app.shutdown();
}

#[cfg(unix)]
#[test]
fn an_edit_of_a_link_open_beside_its_target_goes_to_the_link() {
    let dir = tempfile::tempdir().unwrap();
    let path = file(dir.path(), "real.txt", "old");
    let link = dir.path().join("link.txt");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    let mut app = open(&path);
    let idx = app.open_new_slot(link.clone()).unwrap();

    apply(&mut app, rewrite(&link, None)).unwrap();

    assert_eq!(idx, 1);
    assert_eq!(rows(&app), ["old", "new"]);
}

#[cfg(unix)]
#[test]
fn diagnostics_of_a_link_open_beside_its_target_go_to_the_link() {
    let dir = tempfile::tempdir().unwrap();
    let path = file(dir.path(), "real.txt", "old");
    let link = dir.path().join("link.txt");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    let mut app = open(&path);
    let idx = app.open_new_slot(link.clone()).unwrap();

    let params = pub_diags_params(
        &file_url(&link),
        serde_json::json!([{
            "range": {
                "start": { "line": 0, "character": 0 },
                "end": { "line": 0, "character": 1 }
            },
            "message": "here"
        }]),
    );
    app.handle_publish_diagnostics(params, hjkl_lsp::PositionEncoding::Utf8);

    assert_eq!(app.slots[idx].lsp_diags.len(), 1);
    assert!(app.slots[0].lsp_diags.is_empty());
}

#[test]
fn of_two_buffers_on_a_file_the_one_that_asked_is_edited() {
    let dir = tempfile::tempdir().unwrap();
    let path = file(dir.path(), "twice.txt", "old");
    let mut app = open(&path);
    app.dispatch_ex(&format!("tabnew {}", path.display()));
    assert_eq!(app.slots.len(), 2);
    assert_eq!(app.focused_slot_idx(), 1);

    apply(&mut app, rewrite(&path, None)).unwrap();

    assert_eq!(rows(&app), ["old", "new"]);
}

/// A change the server got ahead of the settle, by `send`, and another after
/// it leave the server with the buffer's text.
#[cfg(unix)]
fn assert_in_step_after(send: fn(&mut App)) {
    // With a third row both changes end short of the text, so they can go out
    // as changes.
    let mut wire = super::lsp_final_newline::Wire::open("a\nb\nc\n");
    let insert = |app: &mut App, row: usize, text: &str| {
        app.active_editor_mut()
            .mutate_edit(hjkl_buffer::Edit::InsertStr {
                at: hjkl_buffer::Position::new(row, 1),
                text: String::from(text),
            });
    };

    insert(&mut wire.app, 0, "a");
    send(&mut wire.app);
    insert(&mut wire.app, 1, "b");
    wire.app.settle();

    assert_eq!(wire.server_text(), "aa\nbb\nc\n");
}

#[cfg(unix)]
#[test]
fn a_change_sent_ahead_of_a_request_is_not_sent_again() {
    assert_in_step_after(|app| app.lsp_code_actions());
}

#[cfg(unix)]
#[test]
fn a_change_sent_by_a_save_is_not_sent_again() {
    assert_in_step_after(|app| app.lsp_notify_save_slot(0));
}

/// Whether the last change the server was sent names a range.
#[cfg(unix)]
fn last_change_has_a_range(messages: &[serde_json::Value]) -> bool {
    let change = messages
        .iter()
        .rfind(|m| m["method"] == "textDocument/didChange")
        .expect("a change was sent");
    change["params"]["contentChanges"][0].get("range").is_some()
}

#[cfg(unix)]
#[test]
fn a_change_after_a_settle_that_followed_a_request_is_sent_as_a_change() {
    let mut wire = super::lsp_final_newline::Wire::open("a\nb\nc\n");
    wire.app
        .active_editor_mut()
        .mutate_edit(hjkl_buffer::Edit::InsertStr {
            at: hjkl_buffer::Position::new(0, 1),
            text: "a".to_string(),
        });
    wire.app.lsp_code_actions();
    wire.app.settle();

    wire.insert(1, 1, "b");

    assert!(last_change_has_a_range(&wire.received()));
    assert_eq!(wire.server_text(), "aa\nbb\nc\n");
}

#[cfg(unix)]
#[test]
fn a_change_to_one_of_two_buffers_on_a_file_leaves_the_server_with_its_text() {
    let mut wire = super::lsp_final_newline::Wire::open("a\nb\nc\n");
    wire.insert(0, 1, "x");
    let path = wire.path.clone();
    // Its `didOpen` replaces the server's text with the file's.
    wire.app.dispatch_ex(&format!("tabnew {}", path.display()));
    assert_eq!(wire.app.slots.len(), 2);
    wire.app.switch_tab(0);

    wire.insert(1, 1, "y");

    assert_eq!(wire.server_text(), "ax\nby\nc\n");
}

/// The last version the fake server was sent of any document.
#[cfg(unix)]
fn last_version_sent(messages: &[serde_json::Value]) -> i32 {
    messages
        .iter()
        .filter_map(|m| m["params"]["textDocument"]["version"].as_i64())
        .next_back()
        .expect("a document was sent") as i32
}

/// Ask the fake server for code actions, then answer with a replacement of
/// the first two columns, made for `version` or else for the version it was
/// last sent.
#[cfg(unix)]
fn answer_a_code_action(wire: &mut super::lsp_final_newline::Wire, version: Option<i32>) {
    wire.app.lsp_code_actions();
    let id = *wire.app.lsp_pending.keys().next().expect("a request");
    // Waiting also makes sure the runtime has taken the request.
    let sent = last_version_sent(&wire.received());
    let version = version.unwrap_or(sent);
    let edit = workspace_edit(vec![document(
        &wire.path,
        Some(version),
        vec![te(0, 2, "")],
    )]);
    let action = lsp_types::CodeActionOrCommand::CodeAction(lsp_types::CodeAction {
        title: "cut".to_string(),
        edit: Some(edit),
        ..Default::default()
    });
    wire.app
        .handle_lsp_answer(id, Ok(serde_json::to_value(vec![action]).unwrap()));
}

#[cfg(unix)]
#[test]
fn an_answer_is_checked_against_the_versions_the_server_was_sent() {
    let mut wire = super::lsp_final_newline::Wire::open("old\n");
    wire.insert(0, 0, "x");
    wire.insert(0, 0, "y");

    answer_a_code_action(&mut wire, Some(1));
    assert_eq!(rows(&wire.app), ["yxold"]);
    answer_a_code_action(&mut wire, None);
    assert_eq!(rows(&wire.app), ["old"]);
}

#[cfg(unix)]
#[test]
fn a_second_buffer_on_a_file_does_not_upset_its_version() {
    let mut wire = super::lsp_final_newline::Wire::open("old\n");
    wire.insert(0, 0, "x");
    wire.app.dispatch_ex("w");
    let path = wire.path.clone();
    // Its `didOpen` starts the document at version 1 again, below the count
    // of the first buffer.
    wire.app.dispatch_ex(&format!("tabnew {}", path.display()));
    assert_eq!(wire.app.slots.len(), 2);
    wire.app.switch_tab(0);

    answer_a_code_action(&mut wire, None);

    assert_eq!(rows(&wire.app), ["ld", "xold"]);
}

#[cfg(unix)]
#[test]
fn a_request_follows_the_text_it_is_about() {
    let mut wire = super::lsp_final_newline::Wire::open("old\n");

    wire.app.dispatch_ex("s/old/new/ | LspCodeAction");

    let messages = wire.received();
    let position = |method: &str| messages.iter().position(|m| m["method"] == method);
    let change = position("textDocument/didChange").expect("the change was sent");
    let request = position("textDocument/codeAction").expect("the request was sent");
    assert!(change < request);
}

/// A replacement under an annotation, as a server sends it.
fn annotated(path: &Path, needs_confirmation: bool) -> lsp_types::WorkspaceEdit {
    let uri = file_url(path);
    serde_json::from_value(serde_json::json!({
        "documentChanges": [{
            "textDocument": { "uri": uri, "version": null },
            "edits": [{
                "range": {
                    "start": { "line": 0, "character": 0 },
                    "end": { "line": 0, "character": 3 }
                },
                "newText": "new",
                "annotationId": "a"
            }]
        }],
        "changeAnnotations": {
            "a": { "label": "rename", "needsConfirmation": needs_confirmation }
        }
    }))
    .unwrap()
}

#[test]
fn an_annotated_edit_is_applied_only_if_it_needs_no_confirmation() {
    let dir = tempfile::tempdir().unwrap();
    let path = file(dir.path(), "annotated.txt", "old");
    let mut app = open(&path);

    assert!(apply(&mut app, annotated(&path, true)).is_err());
    assert_eq!(rows(&app), ["old"]);
    assert_eq!(apply(&mut app, annotated(&path, false)), Ok(1));
    assert_eq!(rows(&app), ["new"]);
}

#[test]
fn an_edit_that_creates_a_file_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = file(dir.path(), "kept.txt", "old");
    let mut app = open(&path);
    let created: lsp_types::Uri = file_url(&dir.path().join("created.txt")).parse().unwrap();
    let edit = lsp_types::WorkspaceEdit {
        document_changes: Some(lsp_types::DocumentChanges::Operations(vec![
            lsp_types::DocumentChangeOperation::Edit(document(&path, None, vec![te(0, 3, "new")])),
            lsp_types::DocumentChangeOperation::Op(lsp_types::ResourceOp::Create(
                lsp_types::CreateFile {
                    uri: created,
                    options: None,
                    annotation_id: None,
                },
            )),
        ])),
        ..Default::default()
    };

    let result = apply(&mut app, edit);

    assert!(result.unwrap_err().contains("not supported"));
    assert_eq!(rows(&app), ["old"]);
}

#[test]
fn a_file_with_no_edits_is_neither_opened_nor_counted() {
    let dir = tempfile::tempdir().unwrap();
    let path = file(dir.path(), "edited.txt", "old");
    let empty = file(dir.path(), "empty.txt", "old");
    let mut app = open(&path);

    let count = apply(
        &mut app,
        workspace_edit(vec![
            document(&path, None, vec![te(0, 3, "new")]),
            document(&empty, None, Vec::new()),
        ]),
    );

    assert_eq!(count, Ok(1));
    assert_eq!(rows(&app), ["new"]);
}

#[test]
fn overlapping_edits_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = file(dir.path(), "overlap.txt", "abcdef");
    let mut app = open(&path);
    for edits in [
        vec![te(0, 3, "X"), te(2, 4, "Y")],
        vec![te(0, 3, "X"), te(1, 1, "Y")],
        vec![te(1, 3, "X"), te(1, 3, "Y")],
    ] {
        let result = apply(&mut app, workspace_edit(vec![document(&path, None, edits)]));

        assert!(result.unwrap_err().contains("overlapping"));
        assert_eq!(rows(&app), ["abcdef"]);
    }
}
