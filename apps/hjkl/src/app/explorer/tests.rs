//! Tests for the file explorer.

use super::render::{
    nodes_from_buffer,
    overlay_nodes_from_buffer,
};
use super::*;
use hjkl_engine::Host;
use hjkl_vim::VimEditorExt;
use std::fs;
use std::path::PathBuf;

/// Build a unique temp dir tree:
/// root/{ a_dir/{ inner.txt }, b_dir/, m_file.txt, z_file.txt }
fn make_tree() -> PathBuf {
    // Unique per call: keying only on the pid made every parallel test that
    // calls make_tree() share one directory, so one test's opening
    // remove_dir_all wiped another's tree mid-run (spurious failures under
    // `cargo test`'s thread pool). A per-call counter isolates them.
    use std::sync::atomic::{
        AtomicU64,
        Ordering,
    };
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let base = std::env::temp_dir().join(format!("hjkl_explorer_test_{}_{n}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(base.join("a_dir")).unwrap();
    fs::create_dir_all(base.join("b_dir")).unwrap();
    fs::write(base.join("a_dir").join("inner.txt"), "x").unwrap();
    fs::write(base.join("m_file.txt"), "x").unwrap();
    fs::write(base.join("z_file.txt"), "x").unwrap();
    base
}

/// Names of the non-root nodes.
fn child_names(tree: &ExplorerTree) -> Vec<String> {
    tree.nodes[1..]
        .iter()
        .map(|n| n.path.file_name().unwrap().to_string_lossy().into_owned())
        .collect()
}

#[test]
fn root_first_then_dirs_first_then_name() {
    let root = make_tree();
    let mut tree = ExplorerTree::new(root.clone());
    assert_eq!(tree.nodes[0].path, root);
    assert!(tree.nodes[0].is_dir && tree.nodes[0].depth == 0);
    // Lazy walk: only the top level is present (a_dir's `inner.txt` absent).
    let names = child_names(&tree);
    for top in ["a_dir", "b_dir", "m_file.txt", "z_file.txt"] {
        assert!(names.contains(&top.to_string()), "{top} must be present");
    }
    assert!(
        !names.contains(&"inner.txt".to_string()),
        "inner.txt is under a collapsed dir — must NOT be present yet; got {names:?}"
    );
    // Top-level order: dirs first (a_dir, b_dir), then files (m, z).
    let a_idx = names.iter().position(|n| n == "a_dir").unwrap();
    let b_idx = names.iter().position(|n| n == "b_dir").unwrap();
    let m_idx = names.iter().position(|n| n == "m_file.txt").unwrap();
    assert!(
        a_idx < b_idx && b_idx < m_idx,
        "dirs-first order, got {names:?}"
    );

    // Expand a_dir → its child appears in DFS order, right after a_dir.
    let a_path = tree.nodes[1].path.clone();
    tree.set_expanded(&a_path, true);
    tree.rebuild();
    let names = child_names(&tree);
    let a_idx = names.iter().position(|n| n == "a_dir").unwrap();
    let i_idx = names.iter().position(|n| n == "inner.txt").unwrap();
    let b_idx = names.iter().position(|n| n == "b_dir").unwrap();
    assert!(
        a_idx < i_idx && i_idx < b_idx,
        "DFS after expand: a_dir < inner.txt < b_dir, got {names:?}"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn expand_inserts_children_at_depth_with_guide() {
    let root = make_tree();
    let mut tree = ExplorerTree::new(root.clone());
    // Lazy: inner.txt absent until a_dir is expanded.
    assert!(!tree.nodes.iter().any(|n| n.path.ends_with("inner.txt")));
    let a_path = tree.nodes[1].path.clone();
    tree.set_expanded(&a_path, true);
    tree.rebuild();
    // a_dir = nodes[1], inner.txt = nodes[2] at depth 2 with a guide.
    let inner = &tree.nodes[2];
    assert_eq!(inner.depth, 2);
    assert!(!inner.is_dir);
    assert_eq!(inner.branches, vec![true]);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn last_child_flag() {
    let root = make_tree();
    let tree = ExplorerTree::new(root.clone());
    assert!(!tree.nodes[1].is_last); // a_dir is NOT last (b_dir, files follow)
    let z = tree.nodes.last().unwrap();
    assert_eq!(z.path.file_name().unwrap(), "z_file.txt");
    assert!(z.is_last);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn collapse_removes_children_from_nodes() {
    // Lazy model: expand/collapse adds/removes the dir's children from
    // `nodes` (no buffer folds — the node list IS the visible tree).
    let root = make_tree();
    let mut tree = ExplorerTree::new(root.clone());
    let a_dir_path = tree.nodes[1].path.clone();
    let has_inner = |t: &ExplorerTree| t.nodes.iter().any(|n| n.path.ends_with("inner.txt"));

    // a_dir starts collapsed → inner.txt absent.
    assert!(!has_inner(&tree), "child of collapsed dir must be absent");

    // Expand → child node appears.
    tree.toggle(&a_dir_path);
    tree.rebuild();
    assert!(has_inner(&tree), "expand must add the child node");

    // Collapse → child node removed.
    tree.toggle(&a_dir_path);
    tree.rebuild();
    assert!(!has_inner(&tree), "collapse must remove the child node");

    // The lazy explorer produces no folds.
    assert!(
        tree.compute_folds().is_empty(),
        "lazy explorer has no folds"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn render_text_line_count_matches_nodes() {
    let root = make_tree();
    let tree = ExplorerTree::new(root.clone());
    let text = tree.render_text();
    let line_count = text.lines().count();
    assert_eq!(
        line_count,
        tree.nodes.len(),
        "render_text line count must equal node count"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn render_text_line_count_after_toggle() {
    // Lazy model: render_text always equals nodes.len() (no hidden lines),
    // and expanding a dir adds its children, growing the line count.
    let root = make_tree();
    let mut tree = ExplorerTree::new(root.clone());
    let line_count_before = tree.render_text().lines().count();
    assert_eq!(line_count_before, tree.nodes.len());

    let a_dir_path = tree.nodes[1].path.clone();
    tree.set_expanded(&a_dir_path, true);
    tree.rebuild();
    let line_count_after = tree.render_text().lines().count();
    assert_eq!(line_count_after, tree.nodes.len());
    assert!(
        line_count_after > line_count_before,
        "expanding a_dir must add inner.txt's line"
    );
    let _ = fs::remove_dir_all(&root);
}

/// Whole-tree search integration: a deep file in a collapsed dir is absent
/// from the lazy tree, but opening it (what selecting it in the fuzzy finder
/// does) reveals it — expanding its ancestors and selecting its row. This is
/// the Snacks-style "find file → reveal in tree" path.
#[test]
fn opening_deep_file_reveals_it_in_lazy_tree() {
    use crate::keymap_actions::AppAction;
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(tmp.path().join("a").join("b")).unwrap();
    std::fs::write(tmp.path().join("a").join("b").join("deep.txt"), b"x").unwrap();
    let _cwd = crate::test_cwd::CwdGuard::enter(tmp.path());

    let mut app = super::super::App::new(None, false, None, None).unwrap();
    app.dispatch_action(AppAction::ToggleExplorer, 1);

    let has_deep = |app: &super::super::App| {
        app.tabs[app.active_tab]
            .explorer
            .as_ref()
            .unwrap()
            .tree
            .nodes
            .iter()
            .any(|n| n.path.file_name().is_some_and(|f| f == "deep.txt"))
    };
    // Lazy: deep.txt is under collapsed dirs → absent.
    assert!(!has_deep(&app), "deep.txt must be absent before reveal");

    // Open it (the fuzzy finder's select path does exactly this).
    app.dispatch_action(AppAction::FocusRight, 1);
    app.dispatch_ex("edit a/b/deep.txt");

    // The explorer followed the active buffer: deep.txt now in the tree, and
    // its ancestor dirs were lazily expanded to reach it.
    let revealed = has_deep(&app);
    let a_expanded = app.tabs[app.active_tab]
        .explorer
        .as_ref()
        .unwrap()
        .tree
        .is_expanded(&std::env::current_dir().unwrap().join("a"));
    assert!(revealed, "opening deep.txt must reveal it in the lazy tree");
    assert!(a_expanded, "reveal must lazily expand ancestor dir `a`");
}

/// `/` in the explorer opens the whole-tree fuzzy finder (not a plain buffer
/// search over the visible lazy rows).
#[test]
fn slash_in_explorer_opens_fuzzy_finder() {
    use crate::keymap_actions::AppAction;
    use ttyr::event::{
        KeyCode,
        KeyEvent,
        KeyModifiers,
    };
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("a.txt"), b"x").unwrap();
    let _cwd = crate::test_cwd::CwdGuard::enter(tmp.path());

    let mut app = super::super::App::new(None, false, None, None).unwrap();
    app.dispatch_action(AppAction::ToggleExplorer, 1);
    assert!(app.explorer_buf_focused(), "explorer must be focused");
    assert!(app.picker.is_none() && app.search_field.is_none());

    // Press `/` through the production keypress path.
    let _ = app.handle_keypress(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE));

    let picker_open = app.picker.is_some();
    let search_open = app.search_field.is_some();
    assert!(picker_open, "/ in the explorer must open the fuzzy finder");
    assert!(
        !search_open,
        "/ in the explorer must NOT open the plain buffer search prompt"
    );
}

#[test]
fn toggle_explorer_creates_window_and_is_explorer_slot() {
    use crate::keymap_actions::AppAction;
    let mut app = super::super::App::new(None, false, None, None).unwrap();
    assert!(app.tabs[app.active_tab].explorer.is_none());
    // Open explorer.
    app.dispatch_action(AppAction::ToggleExplorer, 1);
    assert!(
        app.tabs[app.active_tab].explorer.is_some(),
        "explorer should be open"
    );
    assert!(
        app.slots.iter().any(|s| s.is_explorer()),
        "explorer slot must have is_explorer = true"
    );
    // Close explorer.
    app.dispatch_action(AppAction::ToggleExplorer, 1);
    assert!(
        app.tabs[app.active_tab].explorer.is_none(),
        "explorer should be closed"
    );
}

#[test]
fn explorer_reconcile_creates_file_on_disk() {
    use crate::keymap_actions::AppAction;
    use hjkl_engine::BufferEdit;
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("existing.txt"), "hi").unwrap();
    let _cwd = crate::test_cwd::CwdGuard::enter(tmp.path());

    let mut app = super::super::App::new(None, false, None, None).unwrap();
    app.dispatch_action(AppAction::ToggleExplorer, 1);
    let idx = app.explorer_slot_idx().expect("explorer slot");
    // Append a new file line at the root depth (name_col = 2).
    let cur = app.slots[idx].buffer().as_string();
    let newtext = format!("{cur}\n  newfile.rs");
    BufferEdit::replace_all(app.slots[idx].buffer_mut(), &newtext);
    // Explorer is in Normal mode by default; run the reconcile.
    app.reconcile_window_editors();
    app.maybe_reconcile_explorer();

    let created = tmp.path().join("newfile.rs");
    let exists = created.exists();
    assert!(exists, "reconcile must create newfile.rs on disk");
}

#[test]
fn explorer_o_type_esc_creates_file_real_flow() {
    use crate::keymap_actions::AppAction;
    use ttyr::event::{
        KeyCode,
        KeyEvent,
        KeyModifiers,
    };
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("existing.txt"), "hi").unwrap();
    let _cwd = crate::test_cwd::CwdGuard::enter(tmp.path());

    let mut app = super::super::App::new(None, false, None, None).unwrap();
    app.dispatch_action(AppAction::ToggleExplorer, 1);

    // Replicate the event loop: handle each key; on FallThrough, route to
    // the insert dispatcher (insert mode) or the engine (otherwise); then
    // run the post-key reconcile hook exactly as `run_event_loop` does.
    use crate::app::event_loop::KeyOutcome;
    use hjkl_engine::VimMode;
    let press = |app: &mut super::super::App, code: KeyCode| {
        let key = KeyEvent::new(code, KeyModifiers::NONE);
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
    };
    press(&mut app, KeyCode::Char('o'));
    for c in "made.rs".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Esc);

    let created = tmp.path().join("made.rs");
    let exists = created.exists();
    // The list must reflect disk: the created file appears in the buffer.
    let idx = app.explorer_slot_idx().unwrap();
    let buf = app.slots[idx].buffer().as_string();
    assert!(exists, "o + type + Esc must create the file on disk");
    assert!(
        buf.contains("made.rs"),
        "created file must appear in the explorer list; buf=<<<{buf}>>>"
    );
}

/// Creating a multi-level item (`somedir/test.txt`) must auto-expand the new
/// directory so the freshly-created leaf is visible in the lazy tree.
#[test]
fn create_multilevel_item_expands_new_dir() {
    use crate::keymap_actions::AppAction;
    use hjkl_engine::BufferEdit;
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("existing.txt"), "hi").unwrap();
    let _cwd = crate::test_cwd::CwdGuard::enter(tmp.path());

    let mut app = super::super::App::new(None, false, None, None).unwrap();
    app.dispatch_action(AppAction::ToggleExplorer, 1);
    let idx = app.explorer_slot_idx().unwrap();

    // Append a root-level line for a nested create (2-space indent = depth 1).
    let cur = app.slots[idx].buffer().as_string();
    let newtext = format!("{cur}\n  somedir/test.txt");
    BufferEdit::replace_all(app.slots[idx].buffer_mut(), &newtext);
    app.reconcile_window_editors();
    app.maybe_reconcile_explorer();

    let cwd = std::env::current_dir().unwrap();
    let dir_exists = cwd.join("somedir").is_dir();
    let file_exists = cwd.join("somedir").join("test.txt").exists();
    let ep = app.tabs[app.active_tab].explorer.as_ref().unwrap();
    let expanded = ep.tree.is_expanded(&cwd.join("somedir"));
    let test_visible = ep
        .tree
        .nodes
        .iter()
        .any(|n| n.path.file_name().is_some_and(|f| f == "test.txt"));

    assert!(dir_exists, "somedir/ must be created on disk");
    assert!(file_exists, "somedir/test.txt must be created on disk");
    assert!(
        expanded,
        "the new dir must be expanded after creating a child in it"
    );
    assert!(
        test_visible,
        "test.txt must be visible in the tree after the multi-level create"
    );
}

#[test]
fn explorer_dd_trashes_file_and_drops_it_from_list() {
    use crate::app::event_loop::KeyOutcome;
    use crate::keymap_actions::AppAction;
    use hjkl_engine::VimMode;
    use ttyr::event::{
        KeyCode,
        KeyEvent,
        KeyModifiers,
    };
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("victim.txt"), "bye").unwrap();
    let _cwd = crate::test_cwd::CwdGuard::enter(tmp.path());

    let mut app = super::super::App::new(None, false, None, None).unwrap();
    app.dispatch_action(AppAction::ToggleExplorer, 1);
    let _trash = isolate_trash(&mut app);

    let press = |app: &mut super::super::App, code: KeyCode| {
        let key = KeyEvent::new(code, KeyModifiers::NONE);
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
    };
    // Move onto the victim.txt line (line 1, below the root) and delete it.
    press(&mut app, KeyCode::Char('j'));
    press(&mut app, KeyCode::Char('d'));
    press(&mut app, KeyCode::Char('d'));

    let on_disk = tmp.path().join("victim.txt").exists();
    let idx = app.explorer_slot_idx().unwrap();
    let buf = app.slots[idx].buffer().as_string();
    assert!(!on_disk, "dd must remove victim.txt from disk (to trash)");
    assert!(
        !buf.contains("victim.txt"),
        "dd'd file must drop from the list; buf=<<<{buf}>>>"
    );
}

/// Renaming a file in the explorer must retarget any open buffer on that
/// file: the slot's filename follows the rename, and a subsequent `:w`
/// writes the NEW path instead of silently recreating the old one
/// (forking the file).
#[test]
fn explorer_rename_retargets_open_buffer() {
    use crate::app::explorer::reconcile::ID_SEP;
    use crate::keymap_actions::AppAction;
    use hjkl_engine::BufferEdit;
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("a.txt"), "alpha\n").unwrap();
    let _cwd = crate::test_cwd::CwdGuard::enter(tmp.path());

    let mut app = super::super::App::new(None, false, None, None).unwrap();
    app.dispatch_ex("edit a.txt");
    let file_slot = app
        .slots
        .iter()
        .position(|s| s.filename.as_deref().is_some_and(|p| p.ends_with("a.txt")))
        .expect("a.txt must be open in a slot");

    app.dispatch_action(AppAction::ToggleExplorer, 1);
    let _trash = isolate_trash(&mut app);
    let idx = app.explorer_slot_idx().unwrap();
    let cur = app.slots[idx].buffer().as_string();
    let renamed = cur.replace(&format!("a.txt{ID_SEP}"), &format!("b.txt{ID_SEP}"));
    assert_ne!(cur, renamed, "buffer must contain the a.txt line");
    BufferEdit::replace_all(app.slots[idx].buffer_mut(), &renamed);
    app.reconcile_window_editors();
    app.maybe_reconcile_explorer();

    // Disk: renamed.
    assert!(!tmp.path().join("a.txt").exists(), "a.txt renamed away");
    assert_eq!(
        std::fs::read_to_string(tmp.path().join("b.txt")).unwrap(),
        "alpha\n"
    );
    // Open buffer must follow the rename.
    let fname = app.slots[file_slot].filename.clone().expect("filename");
    assert!(
        fname.ends_with("b.txt"),
        "open buffer must be retargeted to the new path, got {fname:?}"
    );
    // `:w` from the file window writes the NEW path; the old path must
    // NOT be recreated (that would fork the file).
    app.dispatch_action(AppAction::FocusRight, 1);
    assert_eq!(app.focused_slot_idx(), file_slot, "file window focused");
    app.dispatch_ex("w");
    assert!(
        !tmp.path().join("a.txt").exists(),
        ":w must not recreate the pre-rename path"
    );
    assert_eq!(
        std::fs::read_to_string(tmp.path().join("b.txt")).unwrap(),
        "alpha\n"
    );
}

/// Renaming a DIRECTORY in the explorer must rebase open buffers on files
/// nested under it (path-component prefix, not string prefix).
#[test]
fn explorer_dir_rename_rebases_nested_open_buffer() {
    use crate::app::explorer::reconcile::ID_SEP;
    use crate::keymap_actions::AppAction;
    use hjkl_engine::BufferEdit;
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(tmp.path().join("d")).unwrap();
    std::fs::write(tmp.path().join("d").join("inner.txt"), "nested").unwrap();
    // A sibling whose name merely string-starts with "d" must NOT be
    // rebased by the dir rename.
    std::fs::write(tmp.path().join("dx.txt"), "decoy").unwrap();
    let _cwd = crate::test_cwd::CwdGuard::enter(tmp.path());

    let mut app = super::super::App::new(None, false, None, None).unwrap();
    app.dispatch_ex("edit d/inner.txt");
    app.dispatch_ex("edit dx.txt");
    let inner_slot = app
        .slots
        .iter()
        .position(|s| {
            s.filename
                .as_deref()
                .is_some_and(|p| p.ends_with("d/inner.txt"))
        })
        .expect("d/inner.txt open");
    let decoy_slot = app
        .slots
        .iter()
        .position(|s| s.filename.as_deref().is_some_and(|p| p.ends_with("dx.txt")))
        .expect("dx.txt open");

    app.dispatch_action(AppAction::ToggleExplorer, 1);
    let _trash = isolate_trash(&mut app);
    let idx = app.explorer_slot_idx().unwrap();
    let cur = app.slots[idx].buffer().as_string();
    let renamed = cur.replace(&format!("d/{ID_SEP}"), &format!("e/{ID_SEP}"));
    assert_ne!(cur, renamed, "buffer must contain the d/ dir line");
    BufferEdit::replace_all(app.slots[idx].buffer_mut(), &renamed);
    app.reconcile_window_editors();
    app.maybe_reconcile_explorer();

    assert!(
        tmp.path().join("e").join("inner.txt").exists(),
        "dir renamed on disk"
    );
    let fname = app.slots[inner_slot].filename.clone().expect("filename");
    assert!(
        fname.ends_with("e/inner.txt"),
        "nested open buffer must be rebased under the renamed dir, got {fname:?}"
    );
    let decoy = app.slots[decoy_slot].filename.clone().expect("filename");
    assert!(
        decoy.ends_with("dx.txt") && !decoy.ends_with("e/dx.txt"),
        "sibling with a string-prefix name must NOT be rebased, got {decoy:?}"
    );
}

/// Trashing a file that is open in a buffer must keep the buffer's
/// content and flag it deleted-on-disk (same as the fs-watch delete
/// path) — the reconcile itself must not silently write the file back.
#[test]
fn explorer_trash_flags_open_buffer_deleted_keeps_content() {
    use crate::keymap_actions::AppAction;
    use hjkl_engine::BufferEdit;
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("a.txt"), "alpha").unwrap();
    let _cwd = crate::test_cwd::CwdGuard::enter(tmp.path());

    let mut app = super::super::App::new(None, false, None, None).unwrap();
    app.dispatch_ex("edit a.txt");
    let file_slot = app
        .slots
        .iter()
        .position(|s| s.filename.as_deref().is_some_and(|p| p.ends_with("a.txt")))
        .expect("a.txt open");

    app.dispatch_action(AppAction::ToggleExplorer, 1);
    let _trash = isolate_trash(&mut app);
    let idx = app.explorer_slot_idx().unwrap();
    let cur = app.slots[idx].buffer().as_string();
    let without: String = cur
        .lines()
        .filter(|l| !l.contains("a.txt"))
        .collect::<Vec<_>>()
        .join("\n");
    assert_ne!(cur, without, "buffer must contain the a.txt line");
    BufferEdit::replace_all(app.slots[idx].buffer_mut(), &without);
    app.reconcile_window_editors();
    app.maybe_reconcile_explorer();

    assert!(
        !tmp.path().join("a.txt").exists(),
        "a.txt trashed on disk — the reconcile must not write it back"
    );
    // Buffer content survives, filename is kept, slot flagged deleted.
    assert_eq!(
        app.slots[file_slot].buffer().as_string(),
        "alpha",
        "the open buffer's content must survive the trash"
    );
    assert!(
        app.slots[file_slot]
            .filename
            .as_deref()
            .is_some_and(|p| p.ends_with("a.txt")),
        "filename kept so an explicit :w can bring the file back"
    );
    assert_eq!(
        app.slots[file_slot].disk_state,
        super::super::DiskState::DeletedOnDisk,
        "trashed open buffer must be flagged deleted-on-disk"
    );
}

#[test]
fn create_keeps_focus_in_explorer() {
    use crate::app::event_loop::KeyOutcome;
    use crate::keymap_actions::AppAction;
    use hjkl_engine::VimMode;
    use ttyr::event::{
        KeyCode,
        KeyEvent,
        KeyModifiers,
    };
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("existing.txt"), "hi").unwrap();
    let _cwd = crate::test_cwd::CwdGuard::enter(tmp.path());

    let mut app = super::super::App::new(None, false, None, None).unwrap();
    app.dispatch_action(AppAction::ToggleExplorer, 1);
    let press = |app: &mut super::super::App, code: KeyCode| {
        let key = KeyEvent::new(code, KeyModifiers::NONE);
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
    };
    press(&mut app, KeyCode::Char('o'));
    for c in "newone.rs".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Esc);

    let focused_explorer = app.explorer_buf_focused();
    let on_disk = tmp.path().join("newone.rs").exists();
    assert!(on_disk, "file should be created");
    assert!(
        focused_explorer,
        "focus must stay in the explorer after creating a file"
    );
}

#[test]
fn paste_moves_cursor_to_pasted_file() {
    use crate::app::event_loop::KeyOutcome;
    use crate::keymap_actions::AppAction;
    use hjkl_engine::VimMode;
    use ttyr::event::{
        KeyCode,
        KeyEvent,
        KeyModifiers,
    };
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("a.txt"), "a").unwrap();
    std::fs::write(tmp.path().join("z.txt"), "z").unwrap();
    let _cwd = crate::test_cwd::CwdGuard::enter(tmp.path());

    let mut app = super::super::App::new(None, false, None, None).unwrap();
    app.dispatch_action(AppAction::ToggleExplorer, 1);
    // The trash lives in its own directory outside the explored tree, so
    // trashed entries never appear as rows (the walk covers the whole tree).
    let _trash = isolate_trash(&mut app);
    let press = |app: &mut super::super::App, code: KeyCode| {
        let key = KeyEvent::new(code, KeyModifiers::NONE);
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
    };
    // Cursor onto a.txt (line 1), delete it (trash), then paste it back.
    press(&mut app, KeyCode::Char('j')); // onto a.txt
    press(&mut app, KeyCode::Char('d'));
    press(&mut app, KeyCode::Char('d')); // a.txt trashed
    press(&mut app, KeyCode::Char('p')); // paste -> restore a.txt

    let on_disk = tmp.path().join("a.txt").exists();
    let cursor_path = {
        let ep = app.tabs[app.active_tab].explorer.as_ref().unwrap();
        let row = app.window_cursor(ep.win_id).0;
        ep.tree.nodes.get(row).map(|n| n.path.clone())
    };
    assert!(on_disk, "a.txt should be restored on disk");
    assert_eq!(
        cursor_path.and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())),
        Some("a.txt".to_string()),
        "cursor should land on the pasted file"
    );
}

#[test]
fn o_on_dir_creates_child_inside() {
    use crate::app::event_loop::KeyOutcome;
    use crate::keymap_actions::AppAction;
    use hjkl_engine::VimMode;
    use ttyr::event::{
        KeyCode,
        KeyEvent,
        KeyModifiers,
    };
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir(tmp.path().join("sub")).unwrap();
    let _cwd = crate::test_cwd::CwdGuard::enter(tmp.path());

    let mut app = super::super::App::new(None, false, None, None).unwrap();
    app.dispatch_action(AppAction::ToggleExplorer, 1);
    let press = |app: &mut super::super::App, code: KeyCode| {
        let key = KeyEvent::new(code, KeyModifiers::NONE);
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
    };
    // Cursor onto the `sub/` dir (line 1), then `o` + name + Esc.
    press(&mut app, KeyCode::Char('j'));
    press(&mut app, KeyCode::Char('o'));
    for c in "kid.txt".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Esc);

    let inside = tmp.path().join("sub").join("kid.txt").exists();
    let sibling = tmp.path().join("kid.txt").exists();
    assert!(
        inside,
        "o on a dir must create the file INSIDE it (sub/kid.txt)"
    );
    assert!(!sibling, "must NOT create a sibling at root (kid.txt)");
}

#[test]
fn cap_o_on_dir_creates_sibling_not_deeper_neighbor() {
    // Real bug repro: `O` on a sibling dir whose *preceding buffer row* is
    // a DEEPER child of the previous dir must copy the cursor line's indent
    // (sibling level), NOT the deeper neighbour's.
    //   <root>
    //     aaa/
    //       kid.txt   <- deeper row, physically above zzz/
    //     zzz/        <- cursor here, press O
    // Expect `twin.txt` at root, NOT inside aaa/.
    use crate::app::event_loop::KeyOutcome;
    use crate::keymap_actions::AppAction;
    use hjkl_engine::VimMode;
    use ttyr::event::{
        KeyCode,
        KeyEvent,
        KeyModifiers,
    };
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir(tmp.path().join("aaa")).unwrap();
    std::fs::write(tmp.path().join("aaa").join("kid.txt"), b"").unwrap();
    std::fs::create_dir(tmp.path().join("zzz")).unwrap();
    let _cwd = crate::test_cwd::CwdGuard::enter(tmp.path());

    let mut app = super::super::App::new(None, false, None, None).unwrap();
    app.dispatch_action(AppAction::ToggleExplorer, 1);
    let press = |app: &mut super::super::App, code: KeyCode| {
        let key = KeyEvent::new(code, KeyModifiers::NONE);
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
    };
    // root(0) → aaa/(1), expand it (reveals kid.txt), → kid.txt(2) → zzz/(3).
    press(&mut app, KeyCode::Char('j')); // onto aaa/
    press(&mut app, KeyCode::Enter); // expand aaa/
    press(&mut app, KeyCode::Char('j')); // onto kid.txt
    press(&mut app, KeyCode::Char('j')); // onto zzz/
    press(&mut app, KeyCode::Char('O'));
    for c in "twin.txt".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Esc);

    let sibling = tmp.path().join("twin.txt").exists();
    let inside = tmp.path().join("aaa").join("twin.txt").exists();
    assert!(
        sibling,
        "O on zzz/ must create a sibling at root (twin.txt)"
    );
    assert!(
        !inside,
        "must NOT inherit the deeper neighbour's indent (aaa/twin.txt)"
    );
}

#[test]
fn buffer_line_click_maps_past_interleaved_explorer_slot() {
    use crate::app::mouse::{
        Zone,
        buffer_line_x_ranges,
        hit_test_zone,
    };
    use crate::keymap_actions::AppAction;
    let pid = std::process::id();
    let f0 = std::env::temp_dir().join(format!("hjkl_bl_a_{pid}.txt"));
    let f1 = std::env::temp_dir().join(format!("hjkl_bl_b_{pid}.txt"));
    std::fs::write(&f0, "a").unwrap();
    std::fs::write(&f1, "b").unwrap();
    let mut app = super::super::App::new(Some(f0.clone()), false, None, None).unwrap();
    // Open the explorer so its slot lands BETWEEN the two file slots.
    app.dispatch_action(AppAction::ToggleExplorer, 1); // slot 1 = explorer
    app.dispatch_action(AppAction::FocusRight, 1); // focus the editor window
    app.dispatch_ex(&format!("edit {}", f1.display())); // slot 2 = f1

    // View line shows f0, f1 (explorer skipped). Clicking the LAST entry
    // must resolve to f1's real slot — NOT the interleaved explorer slot.
    let ranges = buffer_line_x_ranges(&app, 80);
    assert!(ranges.len() >= 2, "expected >=2 entries, got {ranges:?}");
    let col = ranges[ranges.len() - 1].0;
    match hit_test_zone(&app, col, 0) {
        Zone::BufferLine { slot_idx } => {
            assert!(
                !app.slots[slot_idx].is_explorer(),
                "buffer-line click must not map to the explorer slot"
            );
            assert_eq!(
                app.slots[slot_idx].filename.as_deref(),
                Some(f1.as_path()),
                "last buffer-line entry must map to f1"
            );
        }
        other => panic!("expected BufferLine zone, got {other:?}"),
    }
    let _ = std::fs::remove_file(&f0);
    let _ = std::fs::remove_file(&f1);
}

#[test]
fn switch_to_never_targets_the_explorer_window() {
    use crate::keymap_actions::AppAction;
    let f1 = std::env::temp_dir().join(format!("hjkl_exp_st_{}.txt", std::process::id()));
    std::fs::write(&f1, "hello").unwrap();
    let mut app = super::super::App::new(Some(f1.clone()), false, None, None).unwrap();
    // Open the explorer — it gets focused.
    app.dispatch_action(AppAction::ToggleExplorer, 1);
    assert!(app.explorer_buf_focused(), "explorer should be focused");

    // Switching to the real buffer while the explorer is focused must NOT
    // clobber the explorer pane — it redirects to a non-explorer window.
    let real_idx = app.slots.iter().position(|s| !s.is_explorer()).unwrap();
    app.switch_to(real_idx);

    assert!(
        !app.explorer_buf_focused(),
        "switch_to must move focus off the explorer window"
    );
    assert!(
        !app.active().is_explorer(),
        "active buffer must be the real one"
    );
    let ep_win = app.tabs[app.active_tab].explorer.as_ref().unwrap().win_id;
    let ep_slot = app.windows[ep_win].as_ref().unwrap().slot;
    assert!(
        app.slots[ep_slot].is_explorer(),
        "the explorer window must still display the explorer buffer"
    );
    let _ = std::fs::remove_file(&f1);
}

#[test]
fn buffer_next_skips_explorer_slot() {
    use crate::keymap_actions::AppAction;
    // Create two real files so buffer_next has something to cycle through.
    let f1 = std::env::temp_dir().join(format!("hjkl_exp_bn_a_{}.txt", std::process::id()));
    let f2 = std::env::temp_dir().join(format!("hjkl_exp_bn_b_{}.txt", std::process::id()));
    std::fs::write(&f1, "hello").unwrap();
    std::fs::write(&f2, "world").unwrap();
    let mut app = super::super::App::new(Some(f1.clone()), false, None, None).unwrap();
    // Open a second real buffer.
    app.dispatch_ex(&format!("edit {}", f2.display()));
    // Open the explorer (it gets focused).
    app.dispatch_action(AppAction::ToggleExplorer, 1);
    assert!(app.tabs[app.active_tab].explorer.is_some());
    // Focus the right (editor) window so buffer_next operates on a real slot.
    app.dispatch_action(AppAction::FocusRight, 1);
    assert!(!app.active().is_explorer(), "should be on a real slot now");
    // buffer_next should never land on the explorer slot.
    for _ in 0..10 {
        app.buffer_next();
        assert!(
            !app.active().is_explorer(),
            "buffer_next must skip is_explorer slots"
        );
    }
    let _ = std::fs::remove_file(&f1);
    let _ = std::fs::remove_file(&f2);
}

// ── New tests for plan features ────────────────────────────────────────

/// Build a unique temp dir with dotfiles:
/// root/{ .hidden_dir/, .hidden_file, visible.txt }
fn make_dotfile_tree() -> PathBuf {
    let base = std::env::temp_dir().join(format!("hjkl_explorer_dot_test_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(base.join(".hidden_dir")).unwrap();
    fs::write(base.join(".hidden_file"), "x").unwrap();
    fs::write(base.join("visible.txt"), "x").unwrap();
    base
}

#[test]
fn read_children_shows_dotfiles_by_default() {
    let root = make_dotfile_tree();
    let tree = ExplorerTree::new(root.clone());
    // Dotfiles are shown by default now; `.git` would still be skipped.
    let names = child_names(&tree);
    assert!(
        names.iter().any(|n| n.starts_with('.')),
        "dotfiles should be shown by default, got: {names:?}"
    );
    assert!(
        names.contains(&"visible.txt".to_string()),
        "visible.txt should be present"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn toggle_hidden_hides_then_shows_dotfiles() {
    let root = make_dotfile_tree();
    let mut tree = ExplorerTree::new(root.clone());
    assert!(
        child_names(&tree).iter().any(|n| n.starts_with('.')),
        "dotfiles should be shown before toggle"
    );
    tree.toggle_hidden();
    let names = child_names(&tree);
    assert!(
        !names.iter().any(|n| n.starts_with('.')),
        "dotfiles should be hidden after toggle_hidden, got: {names:?}"
    );
    // Toggle back.
    tree.toggle_hidden();
    assert!(
        child_names(&tree).iter().any(|n| n.starts_with('.')),
        "dotfiles should be shown again after second toggle"
    );
    let _ = fs::remove_dir_all(&root);
}

/// The unification claim, made checkable: the explorer's tree and the
/// walk the file picker and both grep paths run must select the same set
/// of paths. Anything visible here is findable there and vice versa.
///
/// Compared against `hjkl_fs::project::walk_builder` rather than against a
/// hand-written expected list, so the two cannot drift apart without this
/// failing — a hardcoded list would just be a second policy to keep in
/// step.
#[test]
fn explorer_tree_lists_exactly_what_the_shared_walk_selects() {
    use std::collections::BTreeSet;
    let base = std::env::temp_dir().join(format!(
        "hjkl_explorer_policy_{}_{}",
        std::process::id(),
        line!()
    ));
    let _ = fs::remove_dir_all(&base);
    // `.gitignore` rules only apply inside a repository — the marker
    // directory is what arms them, and it must also stay out of the tree.
    fs::create_dir_all(base.join(".git")).unwrap();
    fs::write(base.join(".git").join("config"), "x").unwrap();
    fs::write(base.join(".gitignore"), "target/\nsecret.txt\n").unwrap();
    fs::create_dir_all(base.join("target")).unwrap();
    fs::write(base.join("target").join("build.o"), "x").unwrap();
    fs::create_dir_all(base.join(".github")).unwrap();
    fs::write(base.join(".github").join("ci.yml"), "x").unwrap();
    fs::write(base.join(".env.example"), "x").unwrap();
    fs::write(base.join("secret.txt"), "x").unwrap();
    fs::write(base.join("main.rs"), "x").unwrap();

    let mut tree = ExplorerTree::new(base.clone());
    // Expand everything so the lazy tree covers the same depth as the walk.
    for p in [base.join(".github"), base.join("target")] {
        tree.expanded.insert(p);
    }
    tree.rebuild();

    let from_tree: BTreeSet<String> = tree
        .nodes
        .iter()
        .filter(|n| n.path != base)
        .map(|n| {
            n.path
                .strip_prefix(&base)
                .unwrap_or(&n.path)
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    let from_walk: BTreeSet<String> = hjkl_fs::project::walk_builder(&base)
        .build()
        .filter_map(Result::ok)
        .filter(|e| e.depth() > 0)
        .map(|e| {
            e.path()
                .strip_prefix(&base)
                .unwrap_or_else(|_| e.path())
                .to_string_lossy()
                .into_owned()
        })
        .collect();

    assert_eq!(from_tree, from_walk);
    // Spot-check the properties the equality is standing in for, so a
    // future change that breaks BOTH sides the same way still fails.
    assert!(from_tree.contains(".env.example"), "{from_tree:?}");
    assert!(!from_tree.contains("secret.txt"), "{from_tree:?}");
    assert!(
        !from_tree.iter().any(|p| p.starts_with("target")),
        "{from_tree:?}"
    );
    assert!(
        !from_tree
            .iter()
            .any(|p| p.starts_with(".git/") || p == ".git"),
        "{from_tree:?}"
    );
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn reveal_expands_ancestors_and_returns_row() {
    let root = make_tree();
    // Build a fresh tree (root expanded by default, a_dir is NOT expanded).
    let mut tree = ExplorerTree::new(root.clone());
    let inner = root.join("a_dir").join("inner.txt");
    // inner.txt is two levels deep; reveal should expand a_dir.
    let row = tree.reveal(&inner);
    assert!(
        row.is_some(),
        "reveal should return a row for an existing path"
    );
    let row = row.unwrap();
    assert_eq!(
        tree.nodes[row].path, inner,
        "node at returned row should be inner.txt"
    );
    assert!(
        tree.is_expanded(&root.join("a_dir")),
        "a_dir should be expanded after reveal"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn set_root_re_roots_to_parent() {
    let root = make_tree();
    let mut tree = ExplorerTree::new(root.join("a_dir"));
    // a_dir is the root; set_root to root's parent brings us up.
    tree.set_root(root.clone());
    // Now root should be the root and a_dir visible as a child.
    assert_eq!(tree.root, root);
    let names = child_names(&tree);
    assert!(
        names.contains(&"a_dir".to_string()),
        "a_dir should be a visible child after set_root: {names:?}"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn explorer_slot_features_disabled_normal_slot_features_enabled() {
    use crate::keymap_actions::AppAction;

    // Open the app with an unnamed scratch buffer (slot 0 = normal).
    let mut app = super::super::App::new(None, false, None, None).unwrap();

    // Normal slot must have all features on.
    let normal = &app.slots[0];
    assert!(
        normal.features.syntax,
        "normal slot: syntax should be enabled"
    );
    assert!(normal.features.lsp, "normal slot: lsp should be enabled");
    assert!(
        normal.features.hover,
        "normal slot: hover should be enabled"
    );

    // Open the explorer — its slot is pushed after the normal slot.
    app.dispatch_action(AppAction::ToggleExplorer, 1);
    let explorer_idx = app
        .slots
        .iter()
        .position(|s| s.is_explorer())
        .expect("explorer slot must exist after ToggleExplorer");
    let exp = &app.slots[explorer_idx];

    assert!(
        !exp.features.syntax,
        "explorer slot: syntax should be disabled"
    );
    assert!(!exp.features.lsp, "explorer slot: lsp should be disabled");
    assert!(
        !exp.features.hover,
        "explorer slot: hover should be disabled"
    );
}

/// Explorer slot must be modifiable (oil.nvim-style editing).
#[test]
fn explorer_slot_is_modifiable() {
    use crate::keymap_actions::AppAction;

    let mut app = super::super::App::new(None, false, None, None).unwrap();
    app.dispatch_action(AppAction::ToggleExplorer, 1);
    let explorer_idx = app
        .slots
        .iter()
        .position(|s| s.is_explorer())
        .expect("explorer slot must exist after ToggleExplorer");
    let exp = &app.slots[explorer_idx];
    assert!(
        exp.is_modifiable(),
        "explorer slot must be modifiable (oil.nvim-style editing)"
    );
}

/// `render_text` emits `name/` for non-root directory nodes.
#[test]
fn render_text_dirs_have_trailing_slash() {
    let root = make_tree();
    let tree = ExplorerTree::new(root.clone());
    let text = tree.render_text();
    let lines: Vec<&str> = text.lines().collect();
    // The root line (depth 0) has no trailing slash.
    let root_name = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    assert!(
        lines[0].trim_start().starts_with(&root_name) && !lines[0].trim_start().ends_with('/'),
        "root line must not end with '/': {:?}",
        lines[0]
    );
    // Non-root dir nodes (a_dir, b_dir) must contain trailing '/' before
    // the ID_SEP tail. Strip the id tail first.
    for line in &lines[1..] {
        let trimmed = line.trim_start();
        // Strip id tail (everything from first ID_SEP onward).
        let name_part = if let Some(sep) = trimmed.find(crate::app::explorer::reconcile::ID_SEP) {
            &trimmed[..sep]
        } else {
            trimmed
        };
        if name_part.starts_with("a_dir") || name_part.starts_with("b_dir") {
            assert!(
                name_part.ends_with('/'),
                "dir line must end with '/' (before id tail): {trimmed:?}"
            );
        }
    }
    let _ = fs::remove_dir_all(&root);
}

/// `<C-s>` → ExplorerOpenVsplit; `<C-S-s>` → ExplorerOpenSplit; `<C-v>` is
/// UNBOUND (falls through to visual-block); `<C-t>` → ExplorerOpenTab;
/// `gh` → ExplorerToggleHidden; `gi` → ExplorerToggleGitignore.
#[test]
fn explorer_keymap_ctrl_open_and_g_toggles() {
    use crate::app::keymap_build::build_explorer_keymap;
    use crate::keymap_actions::AppAction;
    use hjkl_keymap::{
        KeyEvent as KmKeyEvent,
        KeyResolve,
    };
    use hjkl_vim::Mode;

    let now = std::time::Instant::now();

    // Feed a sequence of key events into a fresh keymap and return the
    // matched action, if any. A fresh keymap is built per call because
    // Keymap doesn't implement Clone.
    let resolve = |events: &[KmKeyEvent]| -> Option<AppAction> {
        let mut km = build_explorer_keymap(' ');
        let mut result = None;
        for &ev in events {
            match km.feed(Mode::Normal, ev, now) {
                KeyResolve::Match(b) => {
                    result = Some(b.action);
                    break;
                }
                KeyResolve::Pending => {}
                KeyResolve::Ambiguous => {
                    if let KeyResolve::Match(b) = km.timeout_resolve(Mode::Normal) {
                        result = Some(b.action);
                    }
                    break;
                }
                KeyResolve::Unbound(_) => break,
            }
        }
        result
    };

    assert_eq!(
        resolve(&[KmKeyEvent::ctrl('s')]),
        Some(AppAction::ExplorerOpenVsplit),
        "<C-s> must map to ExplorerOpenVsplit"
    );
    assert_eq!(
        resolve(&[KmKeyEvent::new(
            hjkl_keymap::KeyCode::Char('s'),
            hjkl_keymap::KeyModifiers::CTRL | hjkl_keymap::KeyModifiers::SHIFT,
        )]),
        Some(AppAction::ExplorerOpenSplit),
        "<C-S-s> must map to ExplorerOpenSplit"
    );
    assert_eq!(
        resolve(&[KmKeyEvent::ctrl('v')]),
        None,
        "<C-v> must be unbound in the explorer (falls through to visual-block)"
    );
    assert_eq!(
        resolve(&[KmKeyEvent::ctrl('t')]),
        Some(AppAction::ExplorerOpenTab),
        "<C-t> must map to ExplorerOpenTab"
    );
    assert_eq!(
        resolve(&[KmKeyEvent::char('g'), KmKeyEvent::char('h')]),
        Some(AppAction::ExplorerToggleHidden),
        "gh must map to ExplorerToggleHidden"
    );
    assert_eq!(
        resolve(&[KmKeyEvent::char('g'), KmKeyEvent::char('i')]),
        Some(AppAction::ExplorerToggleGitignore),
        "gi must map to ExplorerToggleGitignore"
    );
}

/// `dd` on an OPEN (unfolded) dir deletes the WHOLE subtree — the dir and
/// its children are trashed together; children must NOT be orphaned to root.
#[test]
fn dd_open_dir_deletes_subtree_no_orphans() {
    use crate::app::event_loop::KeyOutcome;
    use crate::keymap_actions::AppAction;
    use hjkl_engine::VimMode;
    use ttyr::event::{
        KeyCode,
        KeyEvent,
        KeyModifiers,
    };
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir(tmp.path().join("d")).unwrap();
    std::fs::write(tmp.path().join("d").join("a.rs"), b"a").unwrap();
    std::fs::write(tmp.path().join("d").join("b.rs"), b"b").unwrap();
    let _cwd = crate::test_cwd::CwdGuard::enter(tmp.path());
    // The explorer roots at the canonicalized cwd; build expected paths from
    // it (tempdirs are symlinked on macOS/CI, so raw `tmp.path()` mismatches).
    let base = std::env::current_dir().unwrap();

    let mut app = super::super::App::new(None, false, None, None).unwrap();
    app.dispatch_action(AppAction::ToggleExplorer, 1);
    let _trash = isolate_trash(&mut app);
    let _win_id = app.tabs[app.active_tab].explorer.as_ref().unwrap().win_id;
    let press = |app: &mut super::super::App, code: KeyCode| {
        let key = KeyEvent::new(code, KeyModifiers::NONE);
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
    };
    let dir = base.join("d");
    let dir_row = app.tabs[app.active_tab]
        .explorer
        .as_ref()
        .unwrap()
        .tree
        .nodes
        .iter()
        .position(|n| n.path == dir)
        .unwrap();
    app.set_explorer_window_cursor(dir_row, 0, None);
    // OPEN (unfold) the dir via Enter (ExplorerActivate), matching the real
    // keypress path rather than calling the helper directly.
    press(&mut app, KeyCode::Enter);
    // dd on the now-open dir.
    press(&mut app, KeyCode::Char('d'));
    press(&mut app, KeyCode::Char('d'));

    let dir_gone = !base.join("d").exists();
    let a_orphan = base.join("a.rs").exists();
    let b_orphan = base.join("b.rs").exists();
    assert!(dir_gone, "the dir must be deleted (trashed)");
    assert!(
        !a_orphan && !b_orphan,
        "children must NOT be orphaned to root (a={a_orphan} b={b_orphan})"
    );
}

/// `dd` a dir, then `p` on another dir → the dir moves INTO the target dir
/// with its contents preserved (full keypress → reconcile → filesystem).
#[test]
fn dd_dir_then_p_on_dir_moves_into_target() {
    use crate::app::event_loop::KeyOutcome;
    use crate::keymap_actions::AppAction;
    use hjkl_engine::VimMode;
    use ttyr::event::{
        KeyCode,
        KeyEvent,
        KeyModifiers,
    };
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir(tmp.path().join("mover")).unwrap();
    std::fs::write(tmp.path().join("mover").join("inner.txt"), b"CONTENT").unwrap();
    std::fs::create_dir(tmp.path().join("target")).unwrap();
    std::fs::write(tmp.path().join("target").join("keep.txt"), b"k").unwrap();
    let _cwd = crate::test_cwd::CwdGuard::enter(tmp.path());
    let base = std::env::current_dir().unwrap();

    let mut app = super::super::App::new(None, false, None, None).unwrap();
    app.dispatch_action(AppAction::ToggleExplorer, 1);
    let _trash = isolate_trash(&mut app);
    let _win_id = app.tabs[app.active_tab].explorer.as_ref().unwrap().win_id;
    let press = |app: &mut super::super::App, code: KeyCode| {
        let key = KeyEvent::new(code, KeyModifiers::NONE);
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
    };
    let row_of = |app: &super::super::App, p: &std::path::Path| -> Option<usize> {
        app.tabs[app.active_tab]
            .explorer
            .as_ref()
            .unwrap()
            .tree
            .nodes
            .iter()
            .position(|n| n.path == p)
    };
    let set_cursor = |app: &mut super::super::App, row: usize| {
        app.set_explorer_window_cursor(row, 0, None);
    };

    let mover = base.join("mover");
    let mr = row_of(&app, &mover).unwrap();
    set_cursor(&mut app, mr);
    press(&mut app, KeyCode::Char('d'));
    press(&mut app, KeyCode::Char('d'));

    let target = base.join("target");
    let tr = row_of(&app, &target).expect("target row after dd");
    set_cursor(&mut app, tr);
    press(&mut app, KeyCode::Char('p'));

    let slot = app.slots.iter().position(|s| s.is_explorer()).unwrap();
    let buf = app.slots[slot].buffer().as_string();
    let inside = base.join("target").join("mover").join("inner.txt");
    let at_root = base.join("mover").join("inner.txt");
    let inside_exists = inside.exists();
    let inside_content = std::fs::read(&inside).ok();
    let root_exists = at_root.exists();
    assert!(
        inside_exists && inside_content.as_deref() == Some(b"CONTENT".as_slice()),
        "expected target/mover/inner.txt with CONTENT.\n inside={inside_exists} content={inside_content:?} root_still={root_exists}\n buffer:\n{buf:?}"
    );
}

// ── nodes_from_buffer round-trip tests ─────────────────────────────────

/// `render_text` → `nodes_from_buffer` must reproduce the same
/// path/depth/is_dir/is_last/branches for a non-trivial tree.
#[test]
fn nodes_from_buffer_roundtrip_simple() {
    let root = make_tree();
    // Full-tree walk: depth-2 nodes always present; toggle only changes folds.
    let tree = ExplorerTree::new(root.clone());

    let text = tree.render_text();
    let parsed = nodes_from_buffer(&text, &root);

    assert_eq!(
        tree.nodes.len(),
        parsed.len(),
        "roundtrip must preserve node count; tree.nodes={} parsed={}",
        tree.nodes.len(),
        parsed.len()
    );

    for (i, (orig, got)) in tree.nodes.iter().zip(parsed.iter()).enumerate() {
        assert_eq!(orig.path, got.path, "node[{i}] path mismatch");
        assert_eq!(orig.depth, got.depth, "node[{i}] depth mismatch");
        assert_eq!(orig.is_dir, got.is_dir, "node[{i}] is_dir mismatch");
        assert_eq!(orig.is_last, got.is_last, "node[{i}] is_last mismatch");
        assert_eq!(orig.branches, got.branches, "node[{i}] branches mismatch");
    }

    let _ = fs::remove_dir_all(&root);
}

/// Round-trip for a deeper nested tree with mixed last/non-last siblings.
#[test]
fn nodes_from_buffer_roundtrip_nested_mixed() {
    // Build: root/{ p/ { a/ { x.rs }, b.rs }, q.rs }
    let base = std::env::temp_dir().join(format!("hjkl_nfb_nested_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(base.join("p").join("a")).unwrap();
    fs::write(base.join("p").join("a").join("x.rs"), "").unwrap();
    fs::write(base.join("p").join("b.rs"), "").unwrap();
    fs::write(base.join("q.rs"), "").unwrap();

    // Full-tree walk: all nodes present without needing to toggle.
    let tree = ExplorerTree::new(base.clone());

    let text = tree.render_text();
    let parsed = nodes_from_buffer(&text, &base);

    assert_eq!(tree.nodes.len(), parsed.len(), "node count mismatch");
    for (i, (orig, got)) in tree.nodes.iter().zip(parsed.iter()).enumerate() {
        assert_eq!(orig.path, got.path, "node[{i}] path");
        assert_eq!(orig.depth, got.depth, "node[{i}] depth");
        assert_eq!(orig.is_dir, got.is_dir, "node[{i}] is_dir");
        assert_eq!(orig.is_last, got.is_last, "node[{i}] is_last");
        assert_eq!(orig.branches, got.branches, "node[{i}] branches");
    }

    let _ = fs::remove_dir_all(&base);
}

/// Mid-edit alignment: a blank line (e.g. a fresh `o`/`O` open-line before
/// the name is typed) must become a `None` slot so every real node below it
/// keeps its buffer-row index — otherwise the render overlay paints icons /
/// git colors a row off.
#[test]
fn overlay_nodes_blank_line_keeps_alignment() {
    let root = Path::new("/r");
    //  row0: root           depth 0
    //  row1: dir/           depth 1
    //  row2: <blank>        (fresh open-line — no name yet)
    //  row3: file.txt       depth 1
    let text = "  r\n    dir/\n      \n    file.txt";
    let ov = overlay_nodes_from_buffer(text, root);

    assert_eq!(ov.len(), 4, "one slot per buffer line");
    assert_eq!(ov[0].as_ref().unwrap().depth, 0, "root depth 0");
    assert!(ov[1].as_ref().unwrap().is_dir, "row1 is the dir");
    assert_eq!(ov[1].as_ref().unwrap().depth, 1);
    assert!(ov[2].is_none(), "blank line → None slot (alignment hole)");
    let f = ov[3].as_ref().expect("row3 present");
    assert!(!f.is_dir, "row3 is the file");
    assert_eq!(f.depth, 1, "file stays at depth 1 below the blank");
    assert_eq!(
        f.path,
        Path::new("/r/file.txt"),
        "path resolved to root child"
    );
}

/// Opening a buffer reveals it in the tree WITHOUT collapsing other
/// expanded dirs, and moves the selection onto the opened file. Regression
/// for the destructive full-rebuild that snapped search/click-opened folds
/// shut and landed the cursorline on the wrong row.
#[test]
fn reveal_active_keeps_other_folds_open_and_selects_file() {
    use crate::keymap_actions::AppAction;
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir(tmp.path().join("aaa")).unwrap();
    std::fs::write(tmp.path().join("aaa").join("akid.txt"), b"").unwrap();
    std::fs::create_dir(tmp.path().join("bbb")).unwrap();
    std::fs::write(tmp.path().join("bbb").join("target.txt"), b"x").unwrap();
    let _cwd = crate::test_cwd::CwdGuard::enter(tmp.path());

    let mut app = super::super::App::new(None, false, None, None).unwrap();
    app.dispatch_action(AppAction::ToggleExplorer, 1);

    // Open `aaa/`'s fold directly in the buffer WITHOUT touching `expanded`
    // — this mimics a search reveal (`/`+`n`), the exact case the old
    // rebuild-from-`expanded` path wrongly collapsed on the next buffer
    // open.
    let aaa = std::env::current_dir().unwrap().join("aaa");
    let win_id = app.tabs[app.active_tab].explorer.as_ref().unwrap().win_id;
    let aaa_row = app.tabs[app.active_tab]
        .explorer
        .as_ref()
        .unwrap()
        .tree
        .nodes
        .iter()
        .position(|n| n.path == aaa)
        .unwrap();
    let slot = app.slots.iter().position(|s| s.is_explorer()).unwrap();
    app.slots[slot].buffer_mut().open_fold_at(aaa_row);
    let aaa_open = !app.slots[slot]
        .buffer()
        .folds()
        .iter()
        .any(|f| f.start_row == aaa_row && f.closed);
    assert!(aaa_open, "precondition: aaa fold open after activate");

    // Focus the editor window (not the explorer) before opening, so `:edit`
    // doesn't replace the explorer buffer — mirrors the real file-open path.
    app.dispatch_action(AppAction::FocusRight, 1);
    // Open a file under `bbb/` → triggers explorer_reveal_active.
    app.dispatch_ex("edit bbb/target.txt");

    let slot = app.slots.iter().position(|s| s.is_explorer()).unwrap();
    let aaa_row2 = app.tabs[app.active_tab]
        .explorer
        .as_ref()
        .unwrap()
        .tree
        .nodes
        .iter()
        .position(|n| n.path == aaa)
        .unwrap();
    let aaa_still_open = !app.slots[slot]
        .buffer()
        .folds()
        .iter()
        .any(|f| f.start_row == aaa_row2 && f.closed);

    let target = std::env::current_dir()
        .unwrap()
        .join("bbb")
        .join("target.txt");
    let target_row = app.tabs[app.active_tab]
        .explorer
        .as_ref()
        .unwrap()
        .tree
        .nodes
        .iter()
        .position(|n| n.path == target)
        .unwrap();
    let cur = app.window_cursor(win_id).0;

    assert!(
        aaa_still_open,
        "opening a file must not collapse other expanded dirs"
    );
    assert_eq!(
        cur, target_row,
        "explorer selection must move to the opened file"
    );
}

/// Opening a VISIBLE file must not scroll the explorer. With the lazy walk a
/// collapsed dir's children aren't in the buffer, so the file below it sits
/// near the top — reveal must leave `top_row` alone.
#[test]
fn reveal_active_does_not_scroll_when_file_visible() {
    use crate::app::window::LayoutRect;
    use crate::keymap_actions::AppAction;
    let tmp = tempfile::tempdir().unwrap();
    // A collapsed dir with 30 children sits above a root-level file. The
    // children are NOT loaded (lazy), so target.txt is at a low row.
    std::fs::create_dir(tmp.path().join("aaa")).unwrap();
    for i in 0..30 {
        std::fs::write(tmp.path().join("aaa").join(format!("f{i:02}.txt")), b"").unwrap();
    }
    std::fs::write(tmp.path().join("target.txt"), b"x").unwrap();
    let _cwd = crate::test_cwd::CwdGuard::enter(tmp.path());

    let mut app = super::super::App::new(None, false, None, None).unwrap();
    app.dispatch_action(AppAction::ToggleExplorer, 1);

    let win_id = app.tabs[app.active_tab].explorer.as_ref().unwrap().win_id;
    if let Some(Some(w)) = app.windows.get_mut(win_id) {
        w.last_rect = Some(LayoutRect::new(0, 0, 30, 24));
    }
    let target = std::env::current_dir().unwrap().join("target.txt");
    let target_row = app.tabs[app.active_tab]
        .explorer
        .as_ref()
        .unwrap()
        .tree
        .nodes
        .iter()
        .position(|n| n.path == target)
        .unwrap();
    assert!(
        target_row < 24,
        "lazy: aaa's children unloaded, so target's row ({target_row}) is on screen"
    );

    // Open target.txt from the editor window → triggers reveal_active.
    app.dispatch_action(AppAction::FocusRight, 1);
    app.dispatch_ex("edit target.txt");

    let top = app.window_scroll(win_id).0;
    assert_eq!(
        top, 0,
        "explorer must not scroll when the opened file is already visible"
    );
}

/// Activating an EMPTY directory must be a no-op — it has no fold of its
/// own, so it must NOT toggle (and collapse) the enclosing parent fold.
#[test]
fn activate_empty_dir_does_not_collapse_parent() {
    use crate::keymap_actions::AppAction;
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(tmp.path().join("parent").join("empty")).unwrap();
    std::fs::write(tmp.path().join("parent").join("file.txt"), b"").unwrap();
    let _cwd = crate::test_cwd::CwdGuard::enter(tmp.path());

    let mut app = super::super::App::new(None, false, None, None).unwrap();
    app.dispatch_action(AppAction::ToggleExplorer, 1);
    let _win_id = app.tabs[app.active_tab].explorer.as_ref().unwrap().win_id;

    let row_of = |app: &super::super::App, p: &std::path::Path| -> usize {
        app.tabs[app.active_tab]
            .explorer
            .as_ref()
            .unwrap()
            .tree
            .nodes
            .iter()
            .position(|n| n.path == p)
            .unwrap()
    };
    let fold_open_at = |app: &super::super::App, row: usize| -> bool {
        let slot = app.slots.iter().position(|s| s.is_explorer()).unwrap();
        !app.slots[slot]
            .buffer()
            .folds()
            .iter()
            .any(|f| f.start_row == row && f.closed)
    };
    let activate = |app: &mut super::super::App, row: usize| {
        app.set_explorer_window_cursor(row, 0, None);
        app.explorer_activate();
    };

    let parent = std::env::current_dir().unwrap().join("parent");
    let empty = parent.join("empty");

    // Expand `parent/` so its children (incl. the empty dir) are visible.
    let pr = row_of(&app, &parent);
    activate(&mut app, pr);
    let parent_row = row_of(&app, &parent);
    assert!(
        fold_open_at(&app, parent_row),
        "parent fold open after expand"
    );

    // Activate the EMPTY dir — must be a no-op, parent stays open.
    let er = row_of(&app, &empty);
    activate(&mut app, er);
    let parent_row2 = row_of(&app, &parent);
    assert!(
        fold_open_at(&app, parent_row2),
        "activating an empty dir must not collapse the parent fold"
    );
}

/// `:debug` toggles the global `debug_mode` flag; `:debug on` / `:debug off`
/// set it explicitly.
#[test]
fn debug_ex_command_toggles_debug_mode() {
    let mut app = super::super::App::new(None, false, None, None).unwrap();
    assert!(!app.debug_mode, "default off");
    app.dispatch_ex("debug");
    assert!(app.debug_mode, ":debug toggles on");
    app.dispatch_ex("debug");
    assert!(!app.debug_mode, ":debug toggles back off");
    app.dispatch_ex("debug on");
    assert!(app.debug_mode, ":debug on forces on");
    app.dispatch_ex("debug on");
    assert!(app.debug_mode, ":debug on is idempotent");
    app.dispatch_ex("debug off");
    assert!(!app.debug_mode, ":debug off forces off");
}

/// `o<Esc>` (open-line, no name typed) must not leave a stray blank line in
/// the tree — the no-op reconcile has to normalize the buffer back to the
/// canonical render.
#[test]
fn o_then_esc_leaves_no_blank_line() {
    use crate::app::event_loop::KeyOutcome;
    use crate::keymap_actions::AppAction;
    use hjkl_engine::VimMode;
    use ttyr::event::{
        KeyCode,
        KeyEvent,
        KeyModifiers,
    };
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("a.txt"), b"").unwrap();
    let _cwd = crate::test_cwd::CwdGuard::enter(tmp.path());

    let mut app = super::super::App::new(None, false, None, None).unwrap();
    app.dispatch_action(AppAction::ToggleExplorer, 1);
    let press = |app: &mut super::super::App, code: KeyCode| {
        let key = KeyEvent::new(code, KeyModifiers::NONE);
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
    };
    press(&mut app, KeyCode::Char('o'));
    press(&mut app, KeyCode::Esc);

    let slot = app.slots.iter().position(|s| s.is_explorer()).unwrap();
    let text = app.slots[slot].buffer().as_string();
    assert!(
        !text.split('\n').any(|l| l.trim().is_empty()),
        "o<Esc> must not leave a blank line; buffer was {text:?}"
    );
}

/// A fold toggle while the explorer is UNFOCUSED must keep its per-window
/// `window_folds` snapshot in lockstep with the buffer — otherwise the
/// unfocused-render path (which reads the snapshot) and the glyph overlay
/// (which reads the buffer) disagree and the tree renders garbled.
#[test]
fn explorer_fold_toggle_keeps_window_folds_in_sync() {
    use crate::keymap_actions::AppAction;
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir(tmp.path().join("sub")).unwrap();
    std::fs::write(tmp.path().join("sub").join("k.txt"), b"").unwrap();
    let _cwd = crate::test_cwd::CwdGuard::enter(tmp.path());

    let mut app = super::super::App::new(None, false, None, None).unwrap();
    app.dispatch_action(AppAction::ToggleExplorer, 1);
    let win_id = app.tabs[app.active_tab].explorer.as_ref().unwrap().win_id;
    // Focus away → populates window_folds[explorer] (the snapshot the
    // unfocused render path uses).
    app.dispatch_action(AppAction::FocusRight, 1);
    assert!(
        app.window_folds.contains_key(&win_id),
        "precondition: per-window fold snapshot present"
    );

    // Toggle `sub/`'s fold via the activate path (what a mouse click runs).
    let sub = std::env::current_dir().unwrap().join("sub");
    let sub_row = app.tabs[app.active_tab]
        .explorer
        .as_ref()
        .unwrap()
        .tree
        .nodes
        .iter()
        .position(|n| n.path == sub)
        .unwrap();
    app.set_explorer_window_cursor(sub_row, 0, None);
    app.explorer_activate();

    let slot = app.slots.iter().position(|s| s.is_explorer()).unwrap();
    let buf_folds = app.slots[slot].buffer().folds();
    let snap = app.window_folds.get(&win_id).cloned().unwrap();
    assert_eq!(
        snap, buf_folds,
        "window_folds snapshot must match buffer folds after a fold toggle"
    );
}

// ── Shared helpers ─────────────────────────────────────────────────────

/// Point the open explorer pane's trash at a fresh `TempDir` and return it.
/// Bind it for the whole test — dropping it deletes the trash.
///
/// Replaces `cwd.set_env("XDG_CACHE_HOME", …)` in every explorer test that
/// deletes something. The env override reached the entire process: any
/// concurrently-running test that constructed an `App` resolved
/// `$XDG_CACHE_HOME/hjkl/swap` and so created an `hjkl/` directory inside
/// whatever the overriding test had pointed the variable at. Where that was
/// the test's own explorer root, `hjkl/` appeared as a tree row, sorted
/// above the file (directories first), and `j` + `dd` deleted it instead —
/// leaving the victim on disk and failing "dd must trash". That is the
/// whole of the `ddu_restores_file` / `ddu_then_redo_retrashes` /
/// `dd_u_then_ctrl_r_retrashes` flake, reproduced deterministically by
/// pre-creating `<root>/hjkl/swap`.
///
/// The root here is a directory of its own, outside the explored tree, so
/// nothing the trash creates can ever be a row; and because it is named
/// rather than resolved, no other test can reach it and it cannot reach
/// any other test.
#[must_use]
fn isolate_trash(app: &mut super::super::App) -> tempfile::TempDir {
    let td = tempfile::tempdir().unwrap();
    app.tabs[app.active_tab]
        .explorer
        .as_mut()
        .expect("the explorer pane must be open before isolating its trash")
        .trash_root = hjkl_app::trash::TrashRoot::At(td.path().join("trash"));
    td
}

/// Returns `true` when any DIRECT CHILD (depth 1) of the explorer root has
/// the given filename. Use this instead of `buf.contains(name)` to avoid
/// false positives from nested paths (e.g. trash/ subdir containing the name).
fn has_root_child(app: &super::super::App, name: &str) -> bool {
    app.tabs[app.active_tab]
        .explorer
        .as_ref()
        .is_some_and(|ep| {
            ep.tree
                .nodes
                .iter()
                .any(|n| n.depth == 1 && n.path.file_name().is_some_and(|f| f == name))
        })
}

/// Press a key through the full event loop path (same as existing tests).
fn press(app: &mut super::super::App, code: ttyr::event::KeyCode) {
    use crate::app::event_loop::KeyOutcome;
    use hjkl_engine::VimMode;
    use ttyr::event::{
        KeyEvent,
        KeyModifiers,
    };
    let key = KeyEvent::new(code, KeyModifiers::NONE);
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

// ── Undo / redo filesystem op tests ────────────────────────────────────

/// `dd` trashes a file; `u` undoes the buffer edit → reconcile restores
/// the file from trash and the line reappears in the explorer.
#[test]
fn ddu_restores_file() {
    use crate::keymap_actions::AppAction;
    use ttyr::event::KeyCode;

    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("victim.txt"), "content").unwrap();
    let _cwd = crate::test_cwd::CwdGuard::enter(tmp.path());

    let mut app = super::super::App::new(None, false, None, None).unwrap();
    app.dispatch_action(AppAction::ToggleExplorer, 1);
    // Private trash, so the restore cannot pick up a stale entry from a
    // parallel test — and no `XDG_CACHE_HOME` override, so no parallel test
    // can create anything inside this test's explorer root.
    let _trash = isolate_trash(&mut app);

    // j → move onto victim.txt; dd → delete the line.
    press(&mut app, KeyCode::Char('j'));
    press(&mut app, KeyCode::Char('d'));
    press(&mut app, KeyCode::Char('d'));

    let on_disk_after_dd = tmp.path().join("victim.txt").exists();
    let idx = app.explorer_slot_idx().unwrap();
    let buf_after_dd = app.slots[idx].buffer().as_string();
    let root_child_after_dd = has_root_child(&app, "victim.txt");

    // u → undo the buffer deletion; reconcile should restore the file.
    press(&mut app, KeyCode::Char('u'));

    let on_disk_after_u = tmp.path().join("victim.txt").exists();
    let buf_after_u = app.slots[idx].buffer().as_string();
    let root_child_after_u = has_root_child(&app, "victim.txt");

    assert!(!on_disk_after_dd, "dd must trash victim.txt");
    assert!(
        !root_child_after_dd,
        "dd must drop victim.txt from root-level nodes; buf=<<<{buf_after_dd}>>>"
    );
    assert!(
        on_disk_after_u,
        "u must restore victim.txt from trash; buf_after_u=<<<{buf_after_u}>>>"
    );
    assert!(
        root_child_after_u,
        "u must restore victim.txt to root-level nodes; buf=<<<{buf_after_u}>>>"
    );
}

/// `dd` puts the entry in the pane's own `trash_root` and nowhere else.
///
/// Every other test in this family would pass identically if the injected
/// root were ignored and `TrashRoot::Xdg` used instead — they only assert
/// that the victim left its original path, which is true either way. This
/// one reads the destination, so it fails if the injection is a no-op, and
/// it is what makes the rest of the family's isolation a fact rather than
/// an assumption.
#[test]
fn dd_trashes_into_the_injected_root_only() {
    use crate::keymap_actions::AppAction;
    use ttyr::event::KeyCode;

    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("victim.txt"), "content").unwrap();
    let _cwd = crate::test_cwd::CwdGuard::enter(tmp.path());

    let mut app = super::super::App::new(None, false, None, None).unwrap();
    app.dispatch_action(AppAction::ToggleExplorer, 1);
    let trash = isolate_trash(&mut app);
    let root = trash.path().join("trash");

    press(&mut app, KeyCode::Char('j'));
    press(&mut app, KeyCode::Char('d'));
    press(&mut app, KeyCode::Char('d'));

    assert!(
        !tmp.path().join("victim.txt").exists(),
        "dd must trash victim.txt"
    );

    let entries: Vec<String> = std::fs::read_dir(&root)
        .unwrap_or_else(|e| panic!("injected trash root {root:?} must exist: {e}"))
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        entries.iter().any(|n| n.starts_with("victim.txt.")),
        "the trashed entry must be in the injected root {root:?}, found {entries:?}"
    );
    assert!(
        !tmp.path().join("hjkl").exists(),
        "the trash must not create anything inside the explorer root"
    );
}

/// `o` + name + `<Esc>` creates a file; `u` removes it again.
#[test]
fn create_then_undo_removes_file() {
    use crate::keymap_actions::AppAction;
    use ttyr::event::KeyCode;

    let tmp = tempfile::tempdir().unwrap();
    let _cwd = crate::test_cwd::CwdGuard::enter(tmp.path());

    let mut app = super::super::App::new(None, false, None, None).unwrap();
    app.dispatch_action(AppAction::ToggleExplorer, 1);
    let _trash = isolate_trash(&mut app);

    // o → insert line below; type "fresh.rs"; Esc → reconcile.
    press(&mut app, KeyCode::Char('o'));
    for c in "fresh.rs".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Esc);

    let on_disk_after_create = tmp.path().join("fresh.rs").exists();
    let idx = app.explorer_slot_idx().unwrap();
    let buf_after_create = app.slots[idx].buffer().as_string();
    let root_child_after_create = has_root_child(&app, "fresh.rs");

    // Creating a new file opens it in the main window (focus moves there).
    // Refocus the explorer so `u` operates on the explorer buffer.
    let ep_win = app.tabs[app.active_tab].explorer.as_ref().unwrap().win_id;
    app.set_focused_window(ep_win);
    app.sync_viewport_to_editor();

    // u → undo the insert; reconcile should trash fresh.rs.
    press(&mut app, KeyCode::Char('u'));

    let on_disk_after_u = tmp.path().join("fresh.rs").exists();
    let buf_after_u = app.slots[idx].buffer().as_string();
    let root_child_after_u = has_root_child(&app, "fresh.rs");

    assert!(
        on_disk_after_create,
        "o+type+Esc must create fresh.rs on disk"
    );
    assert!(
        root_child_after_create,
        "created file must appear in root nodes; buf=<<<{buf_after_create}>>>"
    );
    assert!(
        !on_disk_after_u,
        "u must remove fresh.rs from disk (trash it); buf_after_u=<<<{buf_after_u}>>>"
    );
    assert!(
        !root_child_after_u,
        "u must drop fresh.rs from root nodes; buf=<<<{buf_after_u}>>>"
    );
}

// ── Git-aware reconcile tests ───────────────────────────────────────────

/// `dd` on a git-tracked file: the file is gone from disk but stays in the
/// explorer list as a red (Deleted) node because it was tracked by git.
///
/// On a Windows runner the temp dir sits under an 8.3 short name
/// (`RUNNER~1`), spelled differently from git2's workdir — the case
/// `workdir_spelled_like` exists for, so this runs there too.
#[test]
fn git_repo_dd_tracked_stays_red() {
    use crate::keymap_actions::AppAction;
    use ttyr::event::KeyCode;

    // Create an isolated git repo with one committed file.
    let tmp = tempfile::tempdir().unwrap();

    // Init a git repo, create + commit a tracked file.
    let run = |args: &[&str], dir: &std::path::Path| {
        std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .output()
            .expect("git command failed")
    };
    run(&["init"], tmp.path());
    run(&["config", "user.email", "t@t.com"], tmp.path());
    run(&["config", "user.name", "T"], tmp.path());
    std::fs::write(tmp.path().join("tracked.txt"), "tracked").unwrap();
    run(&["add", "tracked.txt"], tmp.path());
    run(&["commit", "-m", "init"], tmp.path());

    let _cwd = crate::test_cwd::CwdGuard::enter(tmp.path());

    let mut app = super::super::App::new(None, false, None, None).unwrap();
    app.dispatch_action(AppAction::ToggleExplorer, 1);
    // Trash outside the explored tree — see the note in `non_git_dd_vanishes`.
    let _trash = isolate_trash(&mut app);

    // Navigate to tracked.txt and delete it (dd).
    press(&mut app, KeyCode::Char('j'));
    press(&mut app, KeyCode::Char('d'));
    press(&mut app, KeyCode::Char('d'));

    let on_disk = tmp.path().join("tracked.txt").exists();
    let idx = app.explorer_slot_idx().unwrap();
    let buf = app.slots[idx].buffer().as_string();

    // Check that the node has Deleted git status.
    let node_git = app.tabs[app.active_tab]
        .explorer
        .as_ref()
        .and_then(|ep| {
            ep.tree
                .nodes
                .iter()
                .find(|n| n.path.file_name().is_some_and(|f| f == "tracked.txt"))
        })
        .map(|n| n.git);

    assert!(!on_disk, "dd must remove tracked.txt from disk (to trash)");
    assert!(
        buf.contains("tracked.txt"),
        "tracked deleted file must remain in explorer list; buf=<<<{buf}>>>"
    );
    assert!(
        matches!(node_git, Some(Some(hjkl_app::git::ExplorerGit::Deleted))),
        "deleted tracked file node must have git status Deleted; got {node_git:?}"
    );
}

/// `dd` on a file in a non-git directory: file is gone AND gone from list.
#[test]
fn non_git_dd_vanishes() {
    use crate::keymap_actions::AppAction;
    use ttyr::event::KeyCode;

    // Temp dir that is NOT a git repo.
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("untracked.txt"), "bye").unwrap();
    let _cwd = crate::test_cwd::CwdGuard::enter(tmp.path());

    let mut app = super::super::App::new(None, false, None, None).unwrap();
    app.dispatch_action(AppAction::ToggleExplorer, 1);
    // The trash must live *outside* the explored tree: a trash root inside
    // it puts the trash's own directory in the tree, and since directories
    // sort first the `j` below would land on it instead of the file under
    // test. `isolate_trash` gives it a `TempDir` of its own.
    let _trash = isolate_trash(&mut app);

    press(&mut app, KeyCode::Char('j'));
    press(&mut app, KeyCode::Char('d'));
    press(&mut app, KeyCode::Char('d'));

    let on_disk = tmp.path().join("untracked.txt").exists();
    let idx = app.explorer_slot_idx().unwrap();
    let buf = app.slots[idx].buffer().as_string();

    assert!(!on_disk, "dd must remove untracked.txt from disk");
    assert!(
        !has_root_child(&app, "untracked.txt"),
        "non-git dd'd file must vanish from list; buf=<<<{buf}>>>"
    );
}

/// `dd` → `u` (journal undo) → file back on disk + listed normally.
/// After undo: undo_stack empty, redo_stack has one entry.
#[test]
fn dd_then_u_restores() {
    use crate::keymap_actions::AppAction;
    use ttyr::event::KeyCode;

    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("recover.txt"), "restore_me").unwrap();
    let _cwd = crate::test_cwd::CwdGuard::enter(tmp.path());

    let mut app = super::super::App::new(None, false, None, None).unwrap();
    app.dispatch_action(AppAction::ToggleExplorer, 1);
    let _trash = isolate_trash(&mut app);

    // dd
    press(&mut app, KeyCode::Char('j'));
    press(&mut app, KeyCode::Char('d'));
    press(&mut app, KeyCode::Char('d'));
    assert!(
        !tmp.path().join("recover.txt").exists(),
        "must be trashed after dd"
    );
    // undo_stack has 1 entry after dd.
    let undo_len = app.tabs[app.active_tab]
        .explorer
        .as_ref()
        .map_or(0, |ep| ep.undo_stack.len());
    assert_eq!(undo_len, 1, "undo_stack must have 1 entry after dd");

    // u → journal undo
    press(&mut app, KeyCode::Char('u'));
    let on_disk = tmp.path().join("recover.txt").exists();
    let idx = app.explorer_slot_idx().unwrap();
    let buf = app.slots[idx].buffer().as_string();
    let undo_len2 = app.tabs[app.active_tab]
        .explorer
        .as_ref()
        .map_or(1, |ep| ep.undo_stack.len());
    let redo_len = app.tabs[app.active_tab]
        .explorer
        .as_ref()
        .map_or(0, |ep| ep.redo_stack.len());

    assert!(on_disk, "u must restore recover.txt to disk");
    assert!(
        buf.contains("recover.txt"),
        "u must show recover.txt in list; buf=<<<{buf}>>>"
    );
    assert_eq!(undo_len2, 0, "undo_stack must be empty after u");
    assert_eq!(redo_len, 1, "redo_stack must have 1 entry after u");
}

/// `dd` → `u` → `<C-r>` → file trashed again.
#[test]
fn dd_u_then_ctrl_r_retrashes() {
    use crate::app::event_loop::KeyOutcome;
    use crate::keymap_actions::AppAction;
    use ttyr::event::{
        KeyCode,
        KeyEvent,
        KeyModifiers,
    };

    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("trashable.txt"), "yo").unwrap();
    let _cwd = crate::test_cwd::CwdGuard::enter(tmp.path());

    let mut app = super::super::App::new(None, false, None, None).unwrap();
    app.dispatch_action(AppAction::ToggleExplorer, 1);
    let _trash = isolate_trash(&mut app);

    press(&mut app, KeyCode::Char('j'));
    press(&mut app, KeyCode::Char('d'));
    press(&mut app, KeyCode::Char('d'));
    assert!(!tmp.path().join("trashable.txt").exists(), "dd must trash");

    press(&mut app, KeyCode::Char('u'));
    assert!(tmp.path().join("trashable.txt").exists(), "u must restore");

    // <C-r> redo
    let ctrl_r = KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL);
    let consumed = matches!(
        app.handle_keypress(ctrl_r.clone()),
        KeyOutcome::Continue | KeyOutcome::Break
    );
    if !consumed {
        hjkl_vim_tui::handle_key(app.active_editor_mut(), &ctrl_r);
    }
    app.reconcile_window_editors();
    app.maybe_reconcile_explorer();

    let on_disk = tmp.path().join("trashable.txt").exists();
    let idx = app.explorer_slot_idx().unwrap();
    let buf = app.slots[idx].buffer().as_string();

    assert!(!on_disk, "<C-r> must re-trash trashable.txt");
    assert!(
        !has_root_child(&app, "trashable.txt"),
        "<C-r> must drop trashable.txt from root nodes; buf=<<<{buf}>>>"
    );
}

/// `o` + name + `<Esc>` creates; `u` trashes the new file.
#[test]
fn create_then_u_removes() {
    use crate::keymap_actions::AppAction;
    use ttyr::event::KeyCode;

    let tmp = tempfile::tempdir().unwrap();
    let _cwd = crate::test_cwd::CwdGuard::enter(tmp.path());

    let mut app = super::super::App::new(None, false, None, None).unwrap();
    app.dispatch_action(AppAction::ToggleExplorer, 1);
    let _trash = isolate_trash(&mut app);

    press(&mut app, KeyCode::Char('o'));
    for c in "newborn.rs".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Esc);

    assert!(
        tmp.path().join("newborn.rs").exists(),
        "o+type+Esc must create the file"
    );

    // Refocus explorer after file creation opened it in the editor window.
    let ep_win = app.tabs[app.active_tab].explorer.as_ref().unwrap().win_id;
    app.set_focused_window(ep_win);
    app.sync_viewport_to_editor();

    press(&mut app, KeyCode::Char('u'));

    let on_disk = tmp.path().join("newborn.rs").exists();
    let idx = app.explorer_slot_idx().unwrap();
    let buf = app.slots[idx].buffer().as_string();

    assert!(!on_disk, "u must remove newborn.rs (trash it)");
    assert!(
        !has_root_child(&app, "newborn.rs"),
        "u must drop newborn.rs from root nodes; buf=<<<{buf}>>>"
    );
}

/// `dd` → `u` (restored) → `<C-r>` re-trashes the file.
#[test]
fn ddu_then_redo_retrashes() {
    use crate::app::event_loop::KeyOutcome;
    use crate::keymap_actions::AppAction;
    use ttyr::event::{
        KeyCode,
        KeyEvent,
        KeyModifiers,
    };

    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("victim.txt"), "data").unwrap();
    let _cwd = crate::test_cwd::CwdGuard::enter(tmp.path());

    let mut app = super::super::App::new(None, false, None, None).unwrap();
    app.dispatch_action(AppAction::ToggleExplorer, 1);
    let _trash = isolate_trash(&mut app);

    // j, dd → trash.
    press(&mut app, KeyCode::Char('j'));
    press(&mut app, KeyCode::Char('d'));
    press(&mut app, KeyCode::Char('d'));
    assert!(!tmp.path().join("victim.txt").exists(), "dd must trash");

    // u → restore.
    press(&mut app, KeyCode::Char('u'));
    assert!(tmp.path().join("victim.txt").exists(), "u must restore");

    // <C-r> → redo → re-trash.
    // Ctrl+r is handled by hjkl_vim_tui::handle_key (not handle_keypress).
    let ctrl_r = KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL);
    let consumed = matches!(
        app.handle_keypress(ctrl_r.clone()),
        KeyOutcome::Continue | KeyOutcome::Break
    );
    if !consumed {
        hjkl_vim_tui::handle_key(app.active_editor_mut(), &ctrl_r);
    }
    app.reconcile_window_editors();
    app.maybe_reconcile_explorer();

    let on_disk = tmp.path().join("victim.txt").exists();
    let idx = app.explorer_slot_idx().unwrap();
    let buf = app.slots[idx].buffer().as_string();

    assert!(!on_disk, "<C-r> must re-trash victim.txt");
    assert!(
        !has_root_child(&app, "victim.txt"),
        "<C-r> must remove victim.txt from root nodes; buf=<<<{buf}>>>"
    );
}

// ── Lazy-walk tests ─────────────────────────────────────────────────────────

/// Lazy walk: a collapsed dir's children are NOT in `nodes`; expanding adds
/// them, collapsing removes them.
#[test]
fn lazy_collapsed_dir_children_absent() {
    let root = make_tree();
    let mut tree = ExplorerTree::new(root.clone());
    let a_dir_path = tree.nodes[1].path.clone();
    assert!(!tree.is_expanded(&a_dir_path), "a_dir must start collapsed");
    let has_inner = |t: &ExplorerTree| {
        t.nodes
            .iter()
            .any(|n| n.path.file_name().is_some_and(|f| f == "inner.txt"))
    };
    assert!(
        !has_inner(&tree),
        "inner.txt must be absent while a_dir is collapsed (lazy walk)"
    );
    tree.set_expanded(&a_dir_path, true);
    tree.rebuild();
    assert!(
        has_inner(&tree),
        "inner.txt must appear once a_dir is expanded"
    );
    let _ = fs::remove_dir_all(&root);
}

/// The lazy explorer emits no folds (the node list is the visible tree).
#[test]
fn compute_folds_is_empty() {
    let root = make_tree();
    let mut tree = ExplorerTree::new(root.clone());
    assert!(tree.compute_folds().is_empty(), "no folds when collapsed");
    let a_dir_path = tree.nodes[1].path.clone();
    tree.set_expanded(&a_dir_path, true);
    tree.rebuild();
    assert!(
        tree.compute_folds().is_empty(),
        "no folds when expanded either"
    );
    let _ = fs::remove_dir_all(&root);
}

/// Scrolling the explorer must not corrupt the sidebar render (#1.12 user
/// report): after `e` motions advance the viewport `top_row`, every frame's
/// visible rows must still paint the correct buffer row, tree connector
/// glyph (`├`/`└`) and cursor block. Draws after EVERY press — the real TUI
/// redraws per keystroke, so a scroll-dependent stale offset (cached
/// overlay/conceal data read at pre-scroll rows) would garble a frame here.
#[test]
fn scrolling_keeps_explorer_rows_aligned() {
    use crate::keymap_actions::AppAction;
    use ratatui::style::Modifier;
    use ratatui::{
        Terminal,
        backend::TestBackend,
    };
    use ttyr::event::KeyCode;

    // A tree taller than the 23-row pane so `e` motions force a scroll.
    let tmp = tempfile::tempdir().unwrap();
    for d in ["aaa", "bbb", "ccc", "ddd", "eee", "fff"] {
        std::fs::create_dir_all(tmp.path().join(d)).unwrap();
        for i in 0..20 {
            std::fs::write(tmp.path().join(d).join(format!("{d}_{i:02}.rs")), "x").unwrap();
        }
    }
    for i in 0..40 {
        std::fs::write(tmp.path().join(format!("f_{i:02}.txt")), "x").unwrap();
    }
    let _cwd = crate::test_cwd::CwdGuard::enter(tmp.path());

    let mut app = super::super::App::new(Some("f_00.txt".into()), false, None, None).unwrap();
    app.dispatch_action(AppAction::ToggleExplorer, 1);
    let _trash = isolate_trash(&mut app);
    let win_id = app.tabs[app.active_tab].explorer.as_ref().unwrap().win_id;

    // Expand every top-level dir through the app's own activate path so the
    // reconcile baseline stays in sync (mutating the tree directly leaves
    // the baseline stale and `maybe_reconcile_explorer` snaps the cursor
    // back after every press).
    loop {
        let row = app.window_cursor(win_id).0;
        let is_dir = app.tabs[app.active_tab]
            .explorer
            .as_ref()
            .unwrap()
            .tree
            .nodes
            .get(row)
            .is_some_and(|n| n.is_dir);
        if !is_dir {
            break;
        }
        app.explorer_activate();
        let next = app.window_cursor(win_id).0;
        if next == row {
            break; // activate collapsed instead of expanding — bail out
        }
    }

    let backend = TestBackend::new(80, 24);
    let mut terminal = Terminal::new(backend).unwrap();
    // Two frames settle window rects/viewports and populate the
    // `ExplorerRenderCache` for the pre-scroll `dirty_gen`.
    terminal
        .draw(|f| crate::render::frame(f, &mut app))
        .unwrap();
    terminal
        .draw(|f| crate::render::frame(f, &mut app))
        .unwrap();

    let area = app.windows[win_id].as_ref().unwrap().last_rect.unwrap();
    let (top, height) = (area.y, area.h);
    assert!(
        (20..=25).contains(&height),
        "pane must be tall enough to scroll through; got {height}"
    );

    // Extract the name as the LAST contiguous run of non-space symbols in
    // the row (glyphs come first: guide/connector/icon, then the name). A
    // stale conceal would leave the `<US><id>` tail visible and extend the
    // run, so this also pins the conceal rows.
    let rendered_name = |buf: &ratatui::buffer::Buffer, y: u16| -> String {
        let mut runs: Vec<String> = Vec::new();
        let mut cur = String::new();
        for x in 0..area.w {
            let sym = buf.cell((x, top + y)).map_or(" ", |c| c.symbol());
            if sym == " " || sym.is_empty() {
                if !cur.is_empty() {
                    runs.push(std::mem::take(&mut cur));
                }
            } else {
                cur.push_str(sym);
            }
        }
        if !cur.is_empty() {
            runs.push(cur);
        }
        runs.last().cloned().unwrap_or_default()
    };
    let buf_text = app.window_editors[&win_id].buffer().as_string();
    let expected_name = |doc_row: usize| -> String {
        let line = buf_text.split('\n').nth(doc_row).unwrap_or("");
        let line = line.trim_start_matches(' ');
        let end = line.find('\u{1F}').unwrap_or(line.len());
        line[..end].to_string()
    };

    let mut presses = 0;
    let mut scrolled = false;
    for press_i in 0..400 {
        press(&mut app, KeyCode::Char('e'));
        presses += 1;
        let editor_top = app.window_editors[&win_id].host().viewport().top_row;
        if editor_top > 0 {
            scrolled = true;
        }
        terminal
            .draw(|f| crate::render::frame(f, &mut app))
            .unwrap();
        let buf = terminal.backend().buffer().clone();
        let editor_top = app.window_editors[&win_id].host().viewport().top_row;
        let buf_lines: Vec<&str> = buf_text.split('\n').collect();

        // Cursor block: the single REVERSED cell must sit on the cursor's
        // screen row (`cursor_row - top_row`) — not a pre-scroll offset.
        let cur_row = app.window_editors[&win_id].buffer().cursor().row;
        if let Some(expected_scr) = cur_row.checked_sub(editor_top)
            && expected_scr < height as usize
        {
            let rev: Vec<(u16, u16)> = {
                let mut v = Vec::new();
                for x in 0..area.w {
                    for y in 0..height {
                        if let Some(c) = buf.cell((x, top + y))
                            && c.modifier.contains(Modifier::REVERSED)
                        {
                            v.push((x, top + y));
                        }
                    }
                }
                v
            };
            assert_eq!(
                rev.len(),
                1,
                "exactly one cursor block cell after {press_i} presses \
                 (top_row={editor_top}, cursor_row={cur_row})"
            );
            assert_eq!(
                rev[0].1,
                top + expected_scr as u16,
                "cursor block must sit on the cursor row after {press_i} presses \
                 (top_row={editor_top}, cursor_row={cur_row})"
            );
        }

        for y in 0..height {
            let doc_row = editor_top + y as usize;
            let got = rendered_name(&buf, y);
            let want = expected_name(doc_row);
            assert_eq!(
                got, want,
                "row {y} shows the wrong buffer row after {press_i} presses                      (top_row={editor_top}, cursor_row={cur_row})"
            );
            // Connector glyph: `└` on the tree's last-child rows, `├` else.
            // Painted at text_x + branches.len()*2 (text_x = 1 here).
            if doc_row > 0 && doc_row < buf_lines.len() {
                let (is_last, branches) = app.tabs[app.active_tab]
                    .explorer
                    .as_ref()
                    .unwrap()
                    .tree
                    .nodes
                    .get(doc_row)
                    .map_or((false, 0), |n| (n.is_last, n.branches.len() as u16));
                let conn_col = 1 + branches * 2;
                let conn = buf.cell((conn_col, top + y)).map_or("", |c| c.symbol());
                assert_eq!(
                    conn,
                    if is_last { "└" } else { "├" },
                    "connector glyph on the wrong row after {press_i} presses                          (top_row={editor_top}, doc {doc_row})"
                );
            }
        }
        if editor_top >= 20 {
            break;
        }
    }
    assert!(
        scrolled && presses < 400,
        "the test must scroll the explorer and finish (presses={presses})"
    );
}

/// `explorer_activate` on a dir expands it (adds its children to the tree)
/// and collapses it again on a second activation (removes them).
#[test]
fn activate_dir_expands_and_collapses_tree() {
    use crate::keymap_actions::AppAction;
    use ttyr::event::KeyCode;

    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir_all(tmp.path().join("subdir")).unwrap();
    fs::write(tmp.path().join("subdir").join("child.txt"), "x").unwrap();
    let _cwd = crate::test_cwd::CwdGuard::enter(tmp.path());

    let mut app = super::super::App::new(None, false, None, None).unwrap();
    app.dispatch_action(AppAction::ToggleExplorer, 1);

    let nodes_before = app.tabs[app.active_tab]
        .explorer
        .as_ref()
        .unwrap()
        .tree
        .nodes
        .len();

    // Move to subdir (row 1) and activate → expands, child.txt joins the tree.
    press(&mut app, KeyCode::Char('j'));
    app.explorer_activate();

    let nodes_open = app.tabs[app.active_tab]
        .explorer
        .as_ref()
        .unwrap()
        .tree
        .nodes
        .len();
    assert!(
        nodes_open > nodes_before,
        "activate on a collapsed dir must add its children"
    );
    let has_child = app.tabs[app.active_tab]
        .explorer
        .as_ref()
        .unwrap()
        .tree
        .nodes
        .iter()
        .any(|n| n.path.file_name().is_some_and(|f| f == "child.txt"));
    assert!(
        has_child,
        "child.txt must be in the tree after expanding subdir"
    );

    // Activate again → collapses, child.txt drops out.
    app.explorer_activate();
    let nodes_closed = app.tabs[app.active_tab]
        .explorer
        .as_ref()
        .unwrap()
        .tree
        .nodes
        .len();
    assert_eq!(
        nodes_closed, nodes_before,
        "activate again must collapse back to the prior node count"
    );
}

/// MID-ANIMATION regression (#1.12): the explorer's animated scroll frame
/// must render exactly like a static frame at the same viewport top.
///
/// The smooth-scroll design (render/pane.rs `target_top_row`/`vp_top`, dbc142c3)
/// makes the animated top the single source of truth for text, overlays and
/// cursor during a scroll anim. A mid-flight frame at animated top A must
/// therefore be byte-identical (symbols AND styles) to a frame drawn with
/// the engine top set to A and the animation cleared — otherwise text,
/// glyph overlay or cursor block disagree by `|target - A|` rows and the
/// sidebar garbles while scrolling, which is the user's report.
#[test]
fn scrolling_animated_frame_keeps_explorer_rows_aligned() {
    use crate::app::ScrollAnim;
    use crate::keymap_actions::AppAction;
    use ratatui::style::Modifier;
    use ratatui::{
        Terminal,
        backend::TestBackend,
    };
    use std::time::{
        Duration,
        Instant,
    };
    use ttyr::event::KeyCode;

    let tmp = tempfile::tempdir().unwrap();
    for d in ["aaa", "bbb", "ccc", "ddd", "eee", "fff"] {
        std::fs::create_dir_all(tmp.path().join(d)).unwrap();
        for i in 0..20 {
            std::fs::write(tmp.path().join(d).join(format!("{d}_{i:02}.rs")), "x").unwrap();
        }
    }
    for i in 0..40 {
        std::fs::write(tmp.path().join(format!("f_{i:02}.txt")), "x").unwrap();
    }
    let _cwd = crate::test_cwd::CwdGuard::enter(tmp.path());

    let mut app = super::super::App::new(Some("f_00.txt".into()), false, None, None).unwrap();
    app.dispatch_action(AppAction::ToggleExplorer, 1);
    let _trash = isolate_trash(&mut app);
    let win_id = app.tabs[app.active_tab].explorer.as_ref().unwrap().win_id;

    // Expand every top-level dir through the app's own activate path (same
    // rationale as `scrolling_keeps_explorer_rows_aligned`).
    loop {
        let row = app.window_cursor(win_id).0;
        let is_dir = app.tabs[app.active_tab]
            .explorer
            .as_ref()
            .unwrap()
            .tree
            .nodes
            .get(row)
            .is_some_and(|n| n.is_dir);
        if !is_dir {
            break;
        }
        app.explorer_activate();
        let next = app.window_cursor(win_id).0;
        if next == row {
            break; // activate collapsed instead of expanding — bail out
        }
    }

    let backend = TestBackend::new(80, 24);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|f| crate::render::frame(f, &mut app))
        .unwrap();
    terminal
        .draw(|f| crate::render::frame(f, &mut app))
        .unwrap();

    let area = app.windows[win_id].as_ref().unwrap().last_rect.unwrap();
    let (top, height) = (area.y, area.h);
    assert!(
        (20..=25).contains(&height),
        "pane must be tall enough to scroll through; got {height}"
    );

    // Press `e` until the viewport scrolls. On the press that changes the
    // top, arm a LONG-duration animation from the pre-press top toward the
    // new top, started ~1.1s into a 10s anim (ease-out ≈ 0.3 < 0.5) so the
    // animated render top stays at the pre-press value while the engine's
    // (target) top is one row further — the frame where the old render
    // paths disagreed by the animated offset.
    let mut prev_top = 0usize;
    let mut presses = 0;
    let mut checked = false;
    for _ in 0..400 {
        press(&mut app, KeyCode::Char('e'));
        presses += 1;
        let new_top = app.window_editors[&win_id].host().viewport().top_row;
        if new_top == prev_top || checked {
            prev_top = new_top;
            continue;
        }
        checked = true;
        assert_eq!(
            new_top,
            prev_top + 1,
            "each `e` scroll must advance the top by exactly one row                  (prev={prev_top}, new={new_top})"
        );

        // ── Static frame at the animated top (anim cleared, engine top
        //    rewound to prev) ──
        app.scroll_anim = None;
        if let Some(e) = app.window_editors.get_mut(&win_id) {
            e.host_mut().viewport_mut().top_row = prev_top;
        }
        terminal
            .draw(|f| crate::render::frame(f, &mut app))
            .unwrap();
        let buf_static = terminal.backend().buffer().clone();

        // ── Animated frame: engine top at the target, anim mid-flight with
        //    animated top == prev (the misaligned case for the old code) ──
        if let Some(e) = app.window_editors.get_mut(&win_id) {
            e.host_mut().viewport_mut().top_row = new_top;
        }
        app.scroll_anim = Some(ScrollAnim {
            win_id,
            start_top: prev_top,
            target_top: new_top,
            started_at: Instant::now() - Duration::from_millis(1120),
            duration: Duration::from_secs(10),
        });
        let animated_top = app
            .scroll_anim_render_top(win_id)
            .expect("mid-flight anim must yield an animated render top");
        assert_eq!(
            animated_top, prev_top,
            "test setup: the eased frame must still be at the pre-press top                  (got {animated_top}, want {prev_top})"
        );
        terminal
            .draw(|f| crate::render::frame(f, &mut app))
            .unwrap();
        let buf_anim = terminal.backend().buffer().clone();

        // ── Assertion 1: the animated frame must be byte-identical to the
        //    static frame at the same top — text, glyphs, colors, cursor
        //    line and cursor block all agree. Any row that differs is a
        //    scroll-dependent misalignment (pre-fix: the cursor block and
        //    cursorline sat at the TARGET row while the text showed the
        //    animated rows).
        let mut diffs: Vec<(u16, u16, String, String)> = Vec::new();
        for y in 0..height {
            for x in 0..area.w {
                let a = buf_anim.cell((area.x + x, top + y));
                let s = buf_static.cell((area.x + x, top + y));
                let sa = a.map(|c| c.symbol().to_string()).unwrap_or_default();
                let ss = s.map(|c| c.symbol().to_string()).unwrap_or_default();
                let differs = sa != ss || a.map(|c| c.style()) != s.map(|c| c.style());
                if differs {
                    diffs.push((area.x + x, top + y, ss, sa));
                }
            }
        }
        assert!(
            diffs.is_empty(),
            "mid-animation frame must equal the static frame at the same                  animated top ({} cells differ, first: {diffs:?}); target top                  {new_top}, animated top {animated_top}, cursor row {}",
            diffs.len(),
            app.window_editors[&win_id].buffer().cursor().row,
        );

        // ── Assertion 2: exactly one cursor block, on the cursor's screen
        //    row at the ANIMATED top (not the target top).
        let cur_row = app.window_editors[&win_id].buffer().cursor().row;
        let rev: Vec<(u16, u16)> = {
            let mut v = Vec::new();
            for x in 0..area.w {
                for y in 0..height {
                    if let Some(c) = buf_anim.cell((area.x + x, top + y))
                        && c.modifier.contains(Modifier::REVERSED)
                    {
                        v.push((area.x + x, top + y));
                    }
                }
            }
            v
        };
        let expected_scr = cur_row
            .checked_sub(animated_top)
            .expect("cursor must be below the animated top on this frame");
        assert_eq!(
            rev.len(),
            1,
            "exactly one cursor block cell mid-animation (top_row={animated_top},                  cursor_row={cur_row})"
        );
        assert_eq!(
            rev[0].1,
            top + expected_scr as u16,
            "cursor block must sit on the cursor's row at the ANIMATED top                  (top_row={animated_top}, cursor_row={cur_row}); it sat on the                  target-top row pre-fix"
        );
        break;
    }
    assert!(
        checked && presses < 400,
        "the test must observe a scroll and finish (presses={presses}, checked={checked})"
    );
}

/// `git_map` must be maintained by `rebuild` and `retag_git` — the render
/// overlay reads it per frame instead of re-deriving it from `nodes`, so
/// this pins that it mirrors the nodes' post-rollup git state and that a
/// retag refreshes it. Driven through `retag_git` with a hand-built map:
/// the real `explorer_status_map` keys are the repo's canonicalized
/// workdir, which differs from the tempdir path on macOS (`/var` →
/// `/private/var`) and in case on Windows, so a real-repo assertion would
/// be platform-fragile for no coverage of the maintenance logic.
#[test]
fn git_map_tracks_nodes_and_refreshes_on_retag() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("a.txt"), b"x").unwrap();
    std::fs::write(tmp.path().join("b.txt"), b"x").unwrap();
    let mut tree = ExplorerTree::new(tmp.path().to_path_buf());
    // No git repo: rebuild tags nothing.
    assert!(tree.git_map.is_empty(), "no repo => no git status");

    let mut status = std::collections::HashMap::new();
    status.insert(
        tmp.path().join("a.txt"),
        hjkl_app::git::ExplorerGit::Modified,
    );
    status.insert(
        tmp.path().join("b.txt"),
        hjkl_app::git::ExplorerGit::Untracked,
    );
    tree.retag_git(&status);
    // Every mapped path must have a node carrying the same status (the
    // map is derived from the nodes' post-rollup git fields).
    for (path, git) in &tree.git_map {
        let node_git = tree
            .nodes
            .iter()
            .find(|n| &n.path == path)
            .expect("git_map path must exist as a node")
            .git;
        assert_eq!(
            Some(*git),
            node_git,
            "git_map must mirror node.git for {path:?}"
        );
    }
    assert_eq!(
        tree.git_map.get(&tmp.path().join("a.txt")),
        Some(&hjkl_app::git::ExplorerGit::Modified)
    );
    assert_eq!(
        tree.git_map.get(&tmp.path().join("b.txt")),
        Some(&hjkl_app::git::ExplorerGit::Untracked)
    );
    // A retag with an empty status (e.g. the dirty-buffer overlay
    // cleared) must refresh git_map, not leave stale entries.
    tree.retag_git(&std::collections::HashMap::new());
    assert!(
        tree.git_map.is_empty(),
        "retag with an empty status must clear git_map, got {:?}",
        tree.git_map
    );
}
