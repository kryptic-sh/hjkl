//! The `run` command seam: ex lines and key actions through one entry.

use super::*;
use std::time::{
    Duration,
    Instant,
};

// ── Formatter and save hooks refuse a buffer that cannot be edited ───────────

/// `==` (the dumb fallback with no filename) refuses with E21 on a
/// `nomodifiable` buffer and leaves the text alone.
#[test]
fn eq_in_a_nomodifiable_buffer_refuses_with_e21_and_leaves_text() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "{\nbody\n}");
    app.active_editor_mut().settings_mut().shiftwidth = 4;
    app.active_editor_mut().settings_mut().expandtab = true;
    app.active_editor_mut().jump_cursor(1, 0);
    app.sync_viewport_from_editor();
    app.dispatch_ex("set nomodifiable");
    assert!(
        !app.active_editor().is_modifiable(),
        "precondition: buffer is nomodifiable"
    );
    let before = rope_to_lines_vec(&app.active_editor().buffer().rope());

    app.route_chord_key(key(KeyCode::Char('=')));
    app.route_chord_key(key(KeyCode::Char('=')));

    assert_eq!(
        app.bus.last_body_or_empty(),
        "E21: Cannot make changes, 'modifiable' is off"
    );
    assert_eq!(
        rope_to_lines_vec(&app.active_editor().buffer().rope()),
        before,
        "a refused == must leave the buffer unchanged"
    );
}

/// The same refusal in the read-only blame view, where `modifiable` is on.
#[test]
fn eq_in_the_blame_view_refuses_with_e21_and_leaves_text() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "{\nbody\n}");
    app.active_editor_mut().settings_mut().shiftwidth = 4;
    app.active_editor_mut().settings_mut().expandtab = true;
    app.active_editor_mut().jump_cursor(1, 0);
    app.active_editor_mut().enter_blame();
    app.sync_viewport_from_editor();
    assert_eq!(
        app.active_editor().view_mode(),
        hjkl_engine::ViewMode::Blame,
        "precondition: blame view is active"
    );
    let before = rope_to_lines_vec(&app.active_editor().buffer().rope());

    app.route_chord_key(key(KeyCode::Char('=')));
    app.route_chord_key(key(KeyCode::Char('=')));

    assert_eq!(
        app.bus.last_body_or_empty(),
        "E21: Cannot make changes in the read-only blame view"
    );
    assert_eq!(
        rope_to_lines_vec(&app.active_editor().buffer().rope()),
        before,
        "a refused == in the blame view must leave the buffer unchanged"
    );
}

/// `submit_external_format` refuses at submit on a `nomodifiable` buffer,
/// whether or not a formatter tool is installed.
#[test]
fn submit_external_format_on_a_nomodifiable_buffer_is_refused_with_e21() {
    let td = tempfile::tempdir().unwrap();
    let path = td.path().join("k.toml");
    std::fs::write(&path, "[a]\nx=1\n").unwrap();
    let mut app = App::new(Some(path), false, None, None).unwrap();
    seed_buffer(&mut app, "[a]\nx=1\n");
    app.dispatch_ex("set nomodifiable");

    let submitted = app.submit_external_format(None);

    assert!(
        !submitted,
        "a nomodifiable buffer must not submit a format job"
    );
    assert_eq!(
        app.bus.last_body_or_empty(),
        "E21: Cannot make changes, 'modifiable' is off"
    );
}

/// Save hooks rewrite the buffer, so on a `nomodifiable` buffer they are
/// skipped: the buffer keeps its trailing spaces and `:write` writes the
/// buffer text unchanged.
#[test]
fn save_hooks_do_not_rewrite_a_nomodifiable_buffer() {
    let path = tmp_path(&format!(
        "hjkl_nomod_tts_{}.txt",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    // The file starts without the trailing whitespace the buffer has, so the
    // disk check below only passes if `:write` really wrote the buffer text.
    std::fs::write(&path, "hello\nworld\n").unwrap();
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();
    seed_buffer(&mut app, "hello   \nworld\t");
    app.dispatch_ex("set tts");
    app.dispatch_ex("set nomodifiable");
    let before = app.active_editor().buffer().as_string();

    let write = app.dispatch_ex("write");
    assert_eq!(write.error, None, ":write must still succeed");

    assert_eq!(
        app.active_editor().buffer().as_string(),
        before,
        "the trim hook must not rewrite a nomodifiable buffer"
    );
    let on_disk = std::fs::read_to_string(&path).unwrap();
    assert_eq!(
        on_disk, "hello   \nworld\t\n",
        "the untrimmed text must be written; got: {on_disk:?}"
    );
    let _ = std::fs::remove_file(&path);
}

/// A format result that arrives after the buffer became `nomodifiable` is
/// refused instead of installed.
#[test]
fn poll_format_results_refuses_a_nomodifiable_buffer() {
    if std::process::Command::new("rustfmt")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("skipping: rustfmt not on PATH");
        return;
    }
    let td = tempfile::tempdir().unwrap();
    let path = td.path().join("nomod.rs");
    std::fs::write(&path, "fn main(){let x=1;}\n").unwrap();
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();
    app.sync_viewport_from_editor();
    let before = app.active_editor().buffer().as_string();
    let submitted = app.submit_external_format(None);
    assert!(submitted, "precondition: a rustfmt job was submitted");

    app.dispatch_ex("set nomodifiable");

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if app.poll_format_results() {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for the rustfmt result"
        );
        std::thread::sleep(Duration::from_millis(10));
    }

    assert_eq!(
        app.active_editor().buffer().as_string(),
        before,
        "a refused format result must not change the buffer"
    );
    assert_eq!(
        app.bus.last_body_or_empty(),
        "E21: Cannot make changes, 'modifiable' is off"
    );
    assert!(
        app.bus
            .active(std::time::SystemTime::now())
            .any(|h| h.body == "E21: Cannot make changes, 'modifiable' is off"),
        "the refusal must stay active so the renderer draws it, got {:?}",
        app.bus
            .active(std::time::SystemTime::now())
            .map(|h| h.body.as_str())
            .collect::<Vec<_>>()
    );
    let _ = std::fs::remove_file(&path);
}

// ── Chord timeout ────────────────────────────────────────────────────────────

/// A chord that resolves to a binding on timeout reports that the frame must
/// repaint; a pure prefix does not.
#[test]
fn chord_timeout_redraws_when_a_binding_fires_and_not_for_a_prefix() {
    use crate::keymap_actions::AppAction;
    use hjkl_vim::Mode;
    let km_key = |c: char| {
        hjkl_keymap::KeyEvent::new(
            hjkl_keymap::KeyCode::Char(c),
            hjkl_keymap::KeyModifiers::NONE,
        )
    };
    let mut app = App::new(None, false, None, None).unwrap();
    app.app_keymap = hjkl_keymap::Keymap::new(' ');
    app.app_keymap
        .add(Mode::Normal, "q", AppAction::OpenFilePicker, "file picker")
        .unwrap();
    app.app_keymap
        .add(
            Mode::Normal,
            "qd",
            AppAction::OpenBufferPicker,
            "buffer picker",
        )
        .unwrap();
    let mut replay: Vec<hjkl_keymap::KeyEvent> = Vec::new();
    let consumed = app.dispatch_keymap(km_key('q'), 1, &mut replay);
    assert!(consumed, "q is Ambiguous and consumed");
    assert!(app.picker.is_none(), "no picker before the timeout");
    let after = Instant::now() + app.app_keymap.timeout_duration() + Duration::from_millis(1);
    assert!(
        app.tick_chord_timeout(after),
        "a timeout that fires the shorter binding must repaint"
    );
    assert!(app.picker.is_some(), "the shorter binding fired");

    // Pure prefix: only `qd` is bound, so `q` stays pending past the timeout
    // and the frame need not repaint.
    let mut prefix = App::new(None, false, None, None).unwrap();
    prefix.app_keymap = hjkl_keymap::Keymap::new(' ');
    prefix
        .app_keymap
        .add(
            Mode::Normal,
            "qd",
            AppAction::OpenBufferPicker,
            "buffer picker",
        )
        .unwrap();
    let mut replay: Vec<hjkl_keymap::KeyEvent> = Vec::new();
    let consumed = prefix.dispatch_keymap(km_key('q'), 1, &mut replay);
    assert!(consumed, "q is Pending and consumed");
    let after = Instant::now() + prefix.app_keymap.timeout_duration() + Duration::from_millis(1);
    assert!(
        !prefix.tick_chord_timeout(after),
        "a pure prefix must not report a repaint"
    );
    assert!(
        !prefix.app_keymap.pending(Mode::Normal).is_empty(),
        "timeout_resolve leaves a pure prefix in place"
    );
    assert!(prefix.picker.is_none(), "no action fired for a pure prefix");
}

// ── run / run_action ───────────────────────────────────────────────────────

/// `run_action` reports the action's messages, error and exit request.
#[test]
fn run_action_reports_messages_error_and_exit() {
    use crate::keymap_actions::AppAction;
    use hjkl_holler::Severity;

    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("tabnew");
    app.g_chord_explicit_count = true;
    let outcome = app.run_action(AppAction::Tabnext, 1, Origin::Internal);
    assert_eq!(outcome.error, None);
    assert!(
        outcome
            .messages
            .iter()
            .any(|m| m.severity == Severity::Info && m.text == "tab 1/2"),
        "Tabnext with a count reports the tab; got {:?}",
        outcome.messages
    );
    assert!(!outcome.exit);

    let failed = app.run_action(AppAction::GitFileHistory, 1, Origin::Internal);
    assert_eq!(failed.error_text(), Some("git: current buffer has no path"));
    assert!(
        failed
            .messages
            .iter()
            .any(|m| m.severity == Severity::Error && m.text == "git: current buffer has no path")
    );

    let mut quit_app = App::new(None, false, None, None).unwrap();
    let quit = quit_app.run_action(AppAction::QuitOrClose, 1, Origin::Internal);
    assert!(quit.exit, "QuitOrClose asks the app to exit");
    assert_eq!(quit.error, None);
}

/// `run(Command::Ex(..), origin)` and `dispatch_ex_from` report the same
/// outcome.
#[test]
fn run_with_an_ex_command_matches_dispatch_ex_from() {
    use crate::app::run::Command;

    let mut via_run = App::new(None, false, None, None).unwrap();
    let mut via_dispatch = App::new(None, false, None, None).unwrap();
    let ran = via_run.run(Command::Ex("set number"), Origin::Typed);
    let dispatched = via_dispatch.dispatch_ex_from("set number", Origin::Typed);
    assert_eq!(
        ran, dispatched,
        "run(Command::Ex) must match dispatch_ex_from"
    );
    assert_eq!(ran.error, None, "a plain :set must not error");

    let missing = "definitely_not_a_command";
    let mut a = App::new(None, false, None, None).unwrap();
    let mut b = App::new(None, false, None, None).unwrap();
    assert_eq!(
        a.run(Command::Ex(missing), Origin::Internal),
        b.dispatch_ex_from(missing, Origin::Internal)
    );
}

/// Only a typed origin records history; `Mapping` and `Macro` join the
/// internal kinds.
#[test]
fn only_a_typed_origin_records_history() {
    assert!(Origin::Typed.records_history());
    for origin in [
        Origin::Script,
        Origin::Internal,
        Origin::Mapping,
        Origin::Macro,
        Origin::Rpc,
    ] {
        assert!(
            !origin.records_history(),
            "{origin:?} must not record history"
        );
    }
}

/// A typed command may show a prompt, and so may a mapping or a macro (their
/// remaining keys take the key route and answer the prompt it opened); the
/// other origins refuse instead.
#[test]
fn typed_mapping_and_macro_origins_can_prompt() {
    assert!(Origin::Typed.can_prompt());
    assert!(Origin::Mapping.can_prompt());
    assert!(Origin::Macro.can_prompt());
    for origin in [Origin::Script, Origin::Internal, Origin::Rpc] {
        assert!(
            !origin.can_prompt(),
            "{origin:?} must not be able to show a prompt"
        );
    }
}

/// A key-driven prompt (the command line, search, filter) is answered by the
/// keys that follow the one that opened it: every key origin can drive one,
/// `Script` and `Internal` cannot. `Rpc` drives key prompts even though it
/// cannot show a command's own `:s///c` prompt.
#[test]
fn key_origins_can_drive_key_prompts() {
    for origin in [Origin::Typed, Origin::Mapping, Origin::Macro, Origin::Rpc] {
        assert!(
            origin.drives_key_prompts(),
            "{origin:?} must drive key prompts"
        );
    }
    for origin in [Origin::Script, Origin::Internal] {
        assert!(
            !origin.drives_key_prompts(),
            "{origin:?} must not drive key prompts"
        );
    }
    assert!(
        Origin::Rpc.drives_key_prompts() && !Origin::Rpc.can_prompt(),
        "an RPC key feed answers a key prompt but cannot show `:s///c`"
    );
}

/// An action run carries its origin for the prompt policy, but an action
/// records no history whatever origin it arrives with.
#[test]
fn a_mapping_origin_action_records_no_history() {
    use crate::keymap_actions::AppAction;

    let mut app = App::new(None, false, None, None).unwrap();
    let outcome = app.run_action(AppAction::Tabnext, 1, Origin::Mapping);
    assert_eq!(outcome.error, None);
    assert_eq!(app.last_ex_command, None, "an action is not an ex command");
    assert!(
        app.ex_history.is_empty(),
        "an action must not enter the ex history"
    );
}

/// `run(Command::Picker(..), Internal)` reports the picker action's messages,
/// carries an unknown-type warning in the outcome, and records no history.
#[test]
fn run_with_a_picker_action_reports_its_outcome_and_records_no_history() {
    use crate::app::run::Command;
    use crate::picker::PickerAction;
    use crate::picker_action::AppAction;
    use hjkl_holler::Severity;

    let tmp = tempfile::tempdir().unwrap();
    let target = tmp.path().join("picked.rs");
    std::fs::write(&target, "fn main() {}\n").unwrap();
    let mut app = App::new(None, false, None, None).unwrap();
    let outcome = app.run(
        Command::Picker(PickerAction::Custom(Box::new(AppAction::OpenPath(
            target.clone(),
        )))),
        Origin::Internal,
    );
    assert_eq!(outcome.error, None);
    assert!(!outcome.exit);
    assert!(
        outcome
            .messages
            .iter()
            .any(|m| m.text.contains("picked.rs")),
        "the open notice must surface in the outcome; got {:?}",
        outcome.messages
    );
    assert_eq!(app.last_ex_command, None, "a picker action is not ex");
    assert!(
        app.ex_history.is_empty(),
        "a picker action must not enter the ex history"
    );

    let mut unknown = App::new(None, false, None, None).unwrap();
    let outcome = unknown.run(
        Command::Picker(PickerAction::Custom(Box::new(7u32))),
        Origin::Internal,
    );
    assert_eq!(outcome.error, None, "a warning is not an error");
    assert!(
        outcome
            .messages
            .iter()
            .any(|m| m.severity == Severity::Warn && m.text == "picker: unknown action type"),
        "the unknown-type warning must surface in the outcome; got {:?}",
        outcome.messages
    );
}

/// A picker `JumpToRowCol` run through the seam moves the cursor and settles
/// the moved viewport, so the arm cannot forget its settlement.
#[test]
fn run_with_a_picker_jump_to_row_col_moves_the_cursor_and_settles() {
    use crate::app::run::Command;
    use crate::picker::PickerAction;
    use crate::picker_action::AppAction;

    let content = (0..120)
        .map(|i| format!("line {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, &content);
    app.settle();
    let before = active_view(&app);
    assert_eq!(app.last_synced_syntax_view, Some(before));
    assert!(!app.pending_recompute, "precondition: app is settled");

    let outcome = app.run(
        Command::Picker(PickerAction::Custom(Box::new(AppAction::JumpToRowCol(
            100, 2,
        )))),
        Origin::Internal,
    );

    assert_eq!(outcome.error, None);
    assert_eq!(
        app.active_editor().cursor(),
        (100, 2),
        "the picker jump must move the cursor to the requested row and col"
    );
    let now = active_view(&app);
    assert_ne!(now, before, "precondition: the active view moved");
    assert_eq!(
        app.last_synced_syntax_view,
        Some(now),
        "a picker jump must settle the moved viewport"
    );
}

// ── Menu actions through the seam ───────────────────────────────────────────

/// Tab-closing menu kinds close the right tabs through the `run` seam and
/// record no ex history.
#[test]
fn menu_tab_close_kinds_close_their_tabs_through_the_seam() {
    use crate::menu::MenuAction;

    // TabCloseRight: from the first tab, closes the two to its right.
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("tabnew");
    app.dispatch_ex("tabnew");
    app.dispatch_ex("tabprevious");
    app.dispatch_ex("tabprevious");
    assert_eq!(app.tabs.len(), 3);
    assert_eq!(app.active_tab, 0, "precondition: first tab is active");
    let history_before = app.ex_history.clone();
    app.invoke_menu_action(MenuAction::TabCloseRight);
    assert_eq!(app.tabs.len(), 1, "TabCloseRight keeps only the active tab");
    assert_eq!(
        app.ex_history, history_before,
        "a menu action records no ex"
    );

    // TabCloseLeft: from the last tab, closes the two to its left.
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("tabnew");
    app.dispatch_ex("tabnew");
    assert_eq!(app.tabs.len(), 3);
    assert_eq!(app.active_tab, 2, "precondition: last tab is active");
    app.invoke_menu_action(MenuAction::TabCloseLeft);
    assert_eq!(app.tabs.len(), 1, "TabCloseLeft keeps only the active tab");
    assert_eq!(app.active_tab, 0, "the surviving tab moves to index 0");

    // TabCloseOthers: keeps the active tab and drops the rest.
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("tabnew");
    app.dispatch_ex("tabnew");
    app.dispatch_ex("tabprevious");
    assert_eq!(app.tabs.len(), 3);
    assert_eq!(app.active_tab, 1, "precondition: middle tab is active");
    app.invoke_menu_action(MenuAction::TabCloseOthers);
    assert_eq!(
        app.tabs.len(),
        1,
        "TabCloseOthers keeps only the active tab"
    );
    assert_eq!(app.bus.last_body_or_empty(), "tabonly");
}

/// Each `menu_app_action` entry runs its app action: the file picker opens,
/// the rename hint matches the key action, the LSP commands report the
/// no-server error, diagnostics report none at the cursor, and window
/// equalize/close act on the layout.
#[test]
fn menu_kinds_with_an_app_action_dispatch_it() {
    use crate::menu::MenuAction;

    let mut app = App::new(None, false, None, None).unwrap();
    app.invoke_menu_action(MenuAction::OpenFilePicker);
    assert!(app.picker.is_some(), "OpenFilePicker must open the picker");
    app.picker = None;

    app.invoke_menu_action(MenuAction::LspRename);
    assert_eq!(
        app.bus.last_body_or_empty(),
        "use :Rename <newname> to rename",
        "LspRename must keep the key action's hint"
    );

    for (action, label) in [
        (MenuAction::LspGotoDefinition, "LspGotoDefinition"),
        (MenuAction::LspGotoReferences, "LspGotoReferences"),
        (MenuAction::LspHover, "LspHover"),
        (MenuAction::LspCodeActions, "LspCodeActions"),
    ] {
        app.invoke_menu_action(action);
        assert_eq!(
            app.bus.last_body_or_empty(),
            "LSP: not enabled (set [lsp] enabled = true in config)",
            "{label} must reach the LSP action"
        );
    }

    app.invoke_menu_action(MenuAction::DiagnosticDetail);
    assert_eq!(
        app.bus.last_body_or_empty(),
        "no diagnostics at cursor",
        "DiagnosticDetail must reach the diagnostics popup handler"
    );

    app.dispatch_ex("split");
    if let window::LayoutTree::Split { ratio, .. } = app.layout_mut() {
        *ratio = 0.3;
    }
    app.invoke_menu_action(MenuAction::WindowEqualize);
    let ratio = match app.layout() {
        window::LayoutTree::Split { ratio, .. } => *ratio,
        _ => panic!("precondition: a split layout"),
    };
    assert!(
        (ratio - 0.5).abs() < 1e-5,
        "WindowEqualize must equalize the split ratio, got {ratio}"
    );

    app.dispatch_ex("split");
    let windows_before = app.windows.iter().filter(|w| w.is_some()).count();
    app.invoke_menu_action(MenuAction::WindowClose);
    assert_eq!(
        app.windows.iter().filter(|w| w.is_some()).count(),
        windows_before - 1,
        "WindowClose must close the focused window"
    );
}

/// Menu-only LSP kinds run through the seam's envelope: restart reports its
/// message and a format with no server reports the LSP error.
#[test]
fn menu_only_lsp_kinds_run_through_the_seam() {
    use crate::menu::MenuAction;

    let mut app = App::new(None, false, None, None).unwrap();
    app.invoke_menu_action(MenuAction::LspRestart);
    assert_eq!(app.bus.last_body_or_empty(), "LSP restarted");

    app.invoke_menu_action(MenuAction::LspFormat);
    assert_eq!(
        app.bus.last_body_or_empty(),
        "LSP: not enabled (set [lsp] enabled = true in config)",
        "LspFormat must reach the format handler"
    );
}

// ── Action and menu needs ───────────────────────────────────────────────────

/// `AppAction::OpenGrepPicker` declares the shell need: with shell-out
/// disabled the action is refused with the same message `:rg` prints and the
/// picker never opens. (The refusal is the same text the handler guard used
/// before the guard moved to the gate, so this is a contract pin.)
#[test]
fn open_grep_picker_action_refuses_while_shell_out_is_disabled() {
    use crate::keymap_actions::AppAction;

    let mut app = App::new(None, false, None, None).unwrap();
    let outcome = hjkl_engine::policy::with_shell_disabled_for_test(|| {
        app.run_action(AppAction::OpenGrepPicker, 1, Origin::Internal)
    });
    assert_eq!(
        outcome.error_text(),
        Some(crate::app::command_table::SHELL_OUT_DISABLED),
        "the action's shell need must refuse with the shell-out message"
    );
    assert!(
        app.picker.is_none(),
        "a refused grep-picker action must not open the picker"
    );

    // Positive control: with shell-out allowed the action opens the picker.
    let mut allowed = App::new(None, false, None, None).unwrap();
    let outcome = allowed.run_action(AppAction::OpenGrepPicker, 1, Origin::Internal);
    assert_eq!(outcome.error, None);
    assert!(
        allowed.picker.is_some(),
        "an allowed grep-picker action opens the picker"
    );
}

/// The git hunk menu kinds declare the shell need: with shell-out disabled
/// they refuse before the handler runs, so no hunk warning follows the
/// refusal. (The old handler guard printed the same text; this pins the gate
/// that replaced it.)
#[test]
fn menu_git_hunk_actions_refuse_while_shell_out_is_disabled() {
    use crate::menu::MenuAction;

    for action in [
        MenuAction::GitStageHunk,
        MenuAction::GitUnstageHunk,
        MenuAction::GitRevertHunk,
    ] {
        let mut app = App::new(None, false, None, None).unwrap();
        hjkl_engine::policy::with_shell_disabled_for_test(|| {
            app.invoke_menu_action(action.clone());
        });
        assert_eq!(
            app.bus.last_body_or_empty(),
            crate::app::command_table::SHELL_OUT_DISABLED,
            "menu {action:?} must be refused by its shell need"
        );
    }
}

/// The git hunk menu kinds declare the file need: under the confined policy
/// an escaping buffer name is refused with the `resolve_read_path` message
/// and the handler never runs.
#[test]
fn menu_git_hunk_actions_refuse_an_escaping_buffer_name() {
    use crate::menu::MenuAction;

    let outside = tempfile::tempdir().unwrap();
    let path = outside.path().join("escape.txt");
    std::fs::write(&path, "a\nb\n").unwrap();
    for action in [
        MenuAction::GitStageHunk,
        MenuAction::GitUnstageHunk,
        MenuAction::GitRevertHunk,
        MenuAction::GitShowHunk,
    ] {
        let mut app = App::new(Some(path.clone()), false, None, None).unwrap();
        hjkl_engine::policy::with_fs_restricted_for_test(|| {
            app.invoke_menu_action(action.clone());
        });
        assert_eq!(
            app.bus.last_body_or_empty(),
            format!(
                "{}: path {} is outside the working directory (blocked in RPC mode)",
                path.display(),
                path.display()
            ),
            "menu {action:?} must refuse the escaping name"
        );
    }
}

/// `AppAction::GitFileHistory` declares the file need: under the confined fs
/// policy an escaping buffer name is refused by the gate with the
/// `resolve_read_path` message and no picker opens. The handler's own
/// `refuse_unreadable_name` guard is gone, so this refusal is the gate's.
#[test]
fn git_file_history_action_refuses_an_escaping_buffer_name() {
    use crate::keymap_actions::AppAction;

    let outside = tempfile::tempdir().unwrap();
    let path = outside.path().join("escape.txt");
    std::fs::write(&path, "a\nb\n").unwrap();
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();
    let outcome = hjkl_engine::policy::with_fs_restricted_for_test(|| {
        app.run_action(AppAction::GitFileHistory, 1, Origin::Internal)
    });
    let expected = format!(
        "{}: path {} is outside the working directory (blocked in RPC mode)",
        path.display(),
        path.display()
    );
    assert_eq!(
        outcome.error_text(),
        Some(expected.as_str()),
        "GitFileHistory must refuse the escaping name through its file need"
    );
    assert!(
        app.picker.is_none(),
        "a refused GitFileHistory action must not open the picker"
    );

    // Positive control: a name inside the working directory passes the gate
    // and reaches the handler. Pin the cwd to this package under the shared
    // CwdGuard lock so a sibling test's `chdir` cannot move it off the git
    // worktree; the guard stays alive through the assertions.
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let _cwd = crate::test_cwd::CwdGuard::enter(manifest_dir);
    let inside = tempfile::tempdir_in(manifest_dir).unwrap();
    let inside_path = inside.path().join("inside.txt");
    std::fs::write(&inside_path, "a\nb\n").unwrap();
    let mut allowed = App::new(Some(inside_path), false, None, None).unwrap();
    let outcome = hjkl_engine::policy::with_fs_restricted_for_test(|| {
        allowed.run_action(AppAction::GitFileHistory, 1, Origin::Internal)
    });
    assert_eq!(
        outcome.error_text(),
        None,
        "a name inside the working directory must pass the file gate and reach the handler"
    );
    assert!(
        allowed.picker.is_some(),
        "the git file-history picker must open for a name inside the working directory"
    );
}
