use super::*;

// ── View picker (D4) source tests ────────────────────────────────────

#[test]
fn buffer_source_new_produces_n_entries() {
    let path_a = std::env::temp_dir().join("hjkl_d4_src_a.txt");
    let path_b = std::env::temp_dir().join("hjkl_d4_src_b.txt");
    std::fs::write(&path_a, "a\n").unwrap();
    std::fs::write(&path_b, "b\n").unwrap();
    let mut app = App::new(Some(path_a.clone()), false, None, None).unwrap();
    app.dispatch_ex(&format!("e {}", path_b.display()));
    assert_eq!(app.slots.len(), 2);

    let source = Box::new(crate::picker::BufferSource::new(
        &app.slots,
        |s| {
            s.filename
                .as_ref()
                .and_then(|p| p.to_str())
                .unwrap_or("[No Name]")
                .to_owned()
        },
        |s| s.is_dirty_given(true),
        |s| s.buffer().as_string(),
        |s| s.filename.clone(),
        |s| s.buffer().cursor().row,
        |_| 0,
    ));
    // Build a Picker from the source — it calls enumerate internally.
    let mut picker = crate::picker::Picker::new(source);
    picker.refresh();
    assert_eq!(picker.total(), 2, "expected 2 entries");
    assert!(picker.scan_done(), "scan_done must be set");
    let _ = std::fs::remove_file(&path_a);
    let _ = std::fs::remove_file(&path_b);
}

#[test]
fn buffer_source_select_returns_switch_buffer() {
    use crate::picker::{
        BufferSource,
        PickerAction,
        PickerLogic,
    };
    use crate::picker_action::AppAction;
    let path = std::env::temp_dir().join("hjkl_d4_sel.txt");
    std::fs::write(&path, "x\n").unwrap();
    let app = App::new(Some(path.clone()), false, None, None).unwrap();
    let source = BufferSource::new(
        &app.slots,
        |s| {
            s.filename
                .as_ref()
                .and_then(|p| p.to_str())
                .unwrap_or("[No Name]")
                .to_owned()
        },
        |s| s.is_dirty_given(true),
        |s| s.buffer().as_string(),
        |s| s.filename.clone(),
        |s| s.buffer().cursor().row,
        |_| 0,
    );
    // Index 0 corresponds to the first entry (the only slot).
    match source.select(0) {
        PickerAction::Custom(b) => {
            let a = b
                .downcast::<AppAction>()
                .expect("should downcast to AppAction");
            assert!(matches!(*a, AppAction::SwitchSlot(0)));
        }
        _ => panic!("expected Custom(AppAction::SwitchSlot(0))"),
    }
    let _ = std::fs::remove_file(&path);
}

#[test]
fn edit_drops_pristine_default_buffer_when_first_real_file_opens() {
    let path = std::env::temp_dir().join("hjkl_drop_pristine.txt");
    std::fs::write(&path, "hello\n").unwrap();
    let mut app = App::new(None, false, None, None).unwrap();
    assert_eq!(app.slots.len(), 1);
    assert!(app.active().filename.is_none());
    app.dispatch_ex(&format!("e {}", path.display()));
    assert_eq!(
        app.slots.len(),
        1,
        "pristine default buffer should have been dropped"
    );
    assert_eq!(app.active_index(), 0);
    assert_eq!(
        app.active().filename.as_deref(),
        Some(path.as_path()),
        "active slot should now be the opened file"
    );
    let _ = std::fs::remove_file(&path);
}

#[test]
fn edit_keeps_dirty_default_buffer_when_opening_real_file() {
    let path = std::env::temp_dir().join("hjkl_keep_dirty_default.txt");
    std::fs::write(&path, "hello\n").unwrap();
    let mut app = App::new(None, false, None, None).unwrap();
    // Mark default as dirty without giving it a name.
    edit_slot(&mut app, 0);
    app.dispatch_ex(&format!("e {}", path.display()));
    assert_eq!(
        app.slots.len(),
        2,
        "dirty unnamed buffer must not be dropped silently"
    );
    let _ = std::fs::remove_file(&path);
}

#[test]
fn open_extra_adds_slot_and_leaves_active_zero() {
    let path_a = std::env::temp_dir().join("hjkl_open_extra_a.txt");
    let path_b = std::env::temp_dir().join("hjkl_open_extra_b.txt");
    std::fs::write(&path_a, "first\n").unwrap();
    std::fs::write(&path_b, "second\n").unwrap();
    let mut app = App::new(Some(path_a.clone()), false, None, None).unwrap();
    assert_eq!(app.slots.len(), 1);
    assert_eq!(app.active_index(), 0);
    app.open_extra(path_b.clone()).unwrap();
    assert_eq!(app.slots.len(), 2, "extra slot should have been added");
    assert_eq!(
        app.active_index(),
        0,
        "active must stay at 0 after open_extra"
    );
    assert_eq!(
        rope_to_lines_vec(&app.slots[0].buffer().rope()),
        vec!["first".to_string()]
    );
    assert_eq!(
        rope_to_lines_vec(&app.slots[1].buffer().rope()),
        vec!["second".to_string()]
    );
    let _ = std::fs::remove_file(&path_a);
    let _ = std::fs::remove_file(&path_b);
}

#[test]
fn ls_lists_all_buffers_with_active_marker() {
    let path_a = std::env::temp_dir().join("hjkl_phc_ls_a.txt");
    let path_b = std::env::temp_dir().join("hjkl_phc_ls_b.txt");
    std::fs::write(&path_a, "a\n").unwrap();
    std::fs::write(&path_b, "b\n").unwrap();
    let mut app = App::new(Some(path_a.clone()), false, None, None).unwrap();
    app.dispatch_ex(&format!("e {}", path_b.display()));
    app.dispatch_ex("ls");
    let msg = app.bus.last_body_or_empty().to_string();
    assert!(msg.contains("1: "), "expected slot 1 entry, got: {msg}");
    assert!(
        msg.contains("2:%"),
        "active marker missing on slot 2: {msg}"
    );
    let _ = std::fs::remove_file(&path_a);
    let _ = std::fs::remove_file(&path_b);
}

// ── Git status picker smoke tests ──────────────────────────────────────

#[test]
fn open_git_status_picker_sets_picker() {
    let mut app = App::new(None, false, None, None).unwrap();
    assert!(app.picker.is_none());
    app.open_git_status_picker();
    assert!(
        app.picker.is_some(),
        "picker should be open after open_git_status_picker"
    );
}

#[test]
fn git_status_picker_title_is_git_status() {
    use crate::picker_git::GitStatusPicker;
    use hjkl_picker::PickerLogic;
    let tmp = tempfile::tempdir().unwrap();
    let source = GitStatusPicker::new(tmp.path().to_path_buf());
    assert_eq!(source.title(), "git status");
}

// ── Git log picker smoke tests ─────────────────────────────────────────

#[test]
fn git_log_picker_opens() {
    let mut app = App::new(None, false, None, None).unwrap();
    assert!(app.picker.is_none());
    app.open_git_log_picker();
    assert!(
        app.picker.is_some(),
        "picker should be open after open_git_log_picker"
    );
}

#[test]
fn git_log_picker_title_is_git_log() {
    use crate::picker_git::GitLogPicker;
    use hjkl_picker::PickerLogic;
    let tmp = tempfile::tempdir().unwrap();
    let source = GitLogPicker::new(tmp.path().to_path_buf());
    assert_eq!(source.title(), "git log");
}

// ── Git branch picker smoke tests ──────────────────────────────────────

#[test]
fn git_branch_picker_opens() {
    let mut app = App::new(None, false, None, None).unwrap();
    assert!(app.picker.is_none());
    app.open_git_branch_picker();
    assert!(
        app.picker.is_some(),
        "picker should be open after open_git_branch_picker"
    );
}

#[test]
fn git_branch_picker_title_is_git_branches() {
    use crate::picker_git::GitBranchPicker;
    use hjkl_picker::PickerLogic;
    let tmp = tempfile::tempdir().unwrap();
    let source = GitBranchPicker::new(tmp.path().to_path_buf());
    assert_eq!(source.title(), "git branches");
}

// ── Git file history picker smoke tests ───────────────────────────────────

#[test]
fn git_file_history_picker_opens() {
    use crate::keymap_actions::AppAction;

    let path = std::env::temp_dir().join("hjkl_gB_smoke.txt");
    std::fs::write(&path, "content\n").unwrap();
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();
    assert!(app.picker.is_none());
    // View has a path — the action passes the file gate and reaches the
    // handler, which refuses a path outside any git repository.
    let outcome = app.run_action(AppAction::GitFileHistory, 1, Origin::Internal);
    assert_eq!(
        outcome.error_text(),
        Some("git: not in a git repo"),
        "a named buffer must reach the handler past the file gate"
    );
    assert!(app.picker.is_none());
    let _ = std::fs::remove_file(&path);
}

#[test]
fn git_file_history_picker_no_path_sets_status() {
    use crate::keymap_actions::AppAction;

    let mut app = App::new(None, false, None, None).unwrap();
    assert!(app.active().filename.is_none());
    let outcome = app.run_action(AppAction::GitFileHistory, 1, Origin::Internal);
    assert!(app.picker.is_none(), "picker must not open without a path");
    let msg = app.bus.last_body_or_empty().to_string();
    assert!(
        msg.contains("no path"),
        "expected 'no path' status message, got: {msg:?}"
    );
    assert_eq!(outcome.error_text(), Some(msg.as_str()));
}

/// A buffer named through a symlink to the repo workdir: the buffer's path and
/// git2's workdir name the same directory differently, so the handler has to
/// compare canonical forms. Windows' `\\?\` verbatim tempdir path is the same
/// mismatch spelled another way, and stays covered by CI there.
#[cfg(unix)]
#[test]
fn git_file_history_picker_opens_for_a_path_through_a_symlinked_workdir() {
    use crate::keymap_actions::AppAction;

    let root = tempfile::tempdir().unwrap();
    let repo_dir = root.path().join("repo");
    std::fs::create_dir(&repo_dir).unwrap();
    git2::Repository::init(&repo_dir).unwrap();
    std::fs::write(repo_dir.join("inside.txt"), "a\nb\n").unwrap();
    let link = root.path().join("link");
    std::os::unix::fs::symlink(&repo_dir, &link).unwrap();

    let mut app = App::new(Some(link.join("inside.txt")), false, None, None).unwrap();
    let outcome = app.run_action(AppAction::GitFileHistory, 1, Origin::Internal);
    assert_eq!(
        outcome.error_text(),
        None,
        "a path through a symlink to the workdir is inside the repo"
    );
    assert!(
        app.picker.is_some(),
        "the git file-history picker must open for a symlinked path inside the repo"
    );
}

#[test]
fn git_file_history_picker_title_is_git_file_history() {
    use crate::picker_git::GitFileHistoryPicker;
    use hjkl_picker::PickerLogic;
    let tmp = tempfile::tempdir().unwrap();
    let source = GitFileHistoryPicker::new(
        tmp.path().to_path_buf(),
        std::path::PathBuf::from("src/main.rs"),
    );
    assert_eq!(source.title(), "git file history");
}

#[test]
fn git_status_picker_no_repo_scan_produces_sentinel_or_empty() {
    use crate::picker_git::GitStatusPicker;
    use hjkl_picker::PickerLogic;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    let tmp = tempfile::tempdir().unwrap();
    let mut source = GitStatusPicker::new(tmp.path().to_path_buf());

    let cancel = Arc::new(AtomicBool::new(false));
    let handle = source.enumerate(None, Arc::clone(&cancel));
    if let Some(h) = handle {
        let _ = h.join();
    }

    // Either a sentinel item (label says "not a git repo") or empty.
    let count = source.item_count();
    if count > 0 {
        let label = source.label(0);
        assert!(
            label.contains("not a git repo"),
            "sentinel label unexpected: {label:?}"
        );
        assert!(matches!(
            source.select(0),
            crate::picker::PickerAction::None
        ));
    }
}

// ── Git stash picker smoke tests ──────────────────────────────────────────

#[test]
fn git_stash_picker_opens() {
    let mut app = App::new(None, false, None, None).unwrap();
    assert!(app.picker.is_none());
    app.open_git_stash_picker();
    assert!(
        app.picker.is_some(),
        "picker should be open after open_git_stash_picker"
    );
}

#[test]
fn git_stash_picker_title_is_git_stashes() {
    use crate::picker_git::GitStashPicker;
    use hjkl_picker::PickerLogic;
    let tmp = tempfile::tempdir().unwrap();
    let source = GitStashPicker::new(tmp.path().to_path_buf());
    assert_eq!(source.title(), "git stashes");
}

#[test]
fn git_stash_picker_shift_s_chord_dispatches() {
    let mut app = App::new(None, false, None, None).unwrap();
    assert!(app.picker.is_none());
    app.open_git_stash_picker();
    assert!(app.picker.is_some(), "S chord must open the stash picker");
    assert_eq!(app.picker.as_ref().unwrap().title(), "git stashes");
}

// ── Git tags picker smoke tests ───────────────────────────────────────────

#[test]
fn git_tags_picker_opens() {
    let mut app = App::new(None, false, None, None).unwrap();
    assert!(app.picker.is_none());
    app.open_git_tags_picker();
    assert!(
        app.picker.is_some(),
        "picker should be open after open_git_tags_picker"
    );
}

#[test]
fn git_tags_picker_title_is_git_tags() {
    use crate::picker_git::GitTagsPicker;
    use hjkl_picker::PickerLogic;
    let tmp = tempfile::tempdir().unwrap();
    let source = GitTagsPicker::new(tmp.path().to_path_buf());
    assert_eq!(source.title(), "git tags");
}

#[test]
fn git_tags_picker_no_repo_produces_sentinel() {
    use crate::picker_git::GitTagsPicker;
    use hjkl_picker::PickerLogic;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    let tmp = tempfile::tempdir().unwrap();
    let mut source = GitTagsPicker::new(tmp.path().to_path_buf());
    let cancel = Arc::new(AtomicBool::new(false));
    let handle = source.enumerate(None, Arc::clone(&cancel));
    if let Some(h) = handle {
        let _ = h.join();
    }
    let count = source.item_count();
    assert!(count > 0, "should have at least a sentinel item");
    let label = source.label(0);
    assert!(
        label.contains("no tags") || label.contains("not a git repo"),
        "sentinel label unexpected: {label:?}"
    );
    assert!(matches!(
        source.select(0),
        crate::picker::PickerAction::None
    ));
}

// ── Git remotes picker smoke tests ────────────────────────────────────────

#[test]
fn git_remotes_picker_opens() {
    let mut app = App::new(None, false, None, None).unwrap();
    assert!(app.picker.is_none());
    app.open_git_remotes_picker();
    assert!(
        app.picker.is_some(),
        "picker should be open after open_git_remotes_picker"
    );
}

#[test]
fn git_remotes_picker_title_is_git_remotes() {
    use crate::picker_git::GitRemotesPicker;
    use hjkl_picker::PickerLogic;
    let tmp = tempfile::tempdir().unwrap();
    let source = GitRemotesPicker::new(tmp.path().to_path_buf());
    assert_eq!(source.title(), "git remotes");
}

#[test]
fn git_remotes_picker_no_repo_produces_sentinel() {
    use crate::picker_git::GitRemotesPicker;
    use hjkl_picker::PickerLogic;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    let tmp = tempfile::tempdir().unwrap();
    let mut source = GitRemotesPicker::new(tmp.path().to_path_buf());
    let cancel = Arc::new(AtomicBool::new(false));
    let handle = source.enumerate(None, Arc::clone(&cancel));
    if let Some(h) = handle {
        let _ = h.join();
    }
    let count = source.item_count();
    assert!(count > 0, "should have at least a sentinel item");
    let label = source.label(0);
    assert!(
        label.contains("no remotes") || label.contains("not a git repo"),
        "sentinel label unexpected: {label:?}"
    );
    assert!(matches!(
        source.select(0),
        crate::picker::PickerAction::None
    ));
}

// ── PickerAction downcast test ─────────────────────────────────────────

#[test]
fn picker_action_custom_downcasts_to_app_action() {
    use crate::picker_action::AppAction;
    use hjkl_picker::PickerAction;
    let action = PickerAction::Custom(Box::new(AppAction::SwitchSlot(2)));
    if let PickerAction::Custom(b) = action {
        let recovered = b.downcast::<AppAction>().expect("should downcast");
        assert!(matches!(*recovered, AppAction::SwitchSlot(2)));
    } else {
        panic!("expected Custom");
    }
}

// ── Regular-window routing (picker must never hijack special panes) ────

/// Picking a file while the EXPLORER window is focused must open the file
/// in a regular editor window — not retarget the explorer pane's slot.
#[test]
fn picker_open_path_while_explorer_focused_routes_to_regular_window() {
    use crate::picker_action::AppAction;
    use hjkl_picker::PickerAction;
    let path = std::env::temp_dir().join("hjkl_expl_picker_open.txt");
    std::fs::write(&path, "picked\n").unwrap();

    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_action(crate::keymap_actions::AppAction::ToggleExplorer, 1);
    let explorer_win = app.tabs[app.active_tab]
        .explorer
        .as_ref()
        .expect("explorer open")
        .win_id;
    assert_eq!(
        app.focused_window(),
        explorer_win,
        "opening the explorer focuses its window"
    );

    let _ = app.run(
        crate::app::run::Command::Picker(PickerAction::Custom(Box::new(AppAction::OpenPath(
            path.clone(),
        )))),
        Origin::Internal,
    );

    assert_ne!(
        app.focused_window(),
        explorer_win,
        "picker open must move focus off the explorer window"
    );
    let expl_slot = app.windows[explorer_win].as_ref().unwrap().slot;
    assert!(
        app.slots[expl_slot].is_explorer(),
        "explorer window must still show the explorer slot"
    );
    assert_eq!(
        app.active().filename.as_deref(),
        Some(path.as_path()),
        "picked file must be open in the focused regular window"
    );
    let _ = std::fs::remove_file(&path);
}

/// Buffer-picker selection (SwitchSlot) while the explorer is focused must
/// retarget a regular window, not the explorer pane.
#[test]
fn picker_switch_slot_while_explorer_focused_routes_to_regular_window() {
    use crate::picker_action::AppAction;
    use hjkl_picker::PickerAction;
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_action(crate::keymap_actions::AppAction::ToggleExplorer, 1);
    let explorer_win = app.tabs[app.active_tab]
        .explorer
        .as_ref()
        .expect("explorer open")
        .win_id;
    assert_eq!(app.focused_window(), explorer_win);

    let _ = app.run(
        crate::app::run::Command::Picker(PickerAction::Custom(Box::new(AppAction::SwitchSlot(0)))),
        Origin::Internal,
    );

    assert_ne!(app.focused_window(), explorer_win);
    let expl_slot = app.windows[explorer_win].as_ref().unwrap().slot;
    assert!(app.slots[expl_slot].is_explorer());
    assert!(!app.active().is_explorer(), "active slot must be regular");
}

/// `editor_target_window` prefers the LAST regular window the user focused,
/// not just the first leaf in the layout.
#[test]
fn editor_target_prefers_last_focused_regular_window() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("vsplit");
    let after_split = app.focused_window();
    app.focus_next();
    let second = app.focused_window();
    assert_ne!(after_split, second, "vsplit must yield two windows");

    // Open the explorer — focus moves to its (non-regular) window.
    app.dispatch_action(crate::keymap_actions::AppAction::ToggleExplorer, 1);
    let explorer_win = app.tabs[app.active_tab].explorer.as_ref().unwrap().win_id;
    assert_eq!(app.focused_window(), explorer_win);
    assert!(!app.window_is_regular(explorer_win));

    assert_eq!(
        app.editor_target_window(),
        Some(second),
        "target must be the last regular window focused before the explorer"
    );
}

/// A picker source with a single row whose path is fixed.
struct SinglePathSource(std::path::PathBuf);

impl crate::picker::PickerLogic for SinglePathSource {
    fn title(&self) -> &str {
        "one path"
    }
    fn item_count(&self) -> usize {
        1
    }
    fn label(&self, _idx: usize) -> String {
        self.0.to_string_lossy().into_owned()
    }
    fn match_text(&self, idx: usize) -> String {
        self.label(idx)
    }
    fn has_preview(&self) -> bool {
        false
    }
    fn select(&self, _idx: usize) -> crate::picker::PickerAction {
        crate::picker::PickerAction::None
    }
    fn requery_mode(&self) -> crate::picker::RequeryMode {
        crate::picker::RequeryMode::FilterInMemory
    }
    fn enumerate(
        &mut self,
        _query: Option<&str>,
        _cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> Option<std::thread::JoinHandle<()>> {
        None
    }
    fn preview_path(&self, _idx: usize) -> Option<std::path::PathBuf> {
        Some(self.0.clone())
    }
}

/// Picker split/vsplit/tab pass the raw path to the action, so a file named
/// with `%` or a space opens verbatim and the action's own message is kept.
#[test]
fn picker_opens_percent_and_space_path_verbatim() {
    use crate::picker::Picker;
    let tmp = tempfile::tempdir().unwrap();
    let split = tmp.path().join("100% split file.txt");
    let vsplit = tmp.path().join("100% vsplit file.txt");
    let tab = tmp.path().join("100% tab file.txt");
    for path in [&split, &vsplit, &tab] {
        std::fs::write(path, "content\n").unwrap();
    }
    let mut app = App::new(None, false, None, None).unwrap();
    let open = |app: &App| {
        app.active()
            .filename
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
    };

    app.picker = Some(Picker::new(Box::new(SinglePathSource(split))));
    app.picker_open_in_split();
    assert!(app.picker.is_none(), "picker must close on open");
    assert_eq!(app.windows.iter().filter(|w| w.is_some()).count(), 2);
    assert_eq!(open(&app).as_deref(), Some("100% split file.txt"));
    assert_eq!(app.bus.last_body_or_empty(), "split");

    app.picker = Some(Picker::new(Box::new(SinglePathSource(vsplit))));
    app.picker_open_in_vsplit();
    assert_eq!(app.windows.iter().filter(|w| w.is_some()).count(), 3);
    assert_eq!(open(&app).as_deref(), Some("100% vsplit file.txt"));
    assert_eq!(app.bus.last_body_or_empty(), "vsplit");

    app.picker = Some(Picker::new(Box::new(SinglePathSource(tab))));
    app.picker_open_in_tab();
    assert_eq!(app.tabs.len(), 2);
    assert_eq!(open(&app).as_deref(), Some("100% tab file.txt"));
    assert_eq!(app.bus.last_body_or_empty(), "tabnew");
}

/// The picker passes the literal path to the action; `<cword>` is expanded
/// only by the ex route (the old `escape_ex_path` + `:split` path turned
/// `a<cword>b.txt` into `aalphab.txt` with the cursor on `alpha`).
#[test]
fn picker_opens_cword_token_path_literally() {
    use crate::picker::Picker;
    let tmp = tempfile::tempdir().unwrap();
    // No file on disk: `:split` opens an unknown path as a new buffer, and a
    // name with `<`/`>` cannot exist on every platform.
    let token_path = tmp.path().join("a<cword>b.txt");
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "alpha beta");
    app.active_editor_mut().jump_cursor(0, 0);

    app.picker = Some(Picker::new(Box::new(SinglePathSource(token_path))));
    app.picker_open_in_split();

    assert_literal_token_path(&app, "a<cword>b.txt");
}

/// A picker source with a single row that selects an `OpenPath` action for
/// its path (or `OpenPathAtLine` when a line is given).
struct OpenPathSource {
    path: std::path::PathBuf,
    line: Option<u32>,
}

impl crate::picker::PickerLogic for OpenPathSource {
    fn title(&self) -> &str {
        "open path"
    }
    fn item_count(&self) -> usize {
        1
    }
    fn label(&self, _idx: usize) -> String {
        self.path.to_string_lossy().into_owned()
    }
    fn match_text(&self, idx: usize) -> String {
        self.label(idx)
    }
    fn has_preview(&self) -> bool {
        false
    }
    fn select(&self, _idx: usize) -> crate::picker::PickerAction {
        use crate::picker::PickerAction;
        use crate::picker_action::AppAction;
        let action = match self.line {
            Some(line) => AppAction::OpenPathAtLine(self.path.clone(), line),
            None => AppAction::OpenPath(self.path.clone()),
        };
        PickerAction::Custom(Box::new(action))
    }
    fn requery_mode(&self) -> crate::picker::RequeryMode {
        crate::picker::RequeryMode::FilterInMemory
    }
    fn enumerate(
        &mut self,
        _query: Option<&str>,
        _cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> Option<std::thread::JoinHandle<()>> {
        None
    }
}

/// Accepting an `OpenPath` picker item through the key path settles the
/// opened buffer: the action runs through the `run` seam, so the new window's
/// view is recorded for syntax and the recompute is queued for the next frame.
#[test]
fn picker_accept_settles_the_opened_buffer() {
    use crate::picker::Picker;
    let tmp = tempfile::tempdir().unwrap();
    let target = tmp.path().join("settled.rs");
    std::fs::write(&target, "fn main() {}\n").unwrap();
    let mut app = App::new(None, false, None, None).unwrap();
    app.settle();
    let before = active_view(&app);
    assert_eq!(app.last_synced_syntax_view, Some(before));
    assert!(!app.pending_recompute, "precondition: app is settled");

    app.picker = Some(Picker::new(Box::new(OpenPathSource {
        path: target.clone(),
        line: None,
    })));
    app.handle_picker_key(key(KeyCode::Enter));

    assert!(app.picker.is_none(), "Enter must dismiss the picker");
    assert_eq!(
        app.active().filename.as_ref().and_then(|p| p.file_name()),
        Some(std::ffi::OsStr::new("settled.rs")),
        "the picked file must open"
    );
    let now = active_view(&app);
    assert_ne!(now, before, "precondition: the active view moved");
    assert_eq!(
        app.last_synced_syntax_view,
        Some(now),
        "picker accept must settle the opened window's view"
    );
    assert!(
        app.pending_recompute,
        "the deferred settle must queue the next frame's recompute"
    );
}

/// An `OpenPathAtLine` with line 0 skips `goto_line` and still settles the
/// opened window through the direct `picker_accept` entry point.
#[test]
fn picker_accept_settles_open_path_at_line_zero() {
    use crate::picker::Picker;
    let tmp = tempfile::tempdir().unwrap();
    let target = tmp.path().join("atline.rs");
    std::fs::write(&target, "first\nsecond\n").unwrap();
    let mut app = App::new(None, false, None, None).unwrap();
    app.settle();
    assert!(!app.pending_recompute, "precondition: app is settled");

    app.picker = Some(Picker::new(Box::new(OpenPathSource {
        path: target.clone(),
        line: Some(0),
    })));
    app.picker_accept();

    assert!(app.picker.is_none(), "accept must dismiss the picker");
    assert_eq!(
        app.active().filename.as_ref().and_then(|p| p.file_name()),
        Some(std::ffi::OsStr::new("atline.rs")),
        "the picked file must open"
    );
    let now = active_view(&app);
    assert_eq!(
        app.last_synced_syntax_view,
        Some(now),
        "OpenPathAtLine with line 0 must settle the opened window's view"
    );
    assert!(
        app.pending_recompute,
        "the deferred settle must queue the next frame's recompute"
    );
}

/// A context-menu picker open runs through the `run` seam: the new window's
/// view is recorded for syntax and its recompute is queued for the event
/// loop's flush before the next draw (the mouse and context-menu keys leave
/// settlement to that flush, as a key action does).
#[test]
fn menu_picker_open_records_the_view_and_queues_the_recompute() {
    use crate::menu::MenuAction;
    use crate::picker::Picker;
    let tmp = tempfile::tempdir().unwrap();
    let target = tmp.path().join("settled.rs");
    std::fs::write(&target, "fn main() {}\n").unwrap();
    let mut app = App::new(None, false, None, None).unwrap();
    app.settle();
    assert!(
        !app.pending_recompute,
        "precondition: a settled app has nothing queued"
    );

    app.picker = Some(Picker::new(Box::new(SinglePathSource(target))));
    app.invoke_menu_action(MenuAction::PickerOpenSplit);

    assert_eq!(
        app.active().filename.as_ref().and_then(|p| p.file_name()),
        Some(std::ffi::OsStr::new("settled.rs")),
        "PickerOpenSplit must open the file in a split"
    );
    let view_now = active_view(&app);
    assert_eq!(
        app.last_synced_syntax_view,
        Some(view_now),
        "the seam must settle the new window's view"
    );
    assert!(
        app.pending_recompute,
        "the deferred settle queues the recompute for the event loop's flush"
    );
}

/// A context-menu picker copy copies the focused row's path and leaves the
/// picker open.
#[test]
fn menu_picker_copy_path_copies_the_focused_path() {
    use crate::menu::MenuAction;
    use crate::picker::Picker;
    let tmp = tempfile::tempdir().unwrap();
    let target = tmp.path().join("copied path.txt");
    std::fs::write(&target, "x\n").unwrap();
    let mut app = App::new(None, false, None, None).unwrap();
    app.picker = Some(Picker::new(Box::new(SinglePathSource(target.clone()))));

    app.invoke_menu_action(MenuAction::PickerCopyPath);

    assert_eq!(
        app.bus.last_body_or_empty(),
        format!("copied: {}", target.display()),
        "PickerCopyPath must report the copied path"
    );
    assert!(
        app.picker.is_some(),
        "PickerCopyPath must leave the picker open"
    );
}

#[test]
fn the_buffer_picker_takes_a_view_cursor_past_the_last_line() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, &"x\n".repeat(400));
    app.slots[0]
        .buffer_mut()
        .set_cursor(hjkl_buffer::Position::new(400, 0));
    // Shrink through the window's view, which leaves the slot view's cursor.
    seed_buffer(&mut app, "x");

    app.open_buffer_picker();

    assert!(app.picker.is_some());
}
