//! No explorer operation replaces or empties something that exists.

use std::path::{
    Path,
    PathBuf,
};

use hjkl_app::trash::TrashRoot;
use hjkl_engine::{
    BufferEdit,
    VimMode,
};
use hjkl_vim::VimEditorExt;
use ttyr::event::{
    KeyCode,
    KeyEvent,
    KeyModifiers,
};

use crate::app::App;
use crate::app::event_loop::KeyOutcome;
use crate::app::explorer::apply::{
    AppliedOp,
    apply_applied,
    apply_ops,
    revert_ops,
};
use crate::app::explorer::reconcile::FsOp;
use crate::keymap_actions::AppAction;

const REFUSAL: &str = "destination exists — refusing to overwrite";

/// A directory to work in and, apart from it, a trash.
pub(super) struct Sandbox {
    pub(super) work: tempfile::TempDir,
    _trash_dir: tempfile::TempDir,
    pub(super) trash: TrashRoot,
}

impl Sandbox {
    pub(super) fn new() -> Self {
        let trash_dir = tempfile::tempdir().unwrap();
        Self {
            work: tempfile::tempdir().unwrap(),
            trash: TrashRoot::At(trash_dir.path().join("trash")),
            _trash_dir: trash_dir,
        }
    }

    pub(super) fn path(&self, name: &str) -> PathBuf {
        self.work.path().join(name)
    }

    pub(super) fn file(&self, name: &str, content: &str) -> PathBuf {
        let path = self.path(name);
        std::fs::write(&path, content).unwrap();
        path
    }
}

pub(super) fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

pub(super) fn assert_refused(errors: &[String]) {
    assert!(
        errors.len() == 1 && errors[0].contains(REFUSAL),
        "expected one refusal, got {errors:?}"
    );
}

fn rename(from: &Path, to: &Path) -> FsOp {
    FsOp::Rename {
        from: from.to_path_buf(),
        to: to.to_path_buf(),
    }
}

#[test]
fn creating_a_file_over_an_existing_one_is_refused() {
    let sb = Sandbox::new();
    let a = sb.file("a.txt", "keep");
    let ops = [FsOp::CreateFile(a.clone(), true)];
    let (created, applied, errors) = apply_ops(&ops, &mut Vec::new(), &sb.trash);
    assert_eq!(read(&a), "keep");
    assert!(created.is_empty() && applied.is_empty(), "{applied:?}");
    assert_refused(&errors);
}

#[test]
fn an_existing_directory_is_not_journalled_and_so_survives_undo() {
    let sb = Sandbox::new();
    let dir = sb.path("d");
    std::fs::create_dir(&dir).unwrap();
    let inner = sb.file("d/inner.txt", "keep");
    let ops = [FsOp::CreateDir(dir.clone(), true)];
    let mut trashed = Vec::new();
    let (_, applied, errors) = apply_ops(&ops, &mut trashed, &sb.trash);
    revert_ops(&applied, &mut trashed, &sb.trash);
    assert_eq!(read(&inner), "keep");
    assert!(applied.is_empty(), "{applied:?}");
    assert_refused(&errors);
}

#[test]
fn a_new_file_can_be_typed_through_existing_directories() {
    let sb = Sandbox::new();
    std::fs::create_dir(sb.path("d")).unwrap();
    let other = sb.file("d/other.txt", "keep");
    let new = sb.path("d/sub/new.txt");
    let ops = [FsOp::CreateFile(new.clone(), true)];
    let (_, _, errors) = apply_ops(&ops, &mut Vec::new(), &sb.trash);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(read(&new), "");
    assert_eq!(read(&other), "keep");
}

#[test]
fn a_directory_made_for_a_moved_file_is_journalled_once_and_undone() {
    let sb = Sandbox::new();
    let from = sb.file("f.txt", "keep");
    let dir = sb.path("new");
    let to = dir.join("f.txt");
    let ops = [rename(&from, &to), FsOp::CreateDir(dir.clone(), true)];
    let mut trashed = Vec::new();
    let (_, applied, errors) = apply_ops(&ops, &mut trashed, &sb.trash);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(applied.len(), 2, "the directory and the move: {applied:?}");
    let (_, errors) = revert_ops(&applied, &mut trashed, &sb.trash);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(read(&from), "keep");
    assert!(!dir.exists());
}

#[test]
fn restoring_a_trashed_file_does_not_replace_a_newer_one() {
    let sb = Sandbox::new();
    let a = sb.file("a.txt", "old");
    let mut trashed = Vec::new();
    apply_ops(&[FsOp::Trash(a.clone())], &mut trashed, &sb.trash);
    sb.file("a.txt", "new");
    let ops = [FsOp::CreateFile(a.clone(), true)];
    let (_, applied, errors) = apply_ops(&ops, &mut trashed, &sb.trash);
    assert_eq!(read(&a), "new");
    assert_eq!(trashed.len(), 1, "the entry stays registered");
    assert_eq!(read(&trashed[0].1), "old");
    assert!(applied.is_empty(), "{applied:?}");
    assert_refused(&errors);
}

#[test]
fn restoring_a_trashed_directory_does_not_replace_a_newer_one() {
    let sb = Sandbox::new();
    let dir = sb.path("d");
    std::fs::create_dir(&dir).unwrap();
    sb.file("d/inner.txt", "old");
    let mut trashed = Vec::new();
    apply_ops(&[FsOp::Trash(dir.clone())], &mut trashed, &sb.trash);
    // Empty, which `rename` would replace on Unix.
    std::fs::create_dir(&dir).unwrap();
    let ops = [FsOp::CreateDir(dir.clone(), true)];
    let (_, applied, errors) = apply_ops(&ops, &mut trashed, &sb.trash);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    assert_eq!(trashed.len(), 1, "the entry stays registered");
    assert_eq!(read(&trashed[0].1.join("inner.txt")), "old");
    assert!(applied.is_empty(), "{applied:?}");
    assert_refused(&errors);
}

#[test]
fn undoing_a_trash_does_not_replace_a_newer_file() {
    let sb = Sandbox::new();
    let a = sb.file("a.txt", "old");
    let mut trashed = Vec::new();
    let (_, applied, _) = apply_ops(&[FsOp::Trash(a.clone())], &mut trashed, &sb.trash);
    sb.file("a.txt", "new");
    let (redo, errors) = revert_ops(&applied, &mut trashed, &sb.trash);
    assert_eq!(read(&a), "new");
    assert_eq!(trashed.len(), 1, "the entry stays registered");
    assert_eq!(read(&trashed[0].1), "old");
    assert!(redo.is_empty(), "{redo:?}");
    assert_refused(&errors);
}

#[test]
fn undoing_a_rename_does_not_replace_a_newer_file() {
    let sb = Sandbox::new();
    let a = sb.file("a.txt", "old");
    let b = sb.path("b.txt");
    let mut trashed = Vec::new();
    let (_, applied, _) = apply_ops(&[rename(&a, &b)], &mut trashed, &sb.trash);
    sb.file("a.txt", "new");
    let (redo, errors) = revert_ops(&applied, &mut trashed, &sb.trash);
    assert_eq!(read(&a), "new");
    assert_eq!(read(&b), "old");
    assert!(redo.is_empty(), "{redo:?}");
    assert_refused(&errors);
}

#[test]
fn redoing_a_rename_does_not_replace_a_newer_file() {
    let sb = Sandbox::new();
    let a = sb.file("a.txt", "old");
    let b = sb.path("b.txt");
    let mut trashed = Vec::new();
    let (_, applied, _) = apply_ops(&[rename(&a, &b)], &mut trashed, &sb.trash);
    let (redo, _) = revert_ops(&applied, &mut trashed, &sb.trash);
    sb.file("b.txt", "new");
    let (_, applied, errors) = apply_applied(&redo, &mut trashed, &sb.trash);
    assert_eq!(read(&b), "new");
    assert_eq!(read(&a), "old");
    assert!(applied.is_empty(), "{applied:?}");
    assert_refused(&errors);
}

#[test]
fn redoing_a_create_does_not_replace_a_newer_file() {
    let sb = Sandbox::new();
    let a = sb.path("a.txt");
    let mut trashed = Vec::new();
    let ops = [FsOp::CreateFile(a.clone(), true)];
    let (_, applied, _) = apply_ops(&ops, &mut trashed, &sb.trash);
    let (redo, _) = revert_ops(&applied, &mut trashed, &sb.trash);
    sb.file("a.txt", "new");
    let (_, applied, errors) = apply_applied(&redo, &mut trashed, &sb.trash);
    assert_eq!(read(&a), "new");
    assert_eq!(trashed.len(), 1, "the undone file stays in the trash");
    assert!(applied.is_empty(), "{applied:?}");
    assert_refused(&errors);
}

#[test]
fn a_journalled_create_does_not_empty_an_existing_file() {
    let sb = Sandbox::new();
    let a = sb.file("a.txt", "keep");
    let journal = [AppliedOp::Created(a.clone())];
    let (created, applied, errors) = apply_applied(&journal, &mut Vec::new(), &sb.trash);
    assert_eq!(read(&a), "keep");
    assert!(created.is_empty() && applied.is_empty(), "{applied:?}");
    assert_refused(&errors);
}

#[cfg(unix)]
#[test]
fn a_dangling_symlink_is_not_written_through() {
    let sb = Sandbox::new();
    let target = sb.path("target.txt");
    let link = sb.path("link");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let ops = [FsOp::CreateFile(link.clone(), true)];
    let (_, applied, errors) = apply_ops(&ops, &mut Vec::new(), &sb.trash);
    assert!(!target.exists(), "the link's target must not be created");
    assert_eq!(std::fs::read_link(&link).unwrap(), target);
    assert!(applied.is_empty(), "{applied:?}");
    assert_refused(&errors);
}

#[cfg(unix)]
#[test]
fn renaming_a_symlink_onto_its_target_keeps_the_target() {
    let sb = Sandbox::new();
    let real = sb.file("real.txt", "keep");
    let link = sb.path("link");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let (_, applied, errors) = apply_ops(&[rename(&link, &real)], &mut Vec::new(), &sb.trash);
    assert_eq!(read(&real), "keep");
    assert!(applied.is_empty(), "{applied:?}");
    assert_refused(&errors);
}

#[test]
fn a_new_row_named_like_a_swapped_file_does_not_cost_either_content() {
    let sb = Sandbox::new();
    let a = sb.file("a.txt", "AAA");
    let b = sb.file("b.txt", "BBB");
    let ops = [
        rename(&a, &b),
        rename(&b, &a),
        FsOp::CreateFile(b.clone(), true),
    ];
    let (_, _, errors) = apply_ops(&ops, &mut Vec::new(), &sb.trash);
    assert_eq!(read(&a), "BBB");
    assert_eq!(read(&b), "AAA");
    assert_refused(&errors);
}

#[test]
fn a_chain_of_names_that_ends_at_a_taken_one_moves_nothing() {
    let sb = Sandbox::new();
    let a = sb.file("a.txt", "AAA");
    let b = sb.file("b.txt", "BBB");
    let c = sb.file("c.txt", "CCC");
    let d = sb.file("d.txt", "DDD");
    // `b` cannot become `c`, so `a` cannot become `b`, nor `d` become `a`.
    let ops = [rename(&a, &b), rename(&b, &c), rename(&d, &a)];
    let (_, applied, errors) = apply_ops(&ops, &mut Vec::new(), &sb.trash);
    assert_eq!(
        [read(&a), read(&b), read(&c), read(&d)],
        ["AAA", "BBB", "CCC", "DDD"]
    );
    assert!(applied.is_empty(), "{applied:?}");
    assert!(
        errors.len() == 3 && errors.iter().all(|e| e.contains(REFUSAL)),
        "{errors:?}"
    );
}

#[test]
fn a_parked_file_whose_old_name_was_taken_stays_parked_is_named_and_can_be_undone() {
    let sb = Sandbox::new();
    let a = sb.file("a.txt", "AAA");
    let b = sb.file("b.txt", "BBB");
    let c = sb.file("c.txt", "CCC");
    // `a` waits for `b`, which is to go inside `a`. `c` takes `a`'s name first,
    // so `b` cannot, and then `a` can neither go on nor go back.
    let ops = [rename(&a, &b), rename(&b, &a.join("x")), rename(&c, &a)];
    let mut trashed = Vec::new();
    let (_, applied, errors) = apply_ops(&ops, &mut trashed, &sb.trash);
    assert_eq!([read(&a), read(&b)], ["CCC", "BBB"]);
    let parked = snapshot(sb.work.path())
        .into_iter()
        .find(|(name, _)| name.starts_with(".hjkl-rename-"))
        .expect("the entry keeps a name");
    assert_eq!(parked.1.as_deref(), Some("AAA"));
    assert!(errors.iter().any(|e| e.contains(&parked.0)), "{errors:?}");

    let (_, errors) = revert_ops(&applied, &mut trashed, &sb.trash);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(
        snapshot(sb.work.path()),
        tree(&[
            ("a.txt", Some("AAA")),
            ("b.txt", Some("BBB")),
            ("c.txt", Some("CCC")),
        ])
    );
}

#[test]
fn a_rename_that_only_changes_case_still_works() {
    let sb = Sandbox::new();
    let lower = sb.file("a.txt", "keep");
    let upper = sb.path("A.txt");
    let (_, _, errors) = apply_ops(&[rename(&lower, &upper)], &mut Vec::new(), &sb.trash);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(read(&upper), "keep");
}

#[test]
fn a_cycle_of_three_names_survives_undo_and_redo() {
    let sb = Sandbox::new();
    let a = sb.file("a.txt", "AAA");
    let b = sb.file("b.txt", "BBB");
    let c = sb.file("c.txt", "CCC");
    let ops = [rename(&a, &b), rename(&b, &c), rename(&c, &a)];
    let contents = || [read(&a), read(&b), read(&c)];
    let mut trashed = Vec::new();
    let (_, applied, errors) = apply_ops(&ops, &mut trashed, &sb.trash);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(contents(), ["CCC", "AAA", "BBB"]);
    let (redo, errors) = revert_ops(&applied, &mut trashed, &sb.trash);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(contents(), ["AAA", "BBB", "CCC"]);
    let (_, _, errors) = apply_applied(&redo, &mut trashed, &sb.trash);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(contents(), ["CCC", "AAA", "BBB"]);
}

#[test]
fn a_file_turned_into_a_directory_and_back_survives_undo_and_redo() {
    let sb = Sandbox::new();
    let p = sb.file("thing", "old");
    let mut trashed = Vec::new();
    let to_dir = [FsOp::Trash(p.clone()), FsOp::CreateDir(p.clone(), false)];
    let (_, first, errors) = apply_ops(&to_dir, &mut trashed, &sb.trash);
    assert!(errors.is_empty(), "{errors:?}");
    let to_file = [FsOp::Trash(p.clone()), FsOp::CreateFile(p.clone(), false)];
    let (_, second, errors) = apply_ops(&to_file, &mut trashed, &sb.trash);
    assert!(errors.is_empty(), "{errors:?}");

    let (redo_second, errors) = revert_ops(&second, &mut trashed, &sb.trash);
    assert!(errors.is_empty() && p.is_dir(), "{errors:?}");
    let (redo_first, errors) = revert_ops(&first, &mut trashed, &sb.trash);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(read(&p), "old");
    let (_, _, errors) = apply_applied(&redo_first, &mut trashed, &sb.trash);
    assert!(errors.is_empty() && p.is_dir(), "{errors:?}");
    let (_, _, errors) = apply_applied(&redo_second, &mut trashed, &sb.trash);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(read(&p), "");
}

#[test]
fn undo_gets_each_file_back_from_its_own_trash_slot() {
    let sb = Sandbox::new();
    let a = sb.file("a.txt", "keep");
    // `dd`, then the same name typed here and in a new directory: undo trashes
    // the typed one, which has the name of the file it has to put back.
    let ops = [
        FsOp::Trash(a.clone()),
        FsOp::CreateFile(a.clone(), true),
        FsOp::CreateFile(sb.path("d/a.txt"), true),
    ];
    let mut trashed = Vec::new();
    let (_, applied, errors) = apply_ops(&ops, &mut trashed, &sb.trash);
    assert!(errors.is_empty(), "{errors:?}");
    let (redo, errors) = revert_ops(&applied, &mut trashed, &sb.trash);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(read(&a), "keep");
    assert!(!sb.path("d").exists());
    let (_, _, errors) = apply_applied(&redo, &mut trashed, &sb.trash);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(read(&a), "keep");
    assert_eq!(read(&sb.path("d/a.txt")), "");
}

#[cfg(unix)]
#[test]
fn a_symlink_to_a_directory_can_be_trashed_and_brought_back() {
    let sb = Sandbox::new();
    let dir = sb.path("d");
    std::fs::create_dir(&dir).unwrap();
    let inner = sb.file("d/inner.txt", "keep");
    let link = sb.path("link");
    std::os::unix::fs::symlink(&dir, &link).unwrap();
    let mut trashed = Vec::new();
    let (_, applied, errors) = apply_ops(&[FsOp::Trash(link.clone())], &mut trashed, &sb.trash);
    assert!(errors.is_empty(), "{errors:?}");
    assert!(link.symlink_metadata().is_err());
    let (_, errors) = revert_ops(&applied, &mut trashed, &sb.trash);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(std::fs::read_link(&link).unwrap(), dir);
    assert_eq!(read(&inner), "keep");
}

/// On a filesystem that ignores case, the child is still found under the old
/// spelling of its renamed parent.
#[cfg(any(target_os = "macos", windows))]
#[test]
fn a_directory_and_its_child_can_change_case_together() {
    let sb = Sandbox::new();
    std::fs::create_dir(sb.path("a")).unwrap();
    sb.file("a/x.txt", "keep");
    let ops = [
        rename(&sb.path("a"), &sb.path("A")),
        rename(&sb.path("a/x.txt"), &sb.path("A/X.txt")),
    ];
    let (_, _, errors) = apply_ops(&ops, &mut Vec::new(), &sb.trash);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(read(&sb.path("A/X.txt")), "keep");
}

#[test]
fn a_parked_directory_that_cannot_reach_its_new_name_goes_back_to_its_old_one() {
    let sb = Sandbox::new();
    let dir = sb.path("d");
    std::fs::create_dir(&dir).unwrap();
    sb.file("d/x.txt", "XXX");
    // Into itself, so by way of a temporary name, and under a name too long
    // for a filesystem.
    let ops = [rename(&dir, &dir.join("n".repeat(300)))];
    let (_, applied, errors) = apply_ops(&ops, &mut Vec::new(), &sb.trash);
    assert_eq!(
        snapshot(sb.work.path()),
        tree(&[("d", None), ("d/x.txt", Some("XXX"))])
    );
    assert!(applied.is_empty(), "{applied:?}");
    assert_eq!(errors.len(), 1, "{errors:?}");
}

// ── Through the explorer ──────────────────────────────────────────────────────

/// The content of every non-empty file in the trash.
pub(super) fn trash_contents(sb: &Sandbox) -> Vec<String> {
    let TrashRoot::At(dir) = &sb.trash else {
        panic!("the sandbox names its trash");
    };
    // It is made by the first delete.
    if !dir.exists() {
        return Vec::new();
    }
    snapshot(dir)
        .into_iter()
        .filter_map(|(_, content)| content)
        .filter(|content| !content.is_empty())
        .collect()
}

/// An app with the explorer open on the current directory, its trash apart.
fn open_explorer(sb: &Sandbox) -> App {
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_action(AppAction::ToggleExplorer, 1);
    app.tabs[app.active_tab]
        .explorer
        .as_mut()
        .expect("explorer open")
        .trash_root = sb.trash.clone();
    app
}

/// One key through the event loop's path, reconcile included.
fn press(app: &mut App, c: char) {
    let key = KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE);
    let consumed = matches!(
        app.handle_keypress(key.clone()),
        KeyOutcome::Continue | KeyOutcome::Break
    );
    if !consumed {
        if app.active_editor().vim_mode() == VimMode::Insert {
            app.dispatch_insert_key(key);
        } else {
            hjkl_vim_tui::handle_key(app.active_editor_mut(), &key);
        }
    }
    app.reconcile_window_editors();
    app.maybe_reconcile_explorer();
}

fn explorer_slot(app: &App) -> usize {
    app.slots
        .iter()
        .position(|s| s.is_explorer())
        .expect("explorer slot")
}

/// Add `row` at the top level of the explorer buffer and apply it.
fn type_row(app: &mut App, row: &str) {
    let idx = explorer_slot(app);
    let text = format!("{}\n  {row}", app.slots[idx].buffer().as_string());
    BufferEdit::replace_all(app.slots[idx].buffer_mut(), &text);
    app.reconcile_window_editors();
    app.maybe_reconcile_explorer();
}

fn was_refused(app: &App) -> bool {
    app.bus.history().any(|h| h.body.contains(REFUSAL))
}

#[test]
fn yanking_and_pasting_a_row_does_not_empty_the_file() {
    let sb = Sandbox::new();
    let a = sb.file("a.txt", "keep");
    let _cwd = crate::test_cwd::CwdGuard::enter(sb.work.path());
    let mut app = open_explorer(&sb);

    for c in ['j', 'y', 'y', 'p'] {
        press(&mut app, c);
    }

    assert_eq!(read(&a), "keep");
    assert!(was_refused(&app));
    let idx = explorer_slot(&app);
    let text = app.slots[idx].buffer().as_string();
    assert_eq!(
        text.matches("a.txt").count(),
        1,
        "rebuilt from disk: {text}"
    );
    let pane = app.tabs[app.active_tab].explorer.as_ref().unwrap();
    assert!(pane.undo_stack.is_empty(), "nothing happened to undo");
}

#[test]
fn a_typed_row_does_not_empty_an_ignored_file() {
    let sb = Sandbox::new();
    sb.file(".ignore", "secret.txt\n");
    let secret = sb.file("secret.txt", "keep");
    let _cwd = crate::test_cwd::CwdGuard::enter(sb.work.path());
    let mut app = open_explorer(&sb);

    type_row(&mut app, "secret.txt");

    assert_eq!(read(&secret), "keep");
    assert!(was_refused(&app));
}

#[test]
fn a_typed_row_does_not_empty_a_file_made_since_the_last_refresh() {
    let sb = Sandbox::new();
    let _cwd = crate::test_cwd::CwdGuard::enter(sb.work.path());
    let mut app = open_explorer(&sb);
    let late = sb.file("late.txt", "keep");

    type_row(&mut app, "late.txt");

    assert_eq!(read(&late), "keep");
    assert!(was_refused(&app));
}

#[test]
fn a_refused_undo_keeps_the_file_and_leaves_nothing_to_redo() {
    let sb = Sandbox::new();
    let victim = sb.file("victim.txt", "old");
    let _cwd = crate::test_cwd::CwdGuard::enter(sb.work.path());
    let mut app = open_explorer(&sb);
    for c in ['j', 'd', 'd'] {
        press(&mut app, c);
    }
    sb.file("victim.txt", "new");

    press(&mut app, 'u');

    assert_eq!(read(&victim), "new");
    assert!(was_refused(&app));
    assert_eq!(trash_contents(&sb), ["old"]);
    let pane = app.tabs[app.active_tab].explorer.as_ref().unwrap();
    assert!(pane.redo_stack.is_empty(), "nothing was undone");
}

/// Every entry under `root`: its path, and a file's content.
pub(super) fn snapshot(root: &Path) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.strip_prefix(root).unwrap().components();
            let name: Vec<_> = name.map(|c| c.as_os_str().to_string_lossy()).collect();
            if path.is_dir() {
                out.push((name.join("/"), None));
                pending.push(path);
            } else {
                out.push((name.join("/"), Some(read(&path))));
            }
        }
    }
    out.sort();
    out
}

/// A [`snapshot`] written out: `None` is a directory.
pub(super) fn tree(entries: &[(&str, Option<&str>)]) -> Vec<(String, Option<String>)> {
    entries
        .iter()
        .map(|(name, content)| (name.to_string(), content.map(str::to_string)))
        .collect()
}

fn redo(app: &mut App) {
    let key = KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL);
    app.handle_keypress(key);
    app.reconcile_window_editors();
    app.maybe_reconcile_explorer();
}

/// Replace the explorer buffer's text with `edit` of it and apply it.
fn edit_buffer(app: &mut App, edit: impl FnOnce(String) -> String) {
    let idx = explorer_slot(app);
    let text = edit(app.slots[idx].buffer().as_string());
    BufferEdit::replace_all(app.slots[idx].buffer_mut(), &text);
    app.reconcile_window_editors();
    app.maybe_reconcile_explorer();
}

#[test]
fn undo_puts_back_a_directory_that_a_typed_path_made_again() {
    let sb = Sandbox::new();
    std::fs::create_dir(sb.path("src")).unwrap();
    sb.file("src/old.txt", "keep");
    let _cwd = crate::test_cwd::CwdGuard::enter(sb.work.path());
    let mut app = open_explorer(&sb);
    let before = tree(&[("src", None), ("src/old.txt", Some("keep"))]);
    let after = tree(&[("src", None), ("src/new.txt", Some(""))]);

    for c in ['j', 'd', 'd'] {
        press(&mut app, c);
    }
    type_row(&mut app, "src/new.txt");
    assert_eq!(snapshot(sb.work.path()), after);

    press(&mut app, 'u');
    assert_eq!(snapshot(sb.work.path()), tree(&[]));
    press(&mut app, 'u');
    assert_eq!(snapshot(sb.work.path()), before);

    redo(&mut app);
    assert_eq!(snapshot(sb.work.path()), tree(&[]));
    redo(&mut app);
    assert_eq!(snapshot(sb.work.path()), after);
}

#[test]
fn undo_reverses_a_directory_row_edited_into_a_file_inside_it() {
    let sb = Sandbox::new();
    std::fs::create_dir(sb.path("src")).unwrap();
    sb.file("src/old.txt", "keep");
    let _cwd = crate::test_cwd::CwdGuard::enter(sb.work.path());
    let mut app = open_explorer(&sb);
    let before = tree(&[("src", None), ("src/old.txt", Some("keep"))]);
    let after = tree(&[("src", None), ("src/new.txt", Some(""))]);

    edit_buffer(&mut app, |text| text.replace("src/", "src/new.txt"));
    assert_eq!(snapshot(sb.work.path()), after);

    press(&mut app, 'u');
    assert_eq!(snapshot(sb.work.path()), before);
    redo(&mut app);
    assert_eq!(snapshot(sb.work.path()), after);
}

#[test]
fn swapping_two_open_directories_can_be_undone_and_redone() {
    let sb = Sandbox::new();
    for (dir, file) in [("a", "a/x.txt"), ("b", "b/y.txt")] {
        std::fs::create_dir(sb.path(dir)).unwrap();
        sb.file(file, file);
    }
    let _cwd = crate::test_cwd::CwdGuard::enter(sb.work.path());
    let mut app = open_explorer(&sb);
    let pane = app.tabs[app.active_tab].explorer.as_mut().unwrap();
    for dir in ["a", "b"] {
        let dir = pane.tree.root.join(dir);
        pane.tree.set_expanded(&dir, true);
    }
    pane.tree.rebuild();
    app.explorer_rebuild_buffer();
    let before = tree(&[
        ("a", None),
        ("a/x.txt", Some("a/x.txt")),
        ("b", None),
        ("b/y.txt", Some("b/y.txt")),
    ]);
    let after = tree(&[
        ("a", None),
        ("a/y.txt", Some("b/y.txt")),
        ("b", None),
        ("b/x.txt", Some("a/x.txt")),
    ]);

    edit_buffer(&mut app, |text| {
        text.replace("a/", "?/")
            .replace("b/", "a/")
            .replace("?/", "b/")
    });
    assert_eq!(snapshot(sb.work.path()), after);
    assert!(!app.bus.history().any(|h| h.body.contains("explorer:")));

    press(&mut app, 'u');
    assert_eq!(snapshot(sb.work.path()), before);
    redo(&mut app);
    assert_eq!(snapshot(sb.work.path()), after);
}

// ── Pasted rows carry ids from before the rebuild ────────────────────────────

const FOUR: [(&str, Option<&str>); 4] = [
    ("a", Some("A")),
    ("b", Some("B")),
    ("c", Some("C")),
    ("d", Some("D")),
];

/// The files of [`FOUR`], and the explorer open on them.
fn four_files(sb: &Sandbox) -> (crate::test_cwd::CwdGuard, App) {
    for (name, content) in FOUR {
        sb.file(name, content.unwrap());
    }
    let cwd = crate::test_cwd::CwdGuard::enter(sb.work.path());
    (cwd, open_explorer(sb))
}

fn keys(app: &mut App, keys: &str) {
    for c in keys.chars() {
        press(app, c);
    }
}

#[test]
fn a_cut_row_pasted_below_another_file_comes_back() {
    let sb = Sandbox::new();
    let (_cwd, mut app) = four_files(&sb);
    // `dd` on `c`, up to `a`, `p`.
    keys(&mut app, "jjjddkkp");
    assert_eq!(snapshot(sb.work.path()), tree(&FOUR));
}

#[test]
fn a_cut_row_pasted_above_another_file_comes_back() {
    let sb = Sandbox::new();
    let (_cwd, mut app) = four_files(&sb);
    keys(&mut app, "jjjddP");
    assert_eq!(snapshot(sb.work.path()), tree(&FOUR));
}

#[test]
fn several_cut_rows_come_back_together() {
    let sb = Sandbox::new();
    let (_cwd, mut app) = four_files(&sb);
    // `dj` on `b` cuts `b` and `c`.
    keys(&mut app, "jjdjkp");
    assert_eq!(snapshot(sb.work.path()), tree(&FOUR));
}

#[test]
fn a_row_copied_above_its_original_leaves_the_original_in_place() {
    let sb = Sandbox::new();
    for (dir, file, content) in [("d", "d/x", "X"), ("e", "e/y", "Y")] {
        std::fs::create_dir(sb.path(dir)).unwrap();
        sb.file(file, content);
    }
    let _cwd = crate::test_cwd::CwdGuard::enter(sb.work.path());
    let mut app = open_explorer(&sb);
    let pane = app.tabs[app.active_tab].explorer.as_mut().unwrap();
    for dir in ["d", "e"] {
        let dir = pane.tree.root.join(dir);
        pane.tree.set_expanded(&dir, true);
    }
    pane.tree.rebuild();
    app.explorer_rebuild_buffer();

    // `yy` on `e/y`, up to `d/x`, `p`: the copy lands in `d`.
    keys(&mut app, "jjjjyykkp");

    // There is no copy: the new row is an empty file, as for a typed one.
    let expected = [
        ("d", None),
        ("d/x", Some("X")),
        ("d/y", Some("")),
        ("e", None),
        ("e/y", Some("Y")),
    ];
    assert_eq!(snapshot(sb.work.path()), tree(&expected));
}

#[test]
fn a_cut_row_can_be_pasted_into_another_tabs_explorer() {
    let sb = Sandbox::new();
    let (_cwd, mut app) = four_files(&sb);
    keys(&mut app, "jdd");

    app.dispatch_ex("tabnew");
    app.dispatch_action(AppAction::ToggleExplorer, 1);
    app.tabs[app.active_tab]
        .explorer
        .as_mut()
        .expect("explorer open in the new tab")
        .trash_root = sb.trash.clone();
    keys(&mut app, "jp");

    assert_eq!(snapshot(sb.work.path()), tree(&FOUR));
}

#[test]
fn a_cut_row_can_be_pasted_after_reopening_the_explorer() {
    let sb = Sandbox::new();
    let (_cwd, mut app) = four_files(&sb);
    keys(&mut app, "jdd");

    app.dispatch_action(AppAction::ToggleExplorer, 1);
    app.dispatch_action(AppAction::ToggleExplorer, 1);
    app.tabs[app.active_tab]
        .explorer
        .as_mut()
        .expect("explorer open again")
        .trash_root = sb.trash.clone();
    keys(&mut app, "jp");

    assert_eq!(snapshot(sb.work.path()), tree(&FOUR));
}

#[test]
fn a_create_that_restores_from_the_trash_says_so() {
    let sb = Sandbox::new();
    let (_cwd, mut app) = four_files(&sb);
    // `dd` on `c`, then `p`.
    keys(&mut app, "jjjddp");
    assert!(
        app.bus
            .history()
            .any(|h| h.body == "restored c from the trash")
    );
}

#[test]
fn a_create_that_restores_nothing_does_not_mention_the_trash() {
    let sb = Sandbox::new();
    let (_cwd, mut app) = four_files(&sb);

    type_row(&mut app, "new.txt");

    assert_eq!(read(&sb.path("new.txt")), "");
    assert!(!app.bus.history().any(|h| h.body.contains("from the trash")));
}
