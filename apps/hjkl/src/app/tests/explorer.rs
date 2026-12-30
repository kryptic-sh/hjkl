//! Explorer open paths: the action receives the literal path, so names with
//! `%` or `<cword>` open verbatim and the action's own message is kept.

use crate::app::explorer::ExplorerNode;
use std::fs;

/// Explorer opens pass the raw path to the action, so a name containing
/// `%` or a space opens verbatim, and the action's own message is kept.
#[test]
fn explorer_opens_percent_and_space_path_verbatim() {
    use crate::keymap_actions::AppAction;
    let tmp = tempfile::tempdir().unwrap();
    for name in [
        "100% file.txt",
        "50% split.txt",
        "25% vsplit.txt",
        "75% tab.txt",
    ] {
        fs::write(tmp.path().join(name), "content\n").unwrap();
    }
    let _cwd = crate::test_cwd::CwdGuard::enter(tmp.path());

    let mut app = super::super::App::new(None, false, None, None).unwrap();
    app.dispatch_action(AppAction::ToggleExplorer, 1);

    // Row 0 is the root dir; rows 1.. are the files.
    let row_of = |app: &super::super::App, name: &str| {
        app.tabs[app.active_tab]
            .explorer
            .as_ref()
            .unwrap()
            .tree
            .nodes
            .iter()
            .position(|n| n.path.file_name().is_some_and(|f| f == name))
            .unwrap_or_else(|| panic!("{name} must be a tree node"))
    };
    let opened = |app: &super::super::App| {
        app.active()
            .filename
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
    };

    // Activate opens in the focused window and suppresses the open toast.
    let msg_before = app.bus.last_body_or_empty().to_string();
    app.set_explorer_window_cursor(row_of(&app, "100% file.txt"), 0, None);
    app.explorer_activate();
    assert_eq!(opened(&app).as_deref(), Some("100% file.txt"));
    assert_eq!(
        app.bus.last_body_or_empty().to_string(),
        msg_before,
        "activate must keep the open notice suppressed"
    );

    let windows_before = app.windows.iter().filter(|w| w.is_some()).count();
    app.set_explorer_window_cursor(row_of(&app, "50% split.txt"), 0, None);
    app.explorer_open_split();
    assert_eq!(
        app.windows.iter().filter(|w| w.is_some()).count(),
        windows_before + 1
    );
    assert_eq!(opened(&app).as_deref(), Some("50% split.txt"));
    assert_eq!(app.bus.last_body_or_empty(), "split");

    app.set_explorer_window_cursor(row_of(&app, "25% vsplit.txt"), 0, None);
    app.explorer_open_vsplit();
    assert_eq!(
        app.windows.iter().filter(|w| w.is_some()).count(),
        windows_before + 2
    );
    assert_eq!(opened(&app).as_deref(), Some("25% vsplit.txt"));
    assert_eq!(app.bus.last_body_or_empty(), "vsplit");

    app.set_explorer_window_cursor(row_of(&app, "75% tab.txt"), 0, None);
    app.explorer_open_tab();
    assert_eq!(app.tabs.len(), 2);
    assert_eq!(opened(&app).as_deref(), Some("75% tab.txt"));
    assert_eq!(app.bus.last_body_or_empty(), "tabnew");
}

/// `<cword>` in a path is expanded only by the ex route; the explorer
/// passes the literal path (the old `escape_ex_path` + `:edit`/`:split`
/// route turned `a<cword>b.txt` into `aalphab.txt` with the cursor on
/// `alpha`).
#[test]
fn explorer_opens_cword_token_path_literally() {
    use crate::keymap_actions::AppAction;
    let tmp = tempfile::tempdir().unwrap();
    let _cwd = crate::test_cwd::CwdGuard::enter(tmp.path());

    let mut app = super::super::App::new(None, false, None, None).unwrap();
    hjkl_engine::BufferEdit::replace_all(app.active_editor_mut().buffer_mut(), "alpha beta");
    app.active_editor_mut().jump_cursor(0, 0);
    app.dispatch_action(AppAction::ToggleExplorer, 1);

    // A node for a path that need not exist on disk (the explorer opens
    // an unknown path as a new buffer, and `<`/`>` cannot exist on every
    // platform).
    let inject = |app: &mut super::super::App, name: &str| -> usize {
        app.tabs[app.active_tab]
            .explorer
            .as_mut()
            .expect("explorer must be open")
            .tree
            .nodes
            .push(ExplorerNode {
                path: tmp.path().join(name),
                depth: 1,
                is_dir: false,
                is_last: true,
                branches: Vec::new(),
                git: None,
            });
        app.explorer_rebuild_buffer();
        app.tabs[app.active_tab]
            .explorer
            .as_ref()
            .unwrap()
            .tree
            .nodes
            .len()
            - 1
    };

    let activate_row = inject(&mut app, "a<cword>b.txt");
    app.set_explorer_window_cursor(activate_row, 0, None);
    app.explorer_activate();
    crate::app::tests::assert_literal_token_path(&app, "a<cword>b.txt");

    let split_row = inject(&mut app, "a<cword>split.txt");
    app.set_explorer_window_cursor(split_row, 0, None);
    app.explorer_open_split();
    crate::app::tests::assert_literal_token_path(&app, "a<cword>split.txt");
}
