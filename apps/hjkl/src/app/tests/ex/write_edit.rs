//! App-level `:write` and `:e` ex-command tests.

use super::super::*;
use std::path::PathBuf;

// ── :write / :write! disk-state guard tests ─────────────────────────────

#[test]
fn colon_write_blocked_by_disk_state_guard_without_bang() {
    let path = std::env::temp_dir().join("hjkl_write_no_bang_guard.txt");
    std::fs::write(&path, "original\n").unwrap();
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();
    // Change the file without reloading the buffer, then dirty the buffer.
    write_and_wait(&path, "theirs\n");
    edit_focused(&mut app);
    seed_buffer(&mut app, "edited\n");
    // :write without bang must refuse.
    app.dispatch_ex("write");
    let msg = app.bus.last_body_or_empty().to_string();
    assert!(
        msg.contains("E13"),
        "expected E13 guard message, got: {msg}"
    );
    // File on disk must be unchanged.
    let on_disk = std::fs::read_to_string(&path).unwrap();
    assert_eq!(
        on_disk, "theirs\n",
        "disk must be unchanged after blocked :w"
    );
    let _ = std::fs::remove_file(&path);
}

#[test]
fn colon_write_bang_overrides_disk_state_guard() {
    let path = std::env::temp_dir().join("hjkl_write_bang_guard.txt");
    std::fs::write(&path, "original\n").unwrap();
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();
    write_and_wait(&path, "theirs\n");
    edit_focused(&mut app);
    seed_buffer(&mut app, "edited\n");
    app.checktime_all();
    assert_eq!(app.active().disk_state, DiskState::ChangedOnDisk);
    // :write! must force-save.
    app.dispatch_ex("write!");
    let msg = app.bus.last_body_or_empty().to_string();
    assert!(!msg.contains("E13"), ":w! must not produce E13, got: {msg}");
    // disk_state must be reset to Synced.
    assert_eq!(
        app.active().disk_state,
        DiskState::Synced,
        "disk_state must be Synced after :w!"
    );
    // File on disk must contain the new content.
    let on_disk = std::fs::read_to_string(&path).unwrap();
    assert!(
        on_disk.contains("edited"),
        "disk must have new content after :w!"
    );
    let _ = std::fs::remove_file(&path);
}

// ── writing over another file ────────────────────────────────────────────

/// An app on `own.txt` with unsaved text, and `other.txt`, which the app never
/// opened.
fn own_and_other() -> (App, tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let own = dir.path().join("own.txt");
    let other = dir.path().join("other.txt");
    std::fs::write(&own, "own\n").unwrap();
    std::fs::write(&other, "other\n").unwrap();
    let mut app = App::new(Some(own.clone()), false, None, None).unwrap();
    seed_buffer(&mut app, "mine");
    (app, dir, own, other)
}

#[test]
fn a_write_or_saveas_to_an_existing_file_is_refused() {
    for cmd in ["w", "write", "saveas", "sav"] {
        let (mut app, _dir, own, other) = own_and_other();

        app.dispatch_ex(&format!("{cmd} {}", other.display()));

        let msg = app.bus.last_body_or_empty().to_string();
        assert!(msg.contains("E13"), ":{cmd}: {msg}");
        assert_eq!(
            std::fs::read_to_string(&other).unwrap(),
            "other\n",
            ":{cmd}"
        );
        assert_eq!(std::fs::read_to_string(&own).unwrap(), "own\n", ":{cmd}");
        assert_eq!(app.active().filename.as_ref(), Some(&own), ":{cmd}");
        assert!(app.active_is_dirty(), ":{cmd}");
        assert_eq!(
            *app.active_editor().buffer().content_joined(),
            "mine",
            ":{cmd}"
        );
    }
}

#[test]
fn an_unnamed_buffer_is_not_written_over_an_existing_file() {
    for cmd in ["w", "saveas"] {
        let dir = tempfile::tempdir().unwrap();
        let other = dir.path().join("other.txt");
        std::fs::write(&other, "other\n").unwrap();
        let mut app = App::new(None, false, None, None).unwrap();
        seed_buffer(&mut app, "mine");

        app.dispatch_ex(&format!("{cmd} {}", other.display()));

        let msg = app.bus.last_body_or_empty().to_string();
        assert!(msg.contains("E13"), ":{cmd}: {msg}");
        assert_eq!(
            std::fs::read_to_string(&other).unwrap(),
            "other\n",
            ":{cmd}"
        );
        assert_eq!(app.active().filename, None, ":{cmd}");
        assert!(app.active_is_dirty(), ":{cmd}");
        assert_eq!(
            *app.active_editor().buffer().content_joined(),
            "mine",
            ":{cmd}"
        );
    }
}

#[test]
fn a_bang_writes_or_saves_over_an_existing_file() {
    for cmd in ["w!", "write!", "saveas!", "sav!", "save!", "savea!"] {
        let (mut app, _dir, _own, other) = own_and_other();

        app.dispatch_ex(&format!("{cmd} {}", other.display()));

        let msg = app.bus.last_body_or_empty().to_string();
        assert_eq!(
            std::fs::read_to_string(&other).unwrap(),
            "mine\n",
            ":{cmd}: {msg}"
        );
        assert_eq!(app.active().filename.as_ref(), Some(&other), ":{cmd}");
    }
}

#[test]
fn a_refused_write_runs_no_pre_save_hook() {
    let dir = tempfile::tempdir().unwrap();
    let other = dir.path().join("other.rs");
    std::fs::write(&other, "other\n").unwrap();
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("set trim_trailing_whitespace format_on_save");
    seed_buffer(&mut app, "fn  main() {}   ");

    app.dispatch_ex(&format!("w {}", other.display()));

    assert_eq!(
        *app.active_editor().buffer().content_joined(),
        "fn  main() {}   "
    );
    assert_eq!(std::fs::read_to_string(&other).unwrap(), "other\n");
}

#[test]
fn another_spelling_of_the_buffers_own_file_needs_no_bang() {
    let (mut app, dir, own, _other) = own_and_other();
    std::fs::create_dir(dir.path().join("sub")).unwrap();
    let spelled = dir.path().join("sub").join("..").join("own.txt");

    app.dispatch_ex(&format!("w {}", spelled.display()));

    let msg = app.bus.last_body_or_empty().to_string();
    assert_eq!(std::fs::read_to_string(&own).unwrap(), "mine\n", "{msg}");
}

// ── :e tests ────────────────────────────────────────────────────────────

#[test]
fn edit_percent_reloads_current_file() {
    let path = std::env::temp_dir().join("hjkl_edit_percent_reload.txt");
    std::fs::write(&path, "first\nsecond\n").unwrap();
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();
    std::fs::write(&path, "alpha\nbeta\ngamma\n").unwrap();
    app.dispatch_ex("e %");
    let lines = rope_to_lines_vec(&app.active_editor().buffer().rope());
    assert_eq!(lines, vec!["alpha", "beta", "gamma"]);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn edit_literal_percent_filename_not_reexpanded() {
    // Regression: a path containing a literal `%` (as handed to `do_edit` by
    // the picker / quickfix / explorer) must be opened verbatim. `do_edit`
    // used to re-run `%` → current-filename expansion on top of the one
    // `dispatch_ex` already performs, mangling names like `100%.txt`.
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("hjkl_pct_first.txt");
    std::fs::write(&first, "first\n").unwrap();
    let pct = dir.path().join("100%.txt");
    std::fs::write(&pct, "pct-content\n").unwrap();
    let mut app = App::new(Some(first), false, None, None).unwrap();
    app.do_edit(pct.to_str().unwrap(), false);
    let active = app
        .active()
        .filename
        .clone()
        .expect("a file must be active after do_edit");
    assert!(
        active.to_string_lossy().ends_with("100%.txt"),
        "literal-% path must open verbatim; got {active:?}"
    );
}

#[test]
fn edit_no_arg_reloads_current_file() {
    let path = std::env::temp_dir().join("hjkl_edit_noarg_reload.txt");
    std::fs::write(&path, "v1\n").unwrap();
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();
    std::fs::write(&path, "v2\n").unwrap();
    app.dispatch_ex("e");
    assert_eq!(
        rope_to_lines_vec(&app.active_editor().buffer().rope()),
        vec!["v2".to_string()]
    );
    let _ = std::fs::remove_file(&path);
}

#[test]
fn edit_blocks_dirty_buffer_without_force() {
    let path = std::env::temp_dir().join("hjkl_edit_dirty_block.txt");
    std::fs::write(&path, "orig\n").unwrap();
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();
    edit_focused(&mut app);
    app.dispatch_ex("e %");
    let msg = app.bus.last_body_or_empty().to_string();
    assert!(msg.contains("E37"), "expected E37, got: {msg}");
    let _ = std::fs::remove_file(&path);
}

#[test]
fn edit_force_reloads_dirty_buffer() {
    let path = std::env::temp_dir().join("hjkl_edit_force.txt");
    std::fs::write(&path, "disk\n").unwrap();
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();
    edit_focused(&mut app);
    app.dispatch_ex("e!");
    assert_eq!(
        rope_to_lines_vec(&app.active_editor().buffer().rope()),
        vec!["disk".to_string()]
    );
    assert!(!app.active_is_dirty());
    let _ = std::fs::remove_file(&path);
}

#[test]
fn undo_to_saved_state_clears_dirty() {
    let path = std::env::temp_dir().join("hjkl_undo_clears_dirty.txt");
    std::fs::write(&path, "alpha\nbravo\n").unwrap();
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();
    assert!(!app.active_is_dirty());
    hjkl_vim_tui::handle_key(app.active_editor_mut(), &key(KeyCode::Char('i')));
    hjkl_vim_tui::handle_key(app.active_editor_mut(), &key(KeyCode::Char('X')));
    assert!(app.active_is_dirty(), "edit should mark dirty");
    hjkl_vim_tui::handle_key(app.active_editor_mut(), &key(KeyCode::Esc));
    hjkl_vim_tui::handle_key(app.active_editor_mut(), &key(KeyCode::Char('u')));
    assert!(
        !app.active_is_dirty(),
        "undo to saved state should clear dirty"
    );
    let _ = std::fs::remove_file(&path);
}

#[test]
fn wa_writes_dirty_named_slots() {
    let path_a = std::env::temp_dir().join("hjkl_phe_wa_a.txt");
    let path_b = std::env::temp_dir().join("hjkl_phe_wa_b.txt");
    std::fs::write(&path_a, "original a\n").unwrap();
    std::fs::write(&path_b, "original b\n").unwrap();
    let mut app = App::new(Some(path_a.clone()), false, None, None).unwrap();
    app.dispatch_ex(&format!("e {}", path_b.display()));
    // Mark both slots dirty with new content
    edit_slot(&mut app, 0);
    BufferEdit::replace_all(app.slots[0].buffer_mut(), "edited a");
    edit_slot(&mut app, 1);
    BufferEdit::replace_all(app.slots[1].buffer_mut(), "edited b");
    app.dispatch_ex("wa");
    assert!(!app.is_dirty(0), "slot 0 should be clean after :wa");
    assert!(!app.is_dirty(1), "slot 1 should be clean after :wa");
    let contents_a = std::fs::read_to_string(&path_a).unwrap_or_default();
    let contents_b = std::fs::read_to_string(&path_b).unwrap_or_default();
    assert!(
        contents_a.contains("edited a"),
        "file a should contain edited content, got: {contents_a}"
    );
    assert!(
        contents_b.contains("edited b"),
        "file b should contain edited content, got: {contents_b}"
    );
    let _ = std::fs::remove_file(&path_a);
    let _ = std::fs::remove_file(&path_b);
}

// ── Phase 2b hjkl-ex integration: :e <path> ────────────────────────────────

/// `:e <path>` dispatched via hjkl_ex::try_dispatch must open the file and
/// make its content visible in the active buffer.  This exercises the
/// EditFile early-intercept in dispatch_ex introduced in Phase 2b.
#[test]
fn colon_e_path_opens_file_via_hjkl_ex() {
    // Write a temp file with known content.
    let path = tmp_path("hjkl_ex_2b_edit_test.txt");
    std::fs::write(&path, "hello from hjkl-ex\n").unwrap();

    let mut app = App::new(None, false, None, None).unwrap();
    // dispatch_ex expects a command string without the leading `:`.
    app.dispatch_ex(&format!("e {}", path.display()));

    let lines = rope_to_lines_vec(&app.active_editor().buffer().rope());
    assert_eq!(
        lines,
        vec!["hello from hjkl-ex"],
        "`:e <path>` must load the file content into the active buffer; got {lines:?}"
    );
    let active_path = app
        .active()
        .filename
        .as_deref()
        .unwrap_or_else(|| std::path::Path::new(""));
    assert_eq!(
        active_path,
        path.as_path(),
        "`:e <path>` must set the active slot filename to the opened path"
    );

    let _ = std::fs::remove_file(&path);
}

/// A successful `:w` reports the path, line count and byte count on the bus.
#[test]
fn a_write_reports_the_path_line_count_and_bytes() {
    let td = tempfile::tempdir().unwrap();
    let path = td.path().join("foo.txt");
    std::fs::write(&path, "seed").unwrap();
    let mut app = App::new(None, false, None, None).unwrap();
    // Keep swap, undo and cursor stores off the user's XDG dirs.
    app.disable_swapfiles();
    app.config.editor.undofile = false;
    app.config.editor.restore_cursor = false;
    app.dispatch_ex(&format!("e {}", path.display()));
    seed_buffer(&mut app, "ab\ncd");
    app.dispatch_ex("w");
    let expected = format!("\"{}\" 2L, 6B written", path.display());
    let msgs: Vec<&str> = app.bus.history().map(|h| h.body.as_str()).collect();
    assert!(
        msgs.iter().any(|m| *m == expected),
        "expected {expected:?} on the bus, got {msgs:?}"
    );
}
