//! File explorer and blame-mode Esc exit tests.

use super::super::*;

// ── File explorer (#55) ─────────────────────────────────────────────────

#[test]
fn toggle_explorer_opens_window_and_is_explorer_slot() {
    use crate::keymap_actions::AppAction;
    let mut app = App::new(None, false, None, None).unwrap();
    // Closed on launch.
    assert!(app.tabs[app.active_tab].explorer.is_none());
    // Open: creates a window and an is_explorer slot, focused on the explorer.
    app.dispatch_action(AppAction::ToggleExplorer, 1);
    assert!(
        app.tabs[app.active_tab].explorer.is_some(),
        "explorer pane should be open"
    );
    assert!(
        app.slots.iter().any(|s| s.is_explorer()),
        "explorer slot must have is_explorer=true"
    );
    assert!(
        app.explorer_buf_focused(),
        "explorer window should be focused after open"
    );
    // Toggle again → close.
    app.dispatch_action(AppAction::ToggleExplorer, 1);
    assert!(
        app.tabs[app.active_tab].explorer.is_none(),
        "explorer should be closed after second toggle"
    );
}

#[test]
fn ctrl_w_nav_moves_between_editor_and_explorer() {
    use crate::keymap_actions::AppAction;
    let mut app = App::new(None, false, None, None).unwrap();
    // Open explorer → it is focused (left window).
    app.dispatch_action(AppAction::ToggleExplorer, 1);
    assert!(app.explorer_buf_focused());
    // Ctrl-w l → focus right (editor) window.
    app.dispatch_action(AppAction::FocusRight, 1);
    assert!(
        !app.explorer_buf_focused(),
        "editor window should be focused after FocusRight"
    );
    // Ctrl-w h → focus back left (explorer).
    app.dispatch_action(AppAction::FocusLeft, 1);
    assert!(
        app.explorer_buf_focused(),
        "explorer should be focused after FocusLeft"
    );
}

// ── BLAME mode Esc exit (regression) ───────────────────────────────────────

/// Pressing `<Esc>` while in BLAME view mode must return to a plain Normal
/// view. Regression: the app-level Esc handler toggled which-key and returned
/// before the key ever reached the engine's `exit_blame`, so BLAME stuck on.
#[test]
fn esc_exits_blame_mode_to_normal() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "line one\nline two\n");
    app.active_editor_mut().enter_blame();
    assert!(
        app.active_editor().is_blame(),
        "precondition: in BLAME view"
    );

    // Drive Esc through the production keypress path.
    let _ = app.handle_keypress(key(KeyCode::Esc));

    assert!(
        !app.active_editor().is_blame(),
        "Esc must exit BLAME mode back to Normal view"
    );
    assert_eq!(app.active_editor().vim_mode(), VimMode::Normal);
}

/// A second Esc after exiting BLAME behaves like a normal Esc (toggles the
/// which-key display), i.e. exiting BLAME doesn't wedge later Esc handling.
#[test]
fn esc_after_blame_exit_still_normal() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "a\nb\n");
    app.active_editor_mut().enter_blame();
    let _ = app.handle_keypress(key(KeyCode::Esc));
    assert!(!app.active_editor().is_blame());
    // Second Esc: still Normal, still not blame, no panic.
    let _ = app.handle_keypress(key(KeyCode::Esc));
    assert!(!app.active_editor().is_blame());
    assert_eq!(app.active_editor().vim_mode(), VimMode::Normal);
}
