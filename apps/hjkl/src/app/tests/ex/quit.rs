//! App-level `:q`, `:qa`, and `<C-c>` exit-guard tests.

use super::super::*;
use crate::app::CmdLineKind;
use crate::app::event_loop::KeyOutcome;
use hjkl_ex::QfCommand;

/// `:q` from the real editor window with one real buffer must quit the app,
/// even when the explorer is open. The explorer's slot is not a user buffer,
/// so it must not push the quit path into the multi-slot `:bdelete` branch —
/// which used to delete the real buffer and leave the explorer rendering in
/// the main window, requiring a second `:q`.
#[test]
fn q_from_main_window_quits_even_with_explorer_open() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.toggle_explorer();
    app.switch_to(0);
    assert!(!app.explorer_buf_focused(), "focus must be the real window");
    assert_eq!(app.slots.len(), 2, "real slot + explorer slot");

    app.dispatch_ex("q");

    assert!(
        app.exit_requested,
        "`:q` with only the explorer alongside one real buffer must quit"
    );
}

/// `:q` while the explorer is focused must close the explorer dock (same as
/// toggling it off), not delete its scratch buffer and not quit the app.
#[test]
fn q_on_focused_explorer_closes_the_dock() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.toggle_explorer();
    assert!(app.explorer_buf_focused(), "toggle focuses the explorer");

    app.dispatch_ex("q");

    assert!(!app.exit_requested, "`:q` in the explorer must not quit");
    assert!(
        app.tabs[app.active_tab].left_dock.is_none(),
        "the explorer dock must be closed"
    );
    assert_eq!(app.slots.len(), 1, "the explorer slot must be gone too");
    assert!(!app.explorer_buf_focused());
}

/// `<C-w>q` in the explorer must close the dock, not quit the editor. Docks
/// are not `LayoutTree` leaves, so the "only one window left" test used to be
/// true while the explorer was focused and took the quit branch.
#[test]
fn ctrl_w_q_on_focused_explorer_closes_the_dock_instead_of_quitting() {
    use hjkl_app::keymap_actions::AppAction;

    let mut app = App::new(None, false, None, None).unwrap();
    app.toggle_explorer();
    assert!(app.explorer_buf_focused());

    app.dispatch_action(AppAction::QuitOrClose, 1);

    assert!(
        !app.exit_requested,
        "`<C-w>q` in the explorer must not quit the editor"
    );
    assert!(
        app.tabs[app.active_tab].left_dock.is_none(),
        "the explorer dock must be closed"
    );
}

#[test]
fn qa_blocks_when_any_slot_dirty() {
    let path_a = std::env::temp_dir().join("hjkl_phe_qa_dirty_a.txt");
    let path_b = std::env::temp_dir().join("hjkl_phe_qa_dirty_b.txt");
    std::fs::write(&path_a, "a\n").unwrap();
    std::fs::write(&path_b, "b\n").unwrap();
    let mut app = App::new(Some(path_a.clone()), false, None, None).unwrap();
    app.dispatch_ex(&format!("e {}", path_b.display()));
    edit_slot(&mut app, 0);
    app.dispatch_ex("qa");
    assert!(
        !app.exit_requested,
        ":qa should not exit when dirty slot exists"
    );
    let msg = app.bus.last_body_or_empty().to_string();
    assert!(msg.contains("E37"), "expected E37, got: {msg}");
    let _ = std::fs::remove_file(&path_a);
    let _ = std::fs::remove_file(&path_b);
}

#[test]
fn qa_force_exits_with_dirty() {
    let path_a = std::env::temp_dir().join("hjkl_phe_qa_force_a.txt");
    std::fs::write(&path_a, "a\n").unwrap();
    let mut app = App::new(Some(path_a.clone()), false, None, None).unwrap();
    edit_slot(&mut app, 0);
    app.dispatch_ex("qa!");
    assert!(app.exit_requested, ":qa! should exit even when dirty");
    let _ = std::fs::remove_file(&path_a);
}

/// `:qa` must not block on a dirty quickfix slot — it's a programmatic
/// scratch buffer, not a user file.
#[test]
fn qa_ignores_dirty_quickfix_slot() {
    let path = std::env::temp_dir().join("hjkl_qa_qf_dirty.txt");
    std::fs::write(&path, "a\n").unwrap();
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();
    app.handle_quickfix_command(QfCommand::Open);
    // Mark the quickfix scratch slot dirty — under the old is_explorer()
    // guard this would block :qa with E37.
    for idx in 0..app.slots.len() {
        if app.slots[idx].is_special() {
            edit_slot(&mut app, idx);
        }
    }
    app.dispatch_ex("qa");
    assert!(
        app.exit_requested,
        ":qa should exit when only special buffers are dirty"
    );
    let _ = std::fs::remove_file(&path);
}

/// `:qa` must not block on a dirty cmdline-window slot.
#[test]
fn qa_ignores_dirty_cmdline_slot() {
    let path = std::env::temp_dir().join("hjkl_qa_cl_dirty.txt");
    std::fs::write(&path, "a\n").unwrap();
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();
    app.open_cmdline_window(CmdLineKind::Ex, None, Origin::Typed);
    for idx in 0..app.slots.len() {
        if app.slots[idx].is_special() {
            edit_slot(&mut app, idx);
        }
    }
    app.dispatch_ex("qa");
    assert!(
        app.exit_requested,
        ":qa should exit when only cmdline buffer is dirty"
    );
    let _ = std::fs::remove_file(&path);
}

#[test]
fn q_on_multi_slot_closes_slot_not_app() {
    let path_a = std::env::temp_dir().join("hjkl_phe_q_multi_a.txt");
    let path_b = std::env::temp_dir().join("hjkl_phe_q_multi_b.txt");
    std::fs::write(&path_a, "a\n").unwrap();
    std::fs::write(&path_b, "b\n").unwrap();
    let mut app = App::new(Some(path_a.clone()), false, None, None).unwrap();
    app.dispatch_ex(&format!("e {}", path_b.display()));
    assert_eq!(app.slots.len(), 2);
    app.dispatch_ex("q!");
    assert_eq!(
        app.slots.len(),
        1,
        "`:q!` with 2 slots should close active slot"
    );
    assert!(
        !app.exit_requested,
        "app should remain open after closing one slot"
    );
    let _ = std::fs::remove_file(&path_a);
    let _ = std::fs::remove_file(&path_b);
}

#[test]
fn q_on_last_slot_quits_app() {
    let mut app = App::new(None, false, None, None).unwrap();
    assert_eq!(app.slots.len(), 1);
    assert!(!app.active_is_dirty());
    app.dispatch_ex("q");
    assert!(app.exit_requested, "`:q` on clean last slot should exit");
}

/// Phase 1 of the hjkl-ex extraction (kryptic-sh/hjkl#73): `:q!` on a dirty
/// buffer must force-quit even though the buffer is unsaved. This exercises
/// the new `hjkl_ex::try_dispatch` → `bridge_ex_effect` path; if either side
/// regresses (registry stops resolving `q!` or the bridge drops `force=true`)
/// the dirty buffer would block the exit and the assertion fails.
#[test]
fn q_bang_force_quits_dirty_buffer_via_hjkl_ex() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "unsaved work");
    // Mark the buffer dirty so a plain `:q` would refuse with E37.
    edit_focused(&mut app);
    app.dispatch_ex("q!");
    assert!(
        app.exit_requested,
        "`:q!` must force-quit a dirty buffer (hjkl-ex Phase 1 routing)"
    );
}

// ── Bare <C-c> exit vs dirty buffers (audit R2 fix 4) ────────────────────
//
// A bare Ctrl-C used to break the event loop unconditionally, so an
// accidental one dropped unsaved changes. It goes through the same
// `quit_all` dirty check `:qa` uses.

/// Ctrl-C with a dirty buffer must NOT exit, and must show the same E37
/// message `:qa` (without `!`) shows.
#[test]
fn ctrl_c_with_dirty_buffer_does_not_exit() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "unsaved work");
    edit_focused(&mut app);

    let outcome = app.handle_keypress(ctrl_key('c'));

    assert!(
        !app.exit_requested,
        "bare <C-c> must not exit while a buffer is dirty"
    );
    assert!(
        matches!(outcome, KeyOutcome::Continue),
        "handle_keypress must consume the key, not fall through"
    );
    let msg = app.bus.last_body_or_empty().to_string();
    assert!(msg.contains("E37"), "expected E37, got: {msg}");
}

/// Ctrl-C with every buffer clean exits normally, exactly like a plain
/// `:qa` would.
#[test]
fn ctrl_c_with_clean_buffers_exits_normally() {
    let mut app = App::new(None, false, None, None).unwrap();
    assert!(!app.active_is_dirty());

    let outcome = app.handle_keypress(ctrl_key('c'));

    assert!(
        app.exit_requested,
        "bare <C-c> must exit when no buffer is dirty"
    );
    assert!(
        matches!(outcome, KeyOutcome::Break),
        "handle_keypress must return Break so `run_event_loop` stops"
    );
}

/// A dirty EXPLORER scratch buffer must not block Ctrl-C — explorer buffers
/// are programmatic and never user-saved, mirroring `:qa`'s own carve-out.
#[test]
fn ctrl_c_ignores_dirty_explorer_scratch_buffer() {
    let mut app = App::new(None, false, None, None).unwrap();
    edit_focused(&mut app);
    app.active_mut().kind = crate::app::BufKind::Explorer;

    let outcome = app.handle_keypress(ctrl_key('c'));

    assert!(
        app.exit_requested,
        "a dirty explorer scratch buffer must not block bare <C-c>"
    );
    assert!(matches!(outcome, KeyOutcome::Break));
}
