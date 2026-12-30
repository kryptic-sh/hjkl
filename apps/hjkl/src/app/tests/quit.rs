//! Quitting and closing never drop unsaved text.

use super::*;
use tempfile::TempDir;

/// An app on the file `a.txt`, holding `a`.
fn app_on_a() -> (App, TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.txt");
    std::fs::write(&a, "a\n").unwrap();
    let app = App::new(Some(a), false, None, None).unwrap();
    (app, dir)
}

/// [`app_on_a`] with `b.txt` opened after it and focused.
fn app_on_a_and_b() -> (App, TempDir) {
    let (mut app, dir) = app_on_a();
    let b = dir.path().join("b.txt");
    std::fs::write(&b, "b\n").unwrap();
    app.dispatch_ex(&format!("e {}", b.display()));
    (app, dir)
}

/// One key through the steps of the event loop.
pub(super) fn press(app: &mut App, k: KeyEvent) {
    app.handle_key_event(k);
    app.maybe_reconcile_explorer();
}

/// [`press`] each character of `text`, `\n` being `<CR>`.
pub(super) fn keys(app: &mut App, text: &str) {
    for c in text.chars() {
        let code = match c {
            '\n' => KeyCode::Enter,
            c => KeyCode::Char(c),
        };
        press(app, key(code));
    }
}

fn ctrl_w_q(app: &mut App) {
    press(app, ctrl_key('w'));
    press(app, key(KeyCode::Char('q')));
}

pub(super) fn esc(app: &mut App) {
    press(app, key(KeyCode::Esc));
}

/// Plant a swap newer than the file of slot `idx`, holding `body`, and offer
/// its recovery.
fn plant_swap(app: &mut App, dir: &TempDir, idx: usize, body: &str) -> std::path::PathBuf {
    use hjkl_app::swap::{
        self,
        SwapHeader,
    };
    let file = app.slots[idx].filename.clone().unwrap();
    let swap_path = dir.path().join(format!("{idx}.swp"));
    let header = SwapHeader {
        magic: SwapHeader::MAGIC,
        version: SwapHeader::VERSION,
        canonical_path: file.display().to_string(),
        file_mtime_unix_ms: 0,
        write_time_unix_ms: swap::now_unix_ms() + 60_000,
        cursor: (0, 0),
        writer_pid: std::process::id(),
    };
    swap::write_swap(&swap_path, &header, &ropey::Rope::from_str(body)).unwrap();
    app.slots[idx].set_test_swap_path(Some(swap_path.clone()));
    assert!(app.check_recovery_on_open(idx));
    swap_path
}

fn swap_body(path: &std::path::Path) -> String {
    hjkl_app::swap::read_swap(path).unwrap().1
}

/// Open `name`, holding its own stem, without focusing it.
fn open_extra(app: &mut App, dir: &TempDir, name: &str) {
    let path = dir.path().join(name);
    std::fs::write(&path, format!("{}\n", &name[..1])).unwrap();
    app.open_extra(path).unwrap();
}

/// A directory of two files as the working directory, and an app on an unnamed
/// buffer holding unsaved text, with the explorer's trash kept inside `dir`.
pub(super) fn explorer_setup() -> (App, TempDir, crate::test_cwd::CwdGuard) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("x.txt"), "x\n").unwrap();
    std::fs::write(dir.path().join("y.txt"), "y\n").unwrap();
    let cwd = crate::test_cwd::CwdGuard::enter(dir.path());
    let mut app = App::new(None, false, None, None).unwrap();
    keys(&mut app, "iunsaved");
    esc(&mut app);
    (app, dir, cwd)
}

pub(super) fn open_explorer(app: &mut App, dir: &TempDir) {
    keys(app, " e");
    assert!(app.explorer_buf_focused());
    app.tabs[app.active_tab]
        .explorer
        .as_mut()
        .unwrap()
        .trash_root = hjkl_app::trash::TrashRoot::At(dir.path().join(".trash"));
}

fn last_message(app: &App) -> String {
    app.bus.last_body_or_empty().to_string()
}

fn text(app: &App, idx: usize) -> String {
    app.slots[idx].buffer().rope().to_string()
}

#[test]
fn ctrl_w_q_in_the_last_window_refuses_to_drop_unsaved_changes() {
    let (mut app, dir) = app_on_a();
    edit_focused(&mut app);
    let swap = dir.path().join("a.swp");
    let header = hjkl_app::swap::SwapHeader {
        magic: hjkl_app::swap::SwapHeader::MAGIC,
        version: hjkl_app::swap::SwapHeader::VERSION,
        canonical_path: String::new(),
        file_mtime_unix_ms: 0,
        write_time_unix_ms: hjkl_app::swap::now_unix_ms(),
        cursor: (0, 0),
        writer_pid: std::process::id(),
    };
    hjkl_app::swap::write_swap(&swap, &header, &ropey::Rope::from_str("swap")).unwrap();
    app.slots[0].set_test_swap_path(Some(swap.clone()));

    ctrl_w_q(&mut app);

    assert!(!app.exit_requested);
    assert!(last_message(&app).contains("E37"), "{}", last_message(&app));
    assert!(app.is_dirty(0));
    assert!(swap.exists());
}

#[test]
fn ctrl_w_q_with_other_buffers_open_closes_the_buffer_as_colon_q_does() {
    let (mut app, _dir) = app_on_a_and_b();

    ctrl_w_q(&mut app);

    assert!(!app.exit_requested);
    assert_eq!(app.slots.len(), 1);
}

#[test]
fn colon_q_on_a_modified_buffer_among_several_refuses_with_e37() {
    let (mut app, _dir) = app_on_a_and_b();
    edit_focused(&mut app);

    app.dispatch_ex("q");

    assert!(last_message(&app).contains("E37"), "{}", last_message(&app));
    assert_eq!(app.slots.len(), 2);
    assert!(app.is_dirty(1));
}

/// Open the quickfix dock, listing one entry in the current file, and focus it.
fn open_quickfix(app: &mut App) {
    let file = app.slots[0].filename.clone().unwrap();
    keys(
        app,
        &format!(":cgetexpr \"{}:1:x\"\n:copen\n", file.display()),
    );
    assert!(app.tabs[app.active_tab].bottom_dock.is_some());
    if !app.is_bottom_dock(app.focused_window()) {
        press(app, ctrl_key('w'));
        keys(app, "j");
    }
    assert!(app.is_bottom_dock(app.focused_window()));
}

/// `[a (modified), explorer, b]`: quit twice with `quit`.
fn quit_twice_beside_the_explorer(quit: fn(&mut App)) {
    let (mut app, dir) = app_on_a();
    let _cwd = crate::test_cwd::CwdGuard::enter(dir.path());
    std::fs::write(dir.path().join("b.txt"), "b\n").unwrap();
    edit_focused(&mut app);
    open_explorer(&mut app, &dir);
    keys(&mut app, ":e b.txt\n");

    quit(&mut app);
    quit(&mut app);

    assert!(!app.exit_requested);
    assert_eq!(text(&app, 0), "+a");
    assert!(last_message(&app).contains("E37"), "{}", last_message(&app));
    assert!(
        last_message(&app).contains("a.txt"),
        "{}",
        last_message(&app)
    );
}

#[test]
fn colon_q_beside_the_explorer_never_drops_a_hidden_modified_buffer() {
    quit_twice_beside_the_explorer(|app| keys(app, ":q\n"));
}

#[test]
fn ctrl_w_q_beside_the_explorer_never_drops_a_hidden_modified_buffer() {
    quit_twice_beside_the_explorer(ctrl_w_q);
}

#[test]
fn colon_bwipeout_beside_the_explorer_never_drops_a_hidden_modified_buffer() {
    quit_twice_beside_the_explorer(|app| {
        if app.real_slot_count() > 1 {
            keys(app, ":bw\n");
        } else {
            keys(app, ":q\n");
        }
    });
}

#[test]
fn bdelete_in_the_explorer_closes_it_and_touches_no_file_or_buffer() {
    let (mut app, dir, _cwd) = explorer_setup();
    open_explorer(&mut app, &dir);

    keys(&mut app, ":bd\n");
    keys(&mut app, "j");

    assert!(dir.path().join("x.txt").exists());
    assert!(dir.path().join("y.txt").exists());
    assert_eq!(app.slots.len(), 1);
    assert_eq!(text(&app, 0), "unsaved");
    assert!(app.tabs[app.active_tab].left_dock.is_none());
}

#[test]
fn bdelete_of_the_only_buffer_beside_the_explorer_leaves_an_empty_buffer() {
    let (mut app, dir, _cwd) = explorer_setup();
    keys(&mut app, "u");
    open_explorer(&mut app, &dir);

    press(&mut app, ctrl_key('w'));
    keys(&mut app, "l:bd!\n e");

    assert_eq!(app.real_slot_count(), 1);
    assert!(!app.active().is_special());
}

#[test]
fn bdelete_in_the_cmdline_window_closes_it_and_keeps_the_buffer() {
    let (mut app, _dir) = app_on_a();
    edit_focused(&mut app);
    // The line `<CR>` would run if the cmdline window took it from the prompt.
    app.ex_history.push("tabnew".into());
    keys(&mut app, "q:");
    assert!(app.is_cmdline_win_focused());

    keys(&mut app, ":bd\n");

    assert!(app.cmdline_win.is_none());
    assert_eq!(app.tabs.len(), 1);
    assert_eq!(app.slots.len(), 1);
    assert_eq!(text(&app, 0), "+a");
}

#[test]
fn bdelete_in_the_quickfix_dock_closes_it_and_keeps_the_buffer() {
    let (mut app, _dir) = app_on_a();
    open_quickfix(&mut app);
    edit_slot(&mut app, 0);

    keys(&mut app, ":bd\n");

    assert!(app.tabs[app.active_tab].bottom_dock.is_none());
    assert_eq!(app.slots.len(), 1);
    assert_eq!(text(&app, 0), "+a");
}

#[test]
fn ctrl_w_q_in_a_focused_dock_closes_only_the_dock() {
    let (mut app, _dir) = app_on_a();
    open_quickfix(&mut app);
    edit_slot(&mut app, 0);

    ctrl_w_q(&mut app);

    assert!(!app.exit_requested);
    assert!(app.tabs[app.active_tab].bottom_dock.is_none());
    assert_eq!(text(&app, 0), "+a");
}

#[test]
fn ctrl_w_q_with_several_tabs_never_drops_unsaved_changes() {
    let (mut app, dir) = app_on_a();
    edit_focused(&mut app);
    let b = dir.path().join("b.txt");
    std::fs::write(&b, "b\n").unwrap();
    keys(&mut app, &format!(":tabnew {}\n", b.display()));

    ctrl_w_q(&mut app);
    ctrl_w_q(&mut app);

    assert!(!app.exit_requested);
    assert_eq!(app.tabs.len(), 2);
    assert_eq!(text(&app, 0), "+a");
}

#[test]
fn a_dock_window_is_never_given_a_users_buffer() {
    let (mut app, _dir) = app_on_a();
    open_quickfix(&mut app);
    let dock = app.focused_window() as u64;
    let user = app.slots[0].buffer_id;

    assert!(!app.nvim_set_window_buffer(dock, user));
}

#[test]
fn a_recovery_answered_after_a_close_still_fills_its_own_buffer() {
    let (mut app, dir) = app_on_a_and_b();
    plant_swap(&mut app, &dir, 1, "swapped");
    open_extra(&mut app, &dir, "c.txt");
    app.close_buffer_slot(0);

    keys(&mut app, "y");

    assert_eq!(text(&app, 0), "swapped");
    assert_eq!(text(&app, 1), "c");
}

#[test]
fn aborting_a_recovery_after_a_close_closes_its_own_buffer() {
    let (mut app, dir) = app_on_a_and_b();
    plant_swap(&mut app, &dir, 1, "swapped");
    app.close_buffer_slot(0);

    keys(&mut app, "q");

    assert_eq!(app.slots.len(), 1);
    assert!(app.slots[0].filename.is_none());
}

#[test]
fn a_recovery_for_a_closed_buffer_is_dropped_quietly() {
    let (mut app, dir) = app_on_a_and_b();
    let swap = plant_swap(&mut app, &dir, 1, "swapped");
    app.close_buffer_slot(1);

    keys(&mut app, "y");

    assert!(app.pending_recovery.is_none());
    assert_eq!(text(&app, 0), "a");
    assert_eq!(swap_body(&swap), "swapped", "nobody answered for it");
}

#[test]
fn aborting_recovery_never_drops_a_modified_buffer() {
    let (mut app, dir) = app_on_a();
    plant_swap(&mut app, &dir, 0, "swapped");
    edit_focused(&mut app);

    keys(&mut app, "q");

    assert_eq!(text(&app, 0), "+a");
    assert!(last_message(&app).contains("E37"), "{}", last_message(&app));
}

#[test]
fn ctrl_c_at_the_recovery_prompt_keeps_the_swap() {
    let (mut app, dir) = app_on_a();
    let swap = plant_swap(&mut app, &dir, 0, "swapped");

    press(&mut app, ctrl_key('c'));
    assert!(app.exit_requested);
    app.cleanup_swaps_on_exit();

    assert_eq!(swap_body(&swap), "swapped");
}

#[test]
fn an_aborted_recovery_keeps_its_swap_through_later_edits_and_quit() {
    let (mut app, dir) = app_on_a();
    let swap = plant_swap(&mut app, &dir, 0, "swapped");
    keys(&mut app, "qinew");
    esc(&mut app);
    app.write_swap_for_slot(0);
    keys(&mut app, "u:q\n");
    assert!(app.exit_requested, "{}", last_message(&app));

    app.cleanup_swaps_on_exit();

    assert_eq!(swap_body(&swap), "swapped");
}

#[test]
fn each_file_with_a_newer_swap_is_offered_in_turn() {
    let (mut app, dir) = app_on_a();
    open_extra(&mut app, &dir, "b.txt");
    plant_swap(&mut app, &dir, 0, "first");
    plant_swap(&mut app, &dir, 1, "second");

    keys(&mut app, "y");
    assert_eq!(app.focused_slot_idx(), 1, "the next one is shown");
    keys(&mut app, "y");

    assert_eq!(text(&app, 0), "first");
    assert_eq!(text(&app, 1), "second");
    assert!(app.pending_recovery.is_none());
}

#[test]
fn a_forced_quit_gives_up_the_swap_and_any_other_exit_keeps_it() {
    for (command, kept) in [("", true), (":q!\n", false), (":qa!\n", false)] {
        let (mut app, dir) = app_on_a();
        edit_focused(&mut app);
        let swap = dir.path().join("a.swp");
        let header = hjkl_app::swap::SwapHeader {
            magic: hjkl_app::swap::SwapHeader::MAGIC,
            version: hjkl_app::swap::SwapHeader::VERSION,
            canonical_path: String::new(),
            file_mtime_unix_ms: 0,
            write_time_unix_ms: hjkl_app::swap::now_unix_ms(),
            cursor: (0, 0),
            writer_pid: std::process::id(),
        };
        hjkl_app::swap::write_swap(&swap, &header, &ropey::Rope::from_str("swap")).unwrap();
        app.slots[0].set_test_swap_path(Some(swap.clone()));

        keys(&mut app, command);
        app.cleanup_swaps_on_exit();

        assert_eq!(swap.exists(), kept, "{command:?}");
    }
}

#[test]
fn a_confirmed_substitute_changes_the_buffer_it_searched() {
    let (mut app, _dir) = app_on_a_and_b();
    keys(&mut app, ":s/b/z/c\n");
    assert!(app.confirming_substitute.is_some());
    // As a click on the buffer line does.
    app.switch_to(0);

    keys(&mut app, "y");

    assert_eq!(text(&app, 0), "a");
    assert_eq!(text(&app, 1), "z");
}

#[test]
fn the_disk_change_prompt_never_reloads_another_buffer() {
    let (mut app, _dir) = app_on_a_and_b();
    edit_focused(&mut app);
    // Raised for `a.txt`, while `b.txt` has the focus.
    app.pending_disk_change = Some(crate::app::PendingDiskChange {
        buffer_id: app.slots[0].buffer_id,
        path: app.slots[0].filename.clone().unwrap(),
    });

    keys(&mut app, "r");

    assert_eq!(text(&app, 1), "+b");
}

/// [`app_on_a`] with unsaved text and the command-line window open.
fn app_on_a_with_cmdline_window() -> (App, TempDir) {
    let (mut app, dir) = app_on_a();
    edit_focused(&mut app);
    keys(&mut app, "q:");
    assert!(app.is_cmdline_win_focused());
    (app, dir)
}

fn ctrl_w(app: &mut App, c: char) {
    press(app, ctrl_key('w'));
    press(app, key(KeyCode::Char(c)));
}

/// How many slots hold a command-line window's history.
fn cmdline_slots(app: &App) -> usize {
    app.slots
        .iter()
        .filter(|s| s.kind == crate::app::BufKind::CmdLine)
        .count()
}

#[test]
fn the_cmdline_window_is_never_counted_as_the_last_editor_window() {
    let (mut app, _dir) = app_on_a_with_cmdline_window();

    ctrl_w(&mut app, 'k');
    keys(&mut app, ":q\n:q\n");

    assert!(!app.exit_requested);
    assert!(app.cmdline_win.is_some());
    assert_eq!(app.layout().leaves().len(), 2);
    assert_eq!(text(&app, 0), "+a");
}

#[test]
fn only_is_refused_in_the_cmdline_window() {
    let (mut app, _dir) = app_on_a_with_cmdline_window();

    ctrl_w(&mut app, 'o');
    assert!(last_message(&app).contains("E11"), "{}", last_message(&app));
    press(&mut app, key(KeyCode::Enter));

    assert!(app.cmdline_win.is_none());
    assert_eq!(text(&app, 0), "+a");
}

#[test]
fn the_cmdline_window_cannot_move_to_a_tab() {
    let (mut app, _dir) = app_on_a_with_cmdline_window();

    ctrl_w(&mut app, 'T');
    assert!(last_message(&app).contains("E11"), "{}", last_message(&app));
    keys(&mut app, ":bd\n");

    assert_eq!(app.tabs.len(), 1);
    assert!(app.cmdline_win.is_none());
    assert_eq!(text(&app, 0), "+a");
}

#[test]
fn the_cmdline_window_cannot_swap_with_a_sibling() {
    let (mut app, _dir) = app_on_a_with_cmdline_window();

    ctrl_w(&mut app, 'x');
    assert!(last_message(&app).contains("E11"), "{}", last_message(&app));
    assert!(
        app.is_cmdline_win_focused(),
        "a refused <C-w>x must leave the command-line window focused"
    );
    assert_eq!(app.layout().leaves().len(), 2);
    keys(&mut app, ":bd\n");

    assert!(app.cmdline_win.is_none());
    assert_eq!(text(&app, 0), "+a");
}

#[test]
fn a_file_opened_after_only_in_the_cmdline_window_goes_to_the_editor() {
    let (mut app, dir) = app_on_a_with_cmdline_window();
    let b = dir.path().join("b.txt");
    std::fs::write(&b, "b\n").unwrap();

    ctrl_w(&mut app, 'o');
    keys(&mut app, &format!(":e {}\n", b.display()));

    assert!(app.cmdline_win.is_some());
    assert_eq!(text(&app, 0), "+a");
    assert_eq!(app.active().filename.as_deref(), Some(b.as_path()));
}

#[test]
fn only_from_the_editor_closes_the_cmdline_window_too() {
    let (mut app, _dir) = app_on_a_with_cmdline_window();

    ctrl_w(&mut app, 'k');
    keys(&mut app, ":only\n");

    assert!(app.cmdline_win.is_none());
    assert_eq!(cmdline_slots(&app), 0);
    assert_eq!(app.layout().leaves().len(), 1);
}

#[test]
fn closing_a_tab_with_the_cmdline_window_leaves_it_usable() {
    for close in [":tabclose\n", ":tabonly\n"] {
        let (mut app, _dir) = app_on_a();
        keys(&mut app, ":tabnew\n");
        keys(&mut app, "q:");
        if close == ":tabonly\n" {
            keys(&mut app, ":tabprevious\n");
        }

        keys(&mut app, close);

        assert!(app.cmdline_win.is_none(), "{close:?}");
        assert_eq!(cmdline_slots(&app), 0, "{close:?}");
        keys(&mut app, "q:");
        assert!(app.is_cmdline_win_focused(), "{close:?}");
    }
}

#[test]
fn enter_picks_from_a_picker_opened_over_a_list_dock() {
    let (mut app, _dir) = app_on_a_and_b();
    open_quickfix(&mut app);
    app.open_buffer_picker();
    app.picker.as_mut().unwrap().refresh();

    press(&mut app, key(KeyCode::Enter));

    assert!(app.picker.is_none());
}

#[test]
fn one_buffer_is_offered_for_recovery_once() {
    let (mut app, dir) = app_on_a();
    plant_swap(&mut app, &dir, 0, "swapped");
    assert!(app.check_recovery_on_open(0));

    keys(&mut app, "n");

    assert!(app.pending_recovery.is_none());
}

#[test]
fn a_buffer_kept_at_the_recovery_prompt_leaves_the_swap_alone_and_keeps_its_own() {
    let (mut app, dir) = app_on_a();
    app.swap_root = hjkl_app::swap::SwapRoot::At(dir.path().join("swap"));
    let declined = plant_swap(&mut app, &dir, 0, "swapped");
    edit_focused(&mut app);

    keys(&mut app, "q");
    edit_slot(&mut app, 0);
    app.write_swap_for_slot(0);

    assert_eq!(swap_body(&declined), "swapped");
    let own = app.slots[0].swap_path().cloned().unwrap();
    assert_ne!(own, declined);
    assert_eq!(swap_body(&own), "+a");
    // The next start finds it among the unnamed buffers to recover.
    let header = hjkl_app::swap::read_swap(&own).unwrap().0;
    assert_eq!(header.canonical_path, "");
}
