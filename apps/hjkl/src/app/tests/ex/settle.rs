//! Settle after ex-command edits.

use super::super::*;

/// `:put` is one undo step, tells the language server and leaves the slot
/// settled.
#[test]
fn put_makes_one_undo_step_and_settles() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.lsp = Some(hjkl_lsp::LspManager::spawn(hjkl_lsp::LspConfig::default()));
    app.active_mut().filename = Some(tmp_path("hjkl_put_settle.rs"));
    seed_buffer(&mut app, "alpha\nbeta");
    app.active_editor_mut().jump_cursor(0, 0);
    drive_chars(&mut app, "yy");

    app.dispatch_ex("put");

    let lines = rope_to_lines_vec(&app.active_editor().buffer().rope());
    assert_eq!(
        lines,
        vec!["alpha".to_string(), "alpha".to_string(), "beta".to_string()],
        ":put must paste the yanked line below the cursor"
    );
    let dg = app.active_editor().buffer().dirty_gen();
    assert_eq!(
        app.slots[0].settled_gen, dg,
        ":put must leave the slot settled"
    );
    assert_eq!(
        app.active().last_lsp_dirty_gen,
        Some(dg),
        ":put must tell the language server"
    );

    hjkl_vim_tui::handle_key(app.active_editor_mut(), &key(KeyCode::Char('u')));
    assert_eq!(
        rope_to_lines_vec(&app.active_editor().buffer().rope()),
        vec!["alpha".to_string(), "beta".to_string()],
        "one undo must restore the pre-put buffer"
    );

    if let Some(mgr) = app.lsp.take() {
        mgr.shutdown();
    }
}

/// An ex edit is settled before the next key: nothing is left on the
/// channels and the syntax gate already saw the new generation.
#[test]
fn an_ex_edit_settles_before_the_next_key() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "alpha");
    drive_chars(&mut app, "yy");

    app.dispatch_ex("put");

    let dg = app.active_editor().buffer().dirty_gen();
    assert_eq!(
        app.slots[0].settled_gen, dg,
        "dispatch_ex must settle the edited slot"
    );
    assert!(
        !app.slots[0].take_dirty(),
        "settle must drain the dirty flag"
    );
    assert!(
        app.slots[0].take_content_edits().is_empty(),
        "settle must drain pending ContentEdits"
    );
    assert!(
        !app.slots[0].take_content_reset(),
        "settle must drain the content reset"
    );
    let vp = app.active_editor().host().viewport();
    assert_eq!(
        app.last_synced_syntax_view,
        Some((app.active().buffer_id, vp.top_row, vp.height, dg)),
        "settle must record the synced syntax view without waiting for a key"
    );
}

/// A `:put` on a `nomodifiable` buffer is refused before any edit or undo
/// entry and must not panic sizing the cursor on the unchanged buffer.
#[test]
fn put_on_a_nomodifiable_buffer_is_refused_without_panicking() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "one\ntwo\nthree");
    app.active_editor_mut().jump_cursor(1, 0);
    app.registers
        .lock()
        .unwrap()
        .record_yank("A\nB\nC\n".to_string(), true, None);
    app.dispatch_ex("set nomodifiable");
    assert!(
        !app.active_editor().is_modifiable(),
        "precondition: buffer is nomodifiable"
    );

    app.dispatch_ex("put");

    assert_eq!(
        rope_to_lines_vec(&app.active_editor().buffer().rope()),
        vec!["one".to_string(), "two".to_string(), "three".to_string()],
        "a refused :put must leave the buffer unchanged"
    );
    assert_eq!(
        app.active_editor().undo_stack_len(),
        0,
        "a refused :put must leave no undo entry"
    );
    assert!(
        app.bus.last_body_or_empty().contains("E21"),
        "a refused :put must surface an error, got: {:?}",
        app.bus.last_body_or_empty()
    );
}

/// The same refusal in the read-only blame view, where `modifiable` is still
/// on: no undo entry, no panic, buffer unchanged.
#[test]
fn put_in_the_blame_view_is_refused_without_panicking() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "one\ntwo\nthree");
    app.active_editor_mut().jump_cursor(1, 0);
    app.registers
        .lock()
        .unwrap()
        .record_yank("A\nB\nC\n".to_string(), true, None);
    app.active_editor_mut().enter_blame();
    assert_eq!(
        app.active_editor().view_mode(),
        hjkl_engine::ViewMode::Blame,
        "precondition: blame view is active"
    );

    app.dispatch_ex("put");

    assert_eq!(
        rope_to_lines_vec(&app.active_editor().buffer().rope()),
        vec!["one".to_string(), "two".to_string(), "three".to_string()],
        "a refused :put must leave the buffer unchanged"
    );
    assert_eq!(
        app.active_editor().undo_stack_len(),
        0,
        "a refused :put must leave no undo entry"
    );
    assert!(
        app.bus.last_body_or_empty().contains("E21"),
        "a refused :put must surface an error, got: {:?}",
        app.bus.last_body_or_empty()
    );
}
