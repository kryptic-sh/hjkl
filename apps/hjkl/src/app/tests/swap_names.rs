//! Which swap file a buffer holds as it is named, saved and left unchanged.

use super::*;
use hjkl_app::swap::{
    self,
    SwapRoot,
};
use std::path::{
    Path,
    PathBuf,
};
use std::time::Instant;
use tempfile::TempDir;

/// Give `app` a swap directory of its own, inside `dir`.
fn own_swap_root(app: &mut App, dir: &TempDir) {
    app.swap_root = SwapRoot::At(dir.path().join("swap"));
}

/// An app on an unnamed buffer.
fn unnamed_app() -> (App, TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let mut app = App::new(None, false, None, None).unwrap();
    own_swap_root(&mut app, &dir);
    (app, dir)
}

/// The names in the swap directory that the next start would recover from.
fn scratch_swaps(app: &App) -> Vec<String> {
    std::fs::read_dir(app.swap_root.dir().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("scratch_") && n.ends_with(".swp"))
        .collect()
}

fn keys(app: &mut App, text: &str) {
    for c in text.chars() {
        let code = match c {
            '\n' => KeyCode::Enter,
            '\x1b' => KeyCode::Esc,
            c => KeyCode::Char(c),
        };
        app.handle_key_event(key(code));
    }
}

/// The idle swap write, long after the last key.
fn idle(app: &mut App) {
    app.tick_idle_swap_write(Instant::now() + Duration::from_secs(3600));
}

#[test]
fn a_buffer_named_by_a_save_leaves_no_scratch_swap() {
    let (mut app, dir) = unnamed_app();
    keys(&mut app, "ihello\x1b");
    idle(&mut app);
    assert_eq!(scratch_swaps(&app).len(), 1);
    let foo = dir.path().join("foo.txt");

    keys(&mut app, &format!(":w {}\n", foo.display()));
    idle(&mut app);

    assert_eq!(scratch_swaps(&app), Vec::<String>::new());
}

#[test]
fn an_unnamed_buffer_undone_to_unchanged_leaves_no_scratch_swap() {
    let (mut app, _dir) = unnamed_app();
    keys(&mut app, "ihello\x1b");
    idle(&mut app);
    assert_eq!(scratch_swaps(&app).len(), 1);

    keys(&mut app, "u");
    idle(&mut app);

    assert_eq!(scratch_swaps(&app), Vec::<String>::new());
    assert!(!app.any_swap_pending());
}

/// The swap a file at `path` takes.
fn file_swap(app: &App, path: &Path) -> PathBuf {
    let canonical = std::fs::canonicalize(path).unwrap();
    swap::swap_path_in(&app.swap_root, &canonical).unwrap()
}

/// An app on `a.txt`, asking whether to recover the text `swapped` from the
/// file's swap, which is returned.
fn app_at_a_recovery_prompt() -> (App, TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.txt");
    std::fs::write(&a, "a\n").unwrap();
    let mut app = App::new(None, false, None, None).unwrap();
    own_swap_root(&mut app, &dir);
    app.dispatch_ex(&format!("e {}", a.display()));
    let declined = file_swap(&app, &a);
    let header = swap::SwapHeader {
        magic: swap::SwapHeader::MAGIC,
        version: swap::SwapHeader::VERSION,
        canonical_path: a.display().to_string(),
        file_mtime_unix_ms: 0,
        write_time_unix_ms: swap::now_unix_ms() + 60_000,
        cursor: (0, 0),
        writer_pid: std::process::id(),
    };
    swap::write_swap(&declined, &header, &ropey::Rope::from_str("swapped")).unwrap();
    let idx = app.focused_slot_idx();
    assert!(app.check_recovery_on_open(idx));
    (app, dir, declined)
}

#[test]
fn a_save_keeps_a_swap_whose_recovery_is_unanswered() {
    let (mut app, _dir, declined) = app_at_a_recovery_prompt();

    // As `-c` and `--nvim-api` do, past the prompt.
    app.dispatch_ex("normal iX");
    app.dispatch_ex("w");
    app.cleanup_swaps_on_exit();

    assert_eq!(swap::read_swap(&declined).unwrap().1, "swapped");
    let idx = app.focused_slot_idx();
    assert_ne!(app.slots[idx].swap_path(), Some(&declined));
}

#[test]
fn a_rename_keeps_a_swap_whose_recovery_is_unanswered() {
    let (mut app, dir, declined) = app_at_a_recovery_prompt();
    let idx = app.focused_slot_idx();

    app.retarget_slot_file(idx, dir.path().join("b.txt"));
    app.cleanup_swaps_on_exit();

    assert_eq!(swap::read_swap(&declined).unwrap().1, "swapped");
    assert_ne!(app.slots[idx].swap_path(), Some(&declined));
}

#[test]
fn no_swap_write_is_pending_at_the_recovery_prompt() {
    let (mut app, _dir, _declined) = app_at_a_recovery_prompt();
    assert!(!app.any_swap_pending());

    app.dispatch_ex("normal iX");

    assert!(!app.any_swap_pending());
}

#[test]
fn no_swap_write_is_pending_for_emptied_unsaved_text() {
    let (mut app, _dir) = unnamed_app();
    keys(&mut app, "ihello\x1b");
    idle(&mut app);
    // As a buffer recovered from a swap is.
    app.slots[0].mark_unsaved();

    keys(&mut app, "dd");
    idle(&mut app);

    assert!(!app.any_swap_pending());
    assert!(scratch_swaps(&app).is_empty());
}

#[test]
fn an_emptied_unnamed_buffer_leaves_no_scratch_swap() {
    let (mut app, _dir) = unnamed_app();
    keys(&mut app, "ihello\x1b");
    idle(&mut app);

    keys(&mut app, "dd");
    idle(&mut app);

    assert_eq!(scratch_swaps(&app), Vec::<String>::new());
    assert!(!app.any_swap_pending());
}

#[test]
fn no_swap_write_is_pending_without_swap_files() {
    let (mut app, _dir) = unnamed_app();
    app.disable_swapfiles();

    keys(&mut app, "ihello\x1b");

    assert!(!app.any_swap_pending());
}

#[test]
fn saving_a_buffer_kept_at_the_recovery_prompt_leaves_the_declined_swap() {
    let (mut app, _dir, declined) = app_at_a_recovery_prompt();

    // Only a modified buffer is kept at the prompt.
    edit_focused(&mut app);
    keys(&mut app, "q");
    idle(&mut app);
    assert_eq!(scratch_swaps(&app).len(), 1);

    keys(&mut app, ":w\n");
    idle(&mut app);
    // Saved, so the next start has nothing of it to recover.
    assert_eq!(scratch_swaps(&app), Vec::<String>::new());
    keys(&mut app, "iy\x1b");
    idle(&mut app);

    assert_eq!(swap::read_swap(&declined).unwrap().1, "swapped");
    assert_eq!(scratch_swaps(&app).len(), 1);
}

#[test]
#[cfg(unix)]
fn saving_keeps_the_named_swap_armed_and_protects_foreign_session_swaps() {
    let (mut app_a, dir) = unnamed_app();
    let a = dir.path().join("first.txt");
    let b = dir.path().join("second.txt");
    std::fs::write(&a, "one\n").unwrap();
    app_a.dispatch_ex(&format!("e {}", a.display()));
    keys(&mut app_a, "iX\x1b");
    app_a.dispatch_ex("w");

    // Immediately after `:w` (without idle), the named swap exists on disk.
    let swap_a = file_swap(&app_a, &a);
    assert!(
        swap_a.exists(),
        "plain :w must keep named swap armed on disk"
    );
    assert_eq!(swap::read_swap(&swap_a).unwrap().1, "Xone");

    // `:w newname` writes the new named swap immediately and drops the old one.
    app_a.dispatch_ex(&format!("w {}", b.display()));
    let swap_b = file_swap(&app_a, &b);
    assert!(
        swap_b.exists(),
        ":w newname must write new named swap immediately"
    );
    assert!(
        !swap_a.exists(),
        "old named swap must be removed after :w newname"
    );

    // Simulate Session B owning `b.txt` (PID 1 = alive foreign process) before A exits.
    let (mut header, body) = swap::read_swap(&swap_b).unwrap();
    header.writer_pid = 1;
    swap::write_swap(&swap_b, &header, &ropey::Rope::from_str(&body)).unwrap();

    // Another session opening `b.txt` sees E325.
    let mut app_b = App::new(None, false, None, None).unwrap();
    own_swap_root(&mut app_b, &dir);
    app_b.dispatch_ex(&format!("e {}", b.display()));
    let msgs: Vec<&str> = app_b.bus.history().map(|h| h.body.as_str()).collect();
    assert!(msgs.iter().any(|m| m.contains("E325")), "got: {msgs:?}");

    // When Session A exits, it must NOT delete Session B's swap file.
    app_a.cleanup_swaps_on_exit();
    assert!(
        swap_b.exists(),
        "A exiting must never delete B's foreign-PID swap"
    );
}

#[test]
fn save_and_saveas_move_off_scratch_and_recover_finds_declined_file_swap() {
    // Part 1: `:saveas` from a dirty unnamed buffer moves from scratch to named swap.
    let (mut app, dir) = unnamed_app();
    keys(&mut app, "ihello\x1b");
    idle(&mut app);
    assert_eq!(scratch_swaps(&app).len(), 1);
    let target = dir.path().join("saved_as.txt");
    app.dispatch_ex(&format!("saveas {}", target.display()));
    assert!(
        scratch_swaps(&app).is_empty(),
        ":saveas must remove old scratch swap"
    );
    let named = file_swap(&app, &target);
    assert!(named.exists(), ":saveas must write named swap immediately");

    // Part 2: after `q` on a modified buffer at recovery prompt, `:recover`
    // offers the declined file swap, NOT the buffer's scratch swap.
    let (mut app2, _dir2, declined) = app_at_a_recovery_prompt();
    edit_focused(&mut app2);
    keys(&mut app2, "q");
    idle(&mut app2);
    assert_eq!(scratch_swaps(&app2).len(), 1);

    app2.dispatch_ex("recover");
    let pr = app2
        .pending_recovery
        .as_ref()
        .expect(":recover must prompt");
    assert_eq!(pr.swap_path, declined);
    assert_eq!(pr.body, "swapped");
}

#[test]
fn two_buffers_saved_under_same_name_do_not_both_claim_named_swap() {
    let (mut app, dir) = unnamed_app();
    let shared = dir.path().join("shared.txt");
    std::fs::write(&shared, "disk\n").unwrap();
    app.dispatch_ex(&format!("e {}", shared.display()));
    let slot0_swap = app.slots[0].swap_path().cloned().unwrap();

    // Create a second buffer and rename it to the same file.
    app.dispatch_ex("new");
    keys(&mut app, "iedit\x1b");
    app.dispatch_ex(&format!("file {}", shared.display()));

    assert_eq!(app.slots[0].swap_path(), Some(&slot0_swap));
    assert_ne!(app.slots[1].swap_path(), Some(&slot0_swap));
    assert!(app.slots[1].swap.ownership.is_scratch());
}

#[test]
fn colon_file_on_empty_unnamed_buffer_claims_named_swap_immediately() {
    let (mut app, dir) = unnamed_app();
    let new_file = dir.path().join("brand_new.txt");

    app.dispatch_ex(&format!("file {}", new_file.display()));

    let expected = swap::swap_path_in(
        &app.swap_root,
        &crate::app::swap_owner::canonical_swap_target(&new_file),
    )
    .unwrap();
    assert_eq!(app.active().swap_path(), Some(&expected));
    assert!(
        expected.exists(),
        ":file must write the named swap immediately"
    );
}

#[test]
fn dead_pid_swap_with_same_text_as_disk_is_deleted_silently() {
    let (mut app, dir) = unnamed_app();
    let f = dir.path().join("same.txt");
    std::fs::write(&f, "same text\n").unwrap();
    let swap_p = file_swap(&app, &f);
    let header = swap::SwapHeader {
        magic: swap::SwapHeader::MAGIC,
        version: swap::SwapHeader::VERSION,
        canonical_path: f.display().to_string(),
        file_mtime_unix_ms: 0,
        write_time_unix_ms: swap::now_unix_ms() + 60_000,
        cursor: (0, 0),
        writer_pid: 999_999_999,
    };
    swap::write_swap(&swap_p, &header, &ropey::Rope::from_str("same text")).unwrap();

    app.dispatch_ex(&format!("e {}", f.display()));

    assert!(
        app.pending_recovery.is_none(),
        "matching swap must not prompt"
    );
    let (_, body) = swap::read_swap(&swap_p).unwrap();
    assert_eq!(body, "same text");
    // The dead-PID swap was replaced by our PID's lock swap.
    assert_eq!(
        swap::read_swap(&swap_p).unwrap().0.writer_pid,
        std::process::id()
    );
}

#[test]
fn older_swap_with_different_text_left_by_save_is_still_offered() {
    let (mut app, dir) = unnamed_app();
    let f = dir.path().join("older.txt");
    std::fs::write(&f, "saved later\n").unwrap();
    let file_mtime_ms = std::fs::metadata(&f)
        .unwrap()
        .modified()
        .unwrap()
        .duration_since(std::time::SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let swap_p = file_swap(&app, &f);
    let header = swap::SwapHeader {
        magic: swap::SwapHeader::MAGIC,
        version: swap::SwapHeader::VERSION,
        canonical_path: f.display().to_string(),
        file_mtime_unix_ms: 0,
        // Strictly older than the on-disk file's mtime.
        write_time_unix_ms: file_mtime_ms.saturating_sub(60_000),
        cursor: (0, 0),
        writer_pid: 999_999_999,
    };
    swap::write_swap(&swap_p, &header, &ropey::Rope::from_str("older unsaved")).unwrap();

    app.dispatch_ex(&format!("e {}", f.display()));

    assert!(
        app.pending_recovery.is_some(),
        "older swap with differing text must still be offered for recovery"
    );
    assert!(swap_p.exists(), "swap must not be deleted as stale");
}

#[test]
fn failing_swap_write_clears_pending_state_without_spinning() {
    let dir = tempfile::tempdir().unwrap();
    // Point swap_root at a regular file so directory creation fails on every OS.
    let blocker = dir.path().join("not_a_dir");
    std::fs::write(&blocker, "x").unwrap();

    let mut app = App::new(None, false, None, None).unwrap();
    app.swap_root = SwapRoot::At(blocker);
    keys(&mut app, "ihello\x1b");
    assert!(app.any_swap_pending());

    idle(&mut app);

    assert!(
        !app.any_swap_pending(),
        "failed swap write must mark dirty_gen flushed so the event loop does not spin"
    );
}

#[test]
fn orphan_recovery_writes_new_scratch_swap_before_removing_old() {
    let dir = tempfile::tempdir().unwrap();
    let orphan_path = dir.path().join("scratch_999999999_7.swp");
    let header = swap::SwapHeader {
        magic: swap::SwapHeader::MAGIC,
        version: swap::SwapHeader::VERSION,
        canonical_path: String::new(),
        file_mtime_unix_ms: 0,
        write_time_unix_ms: swap::now_unix_ms(),
        cursor: (0, 0),
        writer_pid: 999_999_999,
    };
    swap::write_swap(&orphan_path, &header, &ropey::Rope::from_str("orphan text")).unwrap();

    let mut app = App::new(None, false, None, None).unwrap();
    app.swap_root = SwapRoot::At(dir.path().to_path_buf());
    let n = app.recover_orphan_scratch_buffers_from(dir.path());
    assert_eq!(n, 1);
    assert!(!orphan_path.exists(), "old orphan swap must be deleted");

    // Immediately after recovery (no idle tick), our process's own scratch swap is on disk.
    let swaps = scratch_swaps(&app);
    assert_eq!(swaps.len(), 1);
    let new_swap = dir.path().join(&swaps[0]);
    let (new_hdr, new_body) = swap::read_swap(&new_swap).unwrap();
    assert_eq!(new_hdr.writer_pid, std::process::id());
    assert_eq!(new_body, "orphan text");
}

#[test]
fn recovery_prompt_includes_the_file_name() {
    let (app, _dir, _declined) = app_at_a_recovery_prompt();
    let prompt = crate::render::status_line_text(&app, 120);
    assert!(
        prompt.contains("a.txt"),
        "recovery prompt must include file name; got: {prompt:?}"
    );
    assert!(
        prompt.contains("Recover? [y/N/q]"),
        "recovery prompt must keep action choices; got: {prompt:?}"
    );
}

#[test]
#[cfg(unix)]
fn split_vsplit_and_tabnew_check_recovery_and_live_lock() {
    for cmd in ["sp", "vsp", "tabnew"] {
        // 1. Dead-PID crash swap must trigger the recovery prompt.
        let (mut app, dir) = unnamed_app();
        let f = dir.path().join(format!("{cmd}_crash.txt"));
        std::fs::write(&f, "disk\n").unwrap();
        let swap_p = file_swap(&app, &f);
        let header = swap::SwapHeader {
            magic: swap::SwapHeader::MAGIC,
            version: swap::SwapHeader::VERSION,
            canonical_path: f.display().to_string(),
            file_mtime_unix_ms: 0,
            write_time_unix_ms: swap::now_unix_ms() + 10_000,
            cursor: (0, 0),
            writer_pid: 999_999_999,
        };
        swap::write_swap(&swap_p, &header, &ropey::Rope::from_str("crashed")).unwrap();

        app.dispatch_ex(&format!("{cmd} {}", f.display()));
        assert!(
            app.pending_recovery.is_some(),
            ":{cmd} <file> must trigger recovery prompt"
        );

        // 2. Live-PID lock must emit E325, mark readonly, and leave foreign swap untouched.
        let (mut app2, dir2) = unnamed_app();
        let locked = dir2.path().join(format!("{cmd}_locked.txt"));
        std::fs::write(&locked, "locked\n").unwrap();
        let locked_swap = file_swap(&app2, &locked);
        let live_header = swap::SwapHeader {
            writer_pid: 1,
            ..header
        };
        swap::write_swap(&locked_swap, &live_header, &ropey::Rope::from_str("live")).unwrap();

        app2.dispatch_ex(&format!("{cmd} {}", locked.display()));
        assert!(app2.pending_recovery.is_none());
        assert!(app2.active_editor().is_readonly());
        assert!(app2.active().swap_path().is_none());
        let msgs: Vec<&str> = app2.bus.history().map(|h| h.body.as_str()).collect();
        assert!(msgs.iter().any(|m| m.contains("E325")), ":{cmd}: {msgs:?}");
        assert_eq!(swap::read_swap(&locked_swap).unwrap().1, "live");
    }
}

#[test]
fn accepting_recovery_after_decline_and_edit_removes_scratch_swap() {
    let (mut app, _dir, declined) = app_at_a_recovery_prompt();

    // Decline with 'n', edit the buffer, and flush idle so a Scratch swap exists.
    keys(&mut app, "n");
    assert!(app.pending_recovery.is_none());
    keys(&mut app, "iedited \x1b");
    idle(&mut app);
    assert_eq!(scratch_swaps(&app).len(), 1);

    // Explicitly recover and accept with 'y': scratch swap must be cleaned up
    // and the slot must own the file's named swap.
    app.dispatch_ex("recover");
    assert!(app.pending_recovery.is_some());
    keys(&mut app, "y");

    assert!(app.pending_recovery.is_none());
    assert!(
        scratch_swaps(&app).is_empty(),
        "scratch swap must be removed once named recovery is accepted"
    );
    let idx = app.focused_slot_idx();
    assert_eq!(app.slots[idx].swap_path(), Some(&declined));
    assert_eq!(app.slots[idx].swap.declined_file_swap, None);
    assert_eq!(*app.active_editor().buffer().content_joined(), "swapped");
}
