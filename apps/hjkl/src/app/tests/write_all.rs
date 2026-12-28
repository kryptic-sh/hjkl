//! The commands that write a buffer before going on: `:wa`, `:wqa`, `:xa`,
//! `:wq` and `:x`, and the guards on writing a buffer's own file.

use super::*;
use hjkl_ex::QfCommand;
use std::path::{
    Path,
    PathBuf,
};
use tempfile::TempDir;

/// Change the focused buffer's text to `text`, unsaved.
fn change(app: &mut App, text: &str) {
    seed_buffer(app, text);
}

/// An app with `a` and `b` open and both changed, `b` focused.
fn two_changed() -> (App, TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.txt");
    let b = dir.path().join("b.txt");
    std::fs::write(&a, "a\n").unwrap();
    std::fs::write(&b, "b\n").unwrap();
    let mut app = App::new(Some(a.clone()), false, None, None).unwrap();
    change(&mut app, "new a");
    app.dispatch_ex(&format!("e {}", b.display()));
    change(&mut app, "new b");
    (app, dir, a, b)
}

/// Put a directory where `path` was, so that writing it fails.
fn block_writes(path: &Path) {
    std::fs::remove_file(path).unwrap();
    std::fs::create_dir(path).unwrap();
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

/// Every message the bus has shown, one per line.
fn messages(app: &App) -> String {
    let bodies: Vec<&str> = app.bus.history().map(|h| h.body.as_str()).collect();
    bodies.join("\n")
}

fn window_count(app: &App) -> usize {
    app.windows.iter().flatten().count()
}

#[test]
fn a_failed_write_stops_wqall_bang_from_quitting_and_keeps_the_swap() {
    let (mut app, dir, a, b) = two_changed();
    let swap = dir.path().join("a.swp");
    let header = hjkl_app::swap::SwapHeader {
        magic: hjkl_app::swap::SwapHeader::MAGIC,
        version: hjkl_app::swap::SwapHeader::VERSION,
        canonical_path: a.display().to_string(),
        file_mtime_unix_ms: 0,
        write_time_unix_ms: hjkl_app::swap::now_unix_ms(),
        cursor: (0, 0),
        writer_pid: std::process::id(),
    };
    hjkl_app::swap::write_swap(&swap, &header, &ropey::Rope::from_str("swap")).unwrap();
    app.slots[0].set_test_swap_path(Some(swap.clone()));
    block_writes(&a);

    app.dispatch_ex("wqa!");

    assert!(!app.exit_requested, "{}", messages(&app));
    assert!(swap.exists());
    assert!(app.is_dirty(0));
    assert_eq!(read(&b), "new b\n", "the others are still written");
    assert!(
        messages(&app).contains(&a.display().to_string()),
        "{}",
        messages(&app)
    );
}

#[test]
fn an_unnamed_changed_buffer_stops_wqall_bang_from_quitting() {
    let (mut app, _dir, a, _b) = two_changed();
    app.dispatch_ex("new");
    change(&mut app, "scratch");

    app.dispatch_ex("wqa!");

    assert!(!app.exit_requested, "{}", messages(&app));
    assert_eq!(read(&a), "new a\n");
    assert!(
        messages(&app).contains("E141: No file name for buffer 3"),
        "{}",
        messages(&app)
    );
}

#[test]
fn wqall_bang_writes_a_readonly_buffer_and_quits() {
    for cmd in ["wqa!", "wqall!", "xa!", "xall!"] {
        let (mut app, _dir, a, b) = two_changed();
        app.slots[0].settings_mut().readonly = true;

        app.dispatch_ex(cmd);

        assert!(app.exit_requested, ":{cmd}: {}", messages(&app));
        assert_eq!(read(&a), "new a\n", ":{cmd}");
        assert_eq!(read(&b), "new b\n", ":{cmd}");
    }
}

#[test]
fn every_write_quit_all_spelling_writes_every_changed_buffer() {
    for cmd in ["wqa", "wqal", "wqall", "xa", "xal", "xall"] {
        let (mut app, _dir, a, b) = two_changed();

        app.dispatch_ex(cmd);

        assert!(app.exit_requested, ":{cmd}: {}", messages(&app));
        assert_eq!(read(&a), "new a\n", ":{cmd}");
        assert_eq!(read(&b), "new b\n", ":{cmd}");
    }
}

#[test]
fn a_readonly_buffer_is_written_by_wall_only_with_a_bang() {
    for (cmd, bang) in [("wa", "wa!"), ("wal", "wall!"), ("wall", "wall!")] {
        let (mut app, _dir, a, b) = two_changed();
        app.slots[0].settings_mut().readonly = true;

        app.dispatch_ex(cmd);
        assert_eq!(read(&a), "a\n", ":{cmd}");
        assert_eq!(read(&b), "new b\n", ":{cmd}");
        let shown = messages(&app);
        assert!(
            shown.contains(&format!("E45: \"{}\"", a.display())),
            "{shown}"
        );

        app.dispatch_ex(bang);
        assert_eq!(read(&a), "new a\n", ":{bang}: {}", messages(&app));
    }
}

#[test]
fn wall_counts_the_changed_buffers_it_did_not_write() {
    let (mut app, _dir, a, _b) = two_changed();
    app.dispatch_ex("new");
    change(&mut app, "scratch");
    app.dispatch_ex("new");
    block_writes(&a);

    app.dispatch_ex("wa");

    assert_eq!(
        app.bus.last_body_or_empty(),
        "1 buffer(s) written, 2 failed"
    );
}

#[test]
fn a_changed_special_buffer_neither_blocks_wqall_nor_is_written() {
    let (mut app, _dir, a, _b) = two_changed();
    app.quickfix.set(vec![hjkl_quickfix::QfEntry {
        path: a,
        row: 0,
        col: 0,
        kind: hjkl_quickfix::QfKind::Grep,
        message: "hit".into(),
    }]);
    app.handle_quickfix_command(QfCommand::Open);
    let special = app.slots.iter().position(|s| s.is_special()).unwrap();
    edit_slot(&mut app, special);

    app.dispatch_ex("wqa");

    assert!(app.exit_requested, "{}", messages(&app));
    assert!(app.is_dirty(special));
}

#[test]
fn a_write_of_a_file_changed_on_disk_is_refused_without_a_bang() {
    for cmd in ["w", "wa", "wq", "x", "wqa", "xa"] {
        let (mut app, _dir, _a, b) = two_changed();
        app.slots[0].snapshot_saved();
        write_and_wait(&b, "theirs\n");
        app.checktime_all();
        app.dispatch_ex("sp");

        app.dispatch_ex(cmd);

        assert_eq!(read(&b), "theirs\n", ":{cmd}");
        assert!(!app.exit_requested, ":{cmd}");
        assert_eq!(window_count(&app), 2, ":{cmd}");
        assert_eq!(app.slots.len(), 2, ":{cmd}");
        assert!(app.active_is_dirty(), ":{cmd}");
        let shown = messages(&app);
        assert!(
            shown.contains(&format!("E13: \"{}\"", b.display())),
            ":{cmd}: {shown}"
        );
    }
}

#[test]
fn a_bang_writes_over_a_file_changed_on_disk() {
    for cmd in ["w!", "write!", "wa!", "wq!", "x!", "wqa!", "xa!"] {
        let (mut app, _dir, _a, b) = two_changed();
        write_and_wait(&b, "theirs\n");
        app.checktime_all();

        app.dispatch_ex(cmd);

        assert_eq!(read(&b), "new b\n", ":{cmd}: {}", messages(&app));
    }
}

#[test]
fn a_write_to_another_path_ignores_a_change_to_the_buffers_file() {
    let (mut app, dir, _a, b) = two_changed();
    write_and_wait(&b, "theirs\n");
    app.checktime_all();
    let other = dir.path().join("other.txt");

    app.dispatch_ex(&format!("w {}", other.display()));

    assert_eq!(read(&other), "new b\n", "{}", messages(&app));
    assert_eq!(read(&b), "theirs\n");
}

#[test]
fn another_spelling_of_the_buffers_file_is_still_its_own_file() {
    let (mut app, dir, _a, b) = two_changed();
    write_and_wait(&b, "theirs\n");
    std::fs::create_dir(dir.path().join("sub")).unwrap();
    let spelled = dir.path().join("sub").join("..").join("b.txt");

    app.dispatch_ex(&format!("w {}", spelled.display()));

    assert_eq!(read(&b), "theirs\n");
    assert!(messages(&app).contains("E13"), "{}", messages(&app));
}

#[test]
fn a_failed_write_keeps_the_window_the_buffer_and_the_editor() {
    for cmd in ["wq", "x", "wq!", "x!"] {
        // With a second window, a second buffer, and neither.
        for split in [true, false] {
            let (mut app, _dir, _a, b) = two_changed();
            if split {
                app.dispatch_ex("sp");
            }
            block_writes(&b);
            app.dispatch_ex(cmd);
            assert!(!app.exit_requested, ":{cmd}");
            assert_eq!(window_count(&app), 1 + usize::from(split), ":{cmd}");
            assert_eq!(app.slots.len(), 2, ":{cmd}");
        }
        let dir = tempfile::tempdir().unwrap();
        let only = dir.path().join("only.txt");
        std::fs::write(&only, "x\n").unwrap();
        let mut app = App::new(Some(only.clone()), false, None, None).unwrap();
        change(&mut app, "new");
        block_writes(&only);
        app.dispatch_ex(cmd);
        assert!(!app.exit_requested, ":{cmd}");
    }
}

/// An app on a file holding `old`, and the file.
fn one_file() -> (App, TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("one.txt");
    std::fs::write(&path, "old\n").unwrap();
    let app = App::new(Some(path.clone()), false, None, None).unwrap();
    (app, dir, path)
}

#[test]
fn x_writes_only_a_modified_buffer() {
    for cmd in ["x", "x!", "xi", "xit", "xit!"] {
        let (mut app, _dir, path) = one_file();
        write_and_wait(&path, "theirs\n");

        app.dispatch_ex(cmd);

        assert!(app.exit_requested, ":{cmd}: {}", messages(&app));
        assert_eq!(read(&path), "theirs\n", ":{cmd}");

        let (mut app, _dir, path) = one_file();
        change(&mut app, "mine");
        app.dispatch_ex(cmd);
        assert!(app.exit_requested, ":{cmd}: {}", messages(&app));
        assert_eq!(read(&path), "mine\n", ":{cmd}");
    }
}

#[test]
fn a_change_on_disk_nobody_noticed_yet_is_not_written_over() {
    let (mut app, _dir, path) = one_file();
    change(&mut app, "mine");
    write_and_wait(&path, "theirs\n");

    app.dispatch_ex("w");

    assert_eq!(read(&path), "theirs\n");
    assert!(messages(&app).contains("E13"), "{}", messages(&app));
    app.dispatch_ex("w!");
    assert_eq!(read(&path), "mine\n");
}

#[test]
fn a_file_that_appeared_under_a_new_buffer_is_not_written_over() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("new.txt");
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();
    change(&mut app, "mine");
    std::fs::write(&path, "theirs\n").unwrap();

    app.dispatch_ex("w");

    assert_eq!(read(&path), "theirs\n");
    let shown = messages(&app);
    assert!(shown.contains("file exists"), "{shown}");
}

#[test]
fn a_new_or_deleted_file_is_written_without_a_bang() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("new.txt");
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();
    change(&mut app, "first");
    app.dispatch_ex("w");
    assert_eq!(read(&path), "first\n", "{}", messages(&app));

    std::fs::remove_file(&path).unwrap();
    change(&mut app, "second");
    app.dispatch_ex("w");
    assert_eq!(read(&path), "second\n", "{}", messages(&app));
}

#[test]
fn hjkls_own_reads_and_writes_do_not_count_as_a_change_on_disk() {
    let (mut app, dir, path) = one_file();
    let undodir = dir.path().join("undo");
    app.config.editor.undofile = true;
    app.config.editor.undodir = Some(undodir.to_str().unwrap().to_owned());
    app.dispatch_ex("set tts");
    let save = |app: &mut App, text: &str| {
        change(app, text);
        app.dispatch_ex("w");
        assert_eq!(
            read(&path),
            format!("{}\n", text.trim_end()),
            "{}",
            messages(app)
        );
    };
    // Our own write, after a pre-save hook rewrote the buffer.
    save(&mut app, "one   ");
    save(&mut app, "two, longer");
    assert!(undodir.exists(), "an undo file was written");
    // An autoreload.
    write_and_wait(&path, "reloaded\n");
    app.checktime_all();
    save(&mut app, "three");
    // `:e!`
    write_and_wait(&path, "read again, longer\n");
    app.dispatch_ex("e!");
    save(&mut app, "four");
}

/// Ex commands that edit and answer nothing, with what `three\n` then holds.
fn ex_edits(dir: &Path) -> [(String, &'static str); 3] {
    let read_from = dir.join("read.txt");
    std::fs::write(&read_from, "read\n").unwrap();
    [
        ("2d".into(), "one\nthree\n"),
        ("normal dd".into(), "two\nthree\n"),
        (
            format!("r {}", read_from.display()),
            "one\nread\ntwo\nthree\n",
        ),
    ]
}

/// An app on a file of three lines.
fn three_lines() -> (App, TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("three.txt");
    std::fs::write(&path, "one\ntwo\nthree\n").unwrap();
    let app = App::new(Some(path.clone()), false, None, None).unwrap();
    (app, dir, path)
}

#[test]
fn an_edit_made_by_an_ex_command_is_written_by_x_and_wqa() {
    for save in ["x", "wqa"] {
        for i in 0..3 {
            let (mut app, dir, path) = three_lines();
            let (edit, want) = ex_edits(dir.path())[i].clone();

            app.dispatch_ex(&edit);
            app.dispatch_ex(save);

            assert!(app.exit_requested, ":{edit} :{save}");
            assert_eq!(read(&path), want, ":{edit} :{save}: {}", messages(&app));
        }
    }
}

#[test]
fn an_edit_made_by_an_ex_command_stops_a_quit() {
    for quit in ["q", "qa"] {
        for i in 0..3 {
            let (mut app, dir, _path) = three_lines();
            let (edit, _) = ex_edits(dir.path())[i].clone();

            app.dispatch_ex(&edit);
            app.dispatch_ex(quit);

            assert!(!app.exit_requested, ":{edit} :{quit}");
            assert!(messages(&app).contains("E37"), ":{edit} :{quit}");
        }
    }
}

#[test]
fn an_edit_made_by_an_ex_command_is_written_from_the_background() {
    for i in 0..3 {
        let (mut app, dir, path) = three_lines();
        let (edit, want) = ex_edits(dir.path())[i].clone();
        let other = dir.path().join("other.txt");

        app.dispatch_ex(&edit);
        app.dispatch_ex(&format!("e {}", other.display()));
        app.dispatch_ex("wqa");

        assert!(app.exit_requested, ":{edit}: {}", messages(&app));
        assert_eq!(read(&path), want, ":{edit}");
    }
}

#[test]
fn an_edit_in_each_quickfix_file_is_written_by_wqa() {
    let (mut app, _dir, a, b) = two_changed();
    app.dispatch_ex("wa");
    let entries = [&a, &b].map(|path| hjkl_quickfix::QfEntry {
        path: path.clone(),
        row: 0,
        col: 0,
        kind: hjkl_quickfix::QfKind::Grep,
        message: "hit".into(),
    });
    app.quickfix.set(entries.to_vec());

    app.dispatch_ex("cfdo 1d");
    app.dispatch_ex("wqa");

    assert!(app.exit_requested, "{}", messages(&app));
    assert_eq!(read(&a), "\n");
    assert_eq!(read(&b), "\n");
}

#[test]
fn a_recovered_buffer_stays_unsaved_through_an_ex_command() {
    let dir = tempfile::tempdir().unwrap();
    let header = hjkl_app::swap::SwapHeader {
        magic: hjkl_app::swap::SwapHeader::MAGIC,
        version: hjkl_app::swap::SwapHeader::VERSION,
        canonical_path: String::new(),
        file_mtime_unix_ms: 0,
        write_time_unix_ms: 1_700_000_000_000,
        cursor: (0, 0),
        writer_pid: 999_999_999,
    };
    let swap = dir.path().join("scratch_999999999_42.swp");
    let rope = ropey::Rope::from_str("unsaved work\n");
    hjkl_app::swap::write_swap(&swap, &header, &rope).unwrap();
    let mut app = App::new(None, false, None, None).unwrap();
    assert_eq!(app.recover_orphan_scratch_buffers_from(dir.path()), 1);

    app.dispatch_ex("noh");
    app.dispatch_ex("qa");

    assert!(!app.exit_requested);
    assert!(app.is_dirty(1));
}

#[test]
fn a_bang_against_the_path_or_after_a_range_still_forces() {
    for typed in ["w!{}", "%w!", "%w! {}", "write!{}"] {
        let (mut app, _dir, path) = one_file();
        change(&mut app, "mine");
        app.dispatch_ex("set ro");
        let cmd = typed.replace("{}", &path.display().to_string());

        app.dispatch_ex(&cmd);

        assert_eq!(read(&path), "mine\n", ":{cmd}: {}", messages(&app));
    }
}

#[test]
fn a_change_noticed_earlier_does_not_refuse_a_file_that_no_longer_differs() {
    for renamed in [true, false] {
        let (mut app, dir, path) = one_file();
        change(&mut app, "mine");
        write_and_wait(&path, "theirs\n");
        app.checktime_all();
        assert_eq!(app.active().disk_state, DiskState::ChangedOnDisk);
        let target = if renamed {
            let new = dir.path().join("new.txt");
            app.dispatch_ex(&format!("file {}", new.display()));
            new
        } else {
            std::fs::remove_file(&path).unwrap();
            path
        };

        app.dispatch_ex("w");

        assert_eq!(read(&target), "mine\n", "{}", messages(&app));
    }
}

#[test]
fn a_buffer_renamed_onto_another_file_is_told_that_it_exists() {
    for by_api in [false, true] {
        let (mut app, dir, _path) = one_file();
        change(&mut app, "mine");
        let other = dir.path().join("other.txt");
        std::fs::write(&other, "theirs\n").unwrap();
        if by_api {
            let id = app.active().buffer_id;
            app.nvim_set_buffer_name(id, other.to_str().unwrap());
        } else {
            app.dispatch_ex(&format!("file {}", other.display()));
        }

        app.dispatch_ex("w");

        assert_eq!(read(&other), "theirs\n");
        assert!(messages(&app).contains("file exists"), "{}", messages(&app));
    }
}

#[test]
fn a_rename_in_the_explorer_does_not_hide_a_change_on_disk() {
    let tmp = tempfile::tempdir().unwrap();
    let old = tmp.path().join("a.txt");
    std::fs::write(&old, "old\n").unwrap();
    let new = tmp.path().join("b.txt");
    for external in [false, true] {
        std::fs::write(&old, "old\n").unwrap();
        let mut app = App::new(Some(old.clone()), false, None, None).unwrap();
        change(&mut app, "mine");
        if external {
            write_and_wait(&old, "theirs\n");
        }
        std::fs::rename(&old, &new).unwrap();
        app.retarget_slot_file(0, new.clone());

        app.dispatch_ex("w");

        let want = if external { "theirs\n" } else { "mine\n" };
        assert_eq!(read(&new), want, "{}", messages(&app));
    }
}

#[test]
fn a_dropped_endofline_is_a_modification_when_fixendofline_is_off() {
    for cmd in ["x", "wqa"] {
        let (mut app, _dir, path) = one_file();
        app.dispatch_ex("set nofixeol noeol");

        app.dispatch_ex(cmd);

        assert!(app.exit_requested, ":{cmd}: {}", messages(&app));
        assert_eq!(read(&path), "old", ":{cmd}");
    }
    let (mut app, _dir, _path) = one_file();
    app.dispatch_ex("set nofixeol noeol");
    app.dispatch_ex("q");
    assert!(!app.exit_requested);
    assert!(messages(&app).contains("E37"), "{}", messages(&app));
    // Writing it leaves nothing to save.
    app.dispatch_ex("w");
    app.dispatch_ex("q");
    assert!(app.exit_requested, "{}", messages(&app));
}

#[test]
fn a_dropped_endofline_is_no_modification_when_fixendofline_is_on() {
    let (mut app, _dir, path) = one_file();
    app.dispatch_ex("set noeol");

    app.dispatch_ex("q");

    assert!(app.exit_requested, "{}", messages(&app));
    assert_eq!(read(&path), "old\n");
}

#[test]
fn x_closes_a_filled_quickfix_dock() {
    let (mut app, _dir, path) = one_file();
    app.quickfix.set(vec![hjkl_quickfix::QfEntry {
        path,
        row: 0,
        col: 0,
        kind: hjkl_quickfix::QfKind::Grep,
        message: "hit".into(),
    }]);
    app.dispatch_ex("copen");
    assert!(app.active().is_special(), "the dock has the focus");
    assert!(!app.active_is_dirty());

    app.dispatch_ex("x");

    assert_eq!(window_count(&app), 1, "{}", messages(&app));
    assert!(!messages(&app).contains("E32"), "{}", messages(&app));
}

#[test]
fn a_rebuilt_explorer_listing_is_not_a_modification() {
    let (mut app, _dir, _path) = one_file();
    app.dispatch_action(crate::keymap_actions::AppAction::ToggleExplorer, 1);
    assert!(app.active().is_explorer(), "the explorer has the focus");
    // A listing that differs from the one the buffer was made with.
    let other = tempfile::tempdir().unwrap();
    std::fs::write(other.path().join("zz-added"), "").unwrap();
    let root = other.path().to_path_buf();
    app.tabs[app.active_tab].explorer.as_mut().unwrap().tree =
        crate::app::explorer::ExplorerTree::new(root);
    app.explorer_rebuild_buffer();

    assert!(app.active().buffer().as_string().contains("zz-added"));
    assert!(!app.active_is_dirty());
}

#[test]
fn a_file_loaded_without_a_final_newline_is_unmodified() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("noeol.txt");
    std::fs::write(&path, "old").unwrap();
    let mut app = App::new(Some(path), false, None, None).unwrap();
    app.dispatch_ex("set nofixeol");

    app.dispatch_ex("q");

    assert!(app.exit_requested, "{}", messages(&app));
}

#[test]
fn text_edited_back_to_what_was_saved_is_unmodified_however_the_rope_is_split() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.txt");
    std::fs::write(&a, "line of text\n".repeat(2000)).unwrap();
    let mut app = App::new(Some(a), false, None, None).unwrap();
    let saved = app.active_editor().buffer().rope();
    let keys = |app: &mut App, keys: &str| {
        for c in keys.chars() {
            hjkl_vim_tui::handle_key(app.active_editor_mut(), &key(KeyCode::Char(c)));
        }
    };

    // Paste a block into the middle, then delete it by hand: `u` would bring
    // back the saved rope itself.
    keys(&mut app, "1000G500yyp");
    assert!(app.active_is_dirty());
    keys(&mut app, "500dd");

    let edited = app.active_editor().buffer().rope();
    let chunks = |rope: &ropey::Rope| rope.chunks().map(str::len).collect::<Vec<_>>();
    assert_eq!(edited, saved);
    assert_ne!(
        chunks(&edited),
        chunks(&saved),
        "the ropes must be split apart"
    );
    assert!(!app.active_is_dirty());
}

#[test]
fn set_readonly_survives_buffer_switch_and_blocks_wall_without_bang() {
    let (mut app, _dir, a, b) = two_changed();
    // Focus buffer 1 (a.txt), set readonly via :set, then switch to buffer 2.
    app.dispatch_ex("bp");
    assert_eq!(app.focused_slot_idx(), 0);
    app.dispatch_ex("set readonly");
    app.dispatch_ex("bn");
    assert_eq!(app.focused_slot_idx(), 1);

    app.dispatch_ex("wa");
    assert_eq!(read(&a), "a\n", ":wa must refuse readonly buffer 1");
    assert_eq!(read(&b), "new b\n", ":wa must still write buffer 2");
    assert!(
        messages(&app).contains(&format!("E45: \"{}\"", a.display())),
        "{}",
        messages(&app)
    );

    app.dispatch_ex("wa!");
    assert_eq!(read(&a), "new a\n", ":wa! must write readonly buffer 1");

    app.dispatch_ex("bp");
    assert_eq!(app.focused_slot_idx(), 0);
    assert!(
        app.active_editor().is_readonly(),
        "readonly must still be set after :bn -> :bp"
    );
}

#[test]
fn set_nofixeol_noeol_survives_buffer_switch_and_wqall_omits_trailing_newline() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.txt");
    let b = dir.path().join("b.txt");
    std::fs::write(&a, "old\n").unwrap();
    std::fs::write(&b, "b\n").unwrap();
    let mut app = App::new(Some(a.clone()), false, None, None).unwrap();
    app.dispatch_ex("set nofixeol noeol");
    app.dispatch_ex(&format!("e {}", b.display()));
    assert_eq!(app.focused_slot_idx(), 1);

    app.dispatch_ex("wqa");

    assert!(app.exit_requested, "{}", messages(&app));
    assert_eq!(
        read(&a),
        "old",
        ":wqa must write buffer 1 without a trailing newline"
    );
}
