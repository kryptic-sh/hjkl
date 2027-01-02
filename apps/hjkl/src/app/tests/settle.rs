//! Settle: the one cleanup after an edit.

use super::*;

#[test]
fn settle_catches_an_edit_no_handler_reported() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.lsp = Some(hjkl_lsp::LspManager::spawn(hjkl_lsp::LspConfig::default()));
    app.active_mut().filename = Some(tmp_path("hjkl_settle_unreported.rs"));

    // A raw view edit: bumps `dirty_gen` and nothing else.
    BufferEdit::replace_all(app.active_editor_mut().buffer_mut(), "raw edit");
    assert!(
        !app.active_mut().take_dirty(),
        "precondition: a raw buffer edit raises no dirty flag"
    );
    assert!(
        app.active_mut().take_content_edits().is_empty(),
        "precondition: a raw buffer edit queues no ContentEdits"
    );
    assert!(
        !app.active_mut().take_content_reset(),
        "precondition: a raw buffer edit sets no content reset"
    );

    app.settle();

    let dg = app.active_editor().buffer().dirty_gen();
    assert_eq!(
        app.slots[0].settled_gen, dg,
        "settle must mark the slot settled from the buffer generation alone"
    );
    assert_eq!(
        app.active().last_lsp_dirty_gen,
        Some(dg),
        "settle must notify the language server for an unreported content edit"
    );

    if let Some(mgr) = app.lsp.take() {
        mgr.shutdown();
    }
}

#[test]
fn settling_twice_changes_nothing() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.lsp = Some(hjkl_lsp::LspManager::spawn(hjkl_lsp::LspConfig::default()));
    app.active_mut().filename = Some(tmp_path("hjkl_settle_twice.rs"));
    app.active_editor_mut()
        .mutate_edit(hjkl_buffer::Edit::InsertStr {
            at: hjkl_buffer::Position::new(0, 0),
            text: "hello".to_string(),
        });

    app.settle();

    let text = app.active_editor().buffer().as_string();
    let dg = app.active_editor().buffer().dirty_gen();
    let settled = app.slots[0].settled_gen;
    let lsp = app.active().last_lsp_dirty_gen;
    let synced = app.last_synced_syntax_view;
    let dirty = app.is_dirty(0);
    assert_eq!(settled, dg);
    assert_eq!(lsp, Some(dg), "first settle notifies the server");
    assert!(dirty);
    assert!(synced.is_some(), "first settle records the synced view");

    app.settle();

    assert_eq!(app.active_editor().buffer().as_string(), text);
    assert_eq!(app.active_editor().buffer().dirty_gen(), dg);
    assert_eq!(app.slots[0].settled_gen, settled);
    assert_eq!(app.active().last_lsp_dirty_gen, lsp);
    assert_eq!(app.last_synced_syntax_view, synced);
    assert_eq!(app.is_dirty(0), dirty);
    assert!(!app.pending_recompute, "second settle queues no recompute");

    if let Some(mgr) = app.lsp.take() {
        mgr.shutdown();
    }
}

/// A deferred settle records the view it deferred for, so a later deferred
/// settle with nothing new does not queue another recompute.
#[test]
fn settle_deferred_records_the_view_and_settles_after_one_deferral() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "alpha\nbeta");

    app.settle_deferred();

    let dg = app.active_editor().buffer().dirty_gen();
    let vp = app.active_editor().host().viewport();
    let view = (app.active().buffer_id, vp.top_row, vp.height, dg);
    assert!(
        app.pending_recompute,
        "first deferred settle must queue a recompute"
    );
    assert_eq!(
        app.last_synced_syntax_view,
        Some(view),
        "deferred settle must record the view it deferred for"
    );

    // Nothing new: the second deferred settle must not queue another recompute.
    app.pending_recompute = false;
    app.settle_deferred();
    assert!(
        !app.pending_recompute,
        "a deferred settle with an unchanged view must not queue a recompute"
    );
    assert_eq!(app.last_synced_syntax_view, Some(view));
}

/// A synchronous settle after a deferred one recomputes and clears the
/// deferred flag, even when the view is unchanged since the deferral.
#[test]
fn settle_supersedes_a_pending_deferred_recompute() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "alpha\nbeta");

    app.settle_deferred();
    assert!(
        app.pending_recompute,
        "precondition: a deferred settle queued a recompute"
    );

    app.settle();
    assert!(
        !app.pending_recompute,
        "a synchronous settle must clear the deferred recompute it superseded"
    );
}

/// Answer a formatting request for the focused buffer with one edit that
/// deletes from `start` to `end`.
fn format_delete(app: &mut App, start: (u32, u32), end: (u32, u32)) {
    let edits = vec![lsp_types::TextEdit {
        range: lsp_types::Range::new(
            lsp_types::Position::new(start.0, start.1),
            lsp_types::Position::new(end.0, end.1),
        ),
        new_text: String::new(),
    }];
    let pending = LspPendingRequest::Format {
        buffer_id: app.active().buffer_id as hjkl_lsp::BufferId,
        range: None,
        basis: app.lsp_edit_basis(hjkl_lsp::PositionEncoding::Utf8),
    };
    app.handle_lsp_response(pending, Ok(serde_json::to_value(&edits).unwrap()));
}

/// An app on six one-letter rows with the cursor on the last.
fn six_rows_cursor_on_the_last() -> App {
    let mut app = App::new(None, false, None, None).unwrap();
    app.start_screen = None;
    seed_buffer(&mut app, "a\nb\nc\nd\ne\nf");
    app.active_editor_mut().jump_cursor(5, 0);
    app
}

fn draw_frame(app: &mut App) {
    let backend = ratatui::backend::TestBackend::new(80, 24);
    let mut terminal = ratatui::Terminal::new(backend).unwrap();
    terminal
        .draw(|frame| crate::render::frame(frame, app))
        .unwrap();
}

#[test]
fn a_shortening_edit_leaves_the_cursor_inside_the_buffer() {
    let mut app = six_rows_cursor_on_the_last();

    format_delete(&mut app, (0, 1), (5, 1));
    draw_frame(&mut app);

    assert_eq!(app.active_editor().cursor(), (0, 0));
}

#[test]
fn a_shortening_edit_leaves_every_window_of_the_buffer_inside_it() {
    use hjkl_engine::Host;

    let mut app = six_rows_cursor_on_the_last();
    app.dispatch_ex("sp");
    let windows = app.windows_for_slot(0);
    assert_eq!(windows.len(), 2);
    for &wid in &windows {
        assert_eq!(app.window_cursor(wid), (5, 0));
        let editor = app.window_editors.get_mut(&wid).unwrap();
        editor.host_mut().viewport_mut().top_row = 5;
    }

    format_delete(&mut app, (0, 1), (5, 1));

    for &wid in &windows {
        assert_eq!(app.window_cursor(wid), (0, 0));
        assert_eq!(app.window_scroll(wid).0, 0);
    }
    draw_frame(&mut app);
}

#[test]
fn a_shortening_edit_leaves_the_visual_anchors_inside_the_buffer() {
    let mut app = six_rows_cursor_on_the_last();
    app.active_editor_mut().set_visual_anchor((5, 0));
    app.active_editor_mut().set_visual_line_anchor(5);
    app.active_editor_mut().set_block_anchor((5, 0));

    format_delete(&mut app, (0, 1), (5, 1));

    let editor = app.active_editor();
    assert_eq!(editor.visual_anchor(), (0, 0));
    assert_eq!(editor.visual_line_anchor(), 0);
    assert_eq!(editor.block_anchor(), (0, 0));
}

#[test]
fn an_edit_below_the_cursor_does_not_move_it() {
    let mut app = six_rows_cursor_on_the_last();
    app.active_editor_mut().jump_cursor(1, 0);

    format_delete(&mut app, (3, 1), (5, 1));

    assert_eq!(app.active_editor().cursor(), (1, 0));
}
