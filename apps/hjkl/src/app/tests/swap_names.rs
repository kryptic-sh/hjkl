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
    assert_ne!(app.slots[idx].swap_path.as_ref(), Some(&declined));
}

#[test]
fn a_rename_keeps_a_swap_whose_recovery_is_unanswered() {
    let (mut app, dir, declined) = app_at_a_recovery_prompt();
    let idx = app.focused_slot_idx();

    app.retarget_slot_file(idx, dir.path().join("b.txt"));
    app.cleanup_swaps_on_exit();

    assert_eq!(swap::read_swap(&declined).unwrap().1, "swapped");
    assert_ne!(app.slots[idx].swap_path.as_ref(), Some(&declined));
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
