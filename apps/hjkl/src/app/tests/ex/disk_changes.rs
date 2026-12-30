//! App-level `:checktime`, fs-watch autoreload, `:DiffOrig`, and disk-change prompt tests.

use super::super::*;

// ── checktime / disk-change detection tests ────────────────────────────

/// Helper: bump mtime by writing a file then sleeping briefly so the
/// filesystem timestamp advances past the stored baseline.
#[test]
fn checktime_reloads_clean_buffer_when_disk_changed() {
    let path = std::env::temp_dir().join("hjkl_ct_reload.txt");
    std::fs::write(&path, "line1\nline2\n").unwrap();
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();
    assert_eq!(
        rope_to_lines_vec(&app.active_editor().buffer().rope()),
        vec!["line1", "line2"]
    );

    write_and_wait(&path, "new content\n");
    app.checktime_all();

    assert_eq!(
        rope_to_lines_vec(&app.active_editor().buffer().rope()),
        vec!["new content"],
        "buffer should be reloaded from disk"
    );
    assert!(!app.active_is_dirty(), "reloaded buffer must not be dirty");
    assert_eq!(app.active().disk_state, DiskState::Synced);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn checktime_marks_dirty_buffer_as_changed_on_disk_no_reload() {
    let path = std::env::temp_dir().join("hjkl_ct_dirty.txt");
    std::fs::write(&path, "original\n").unwrap();
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();

    // Dirty the buffer without touching disk.
    edit_focused(&mut app);

    write_and_wait(&path, "changed on disk\n");
    app.checktime_all();

    // Buffer must NOT have changed.
    assert_eq!(
        rope_to_lines_vec(&app.active_editor().buffer().rope()),
        vec!["+original"],
        "dirty buffer must not be reloaded"
    );
    assert_eq!(
        app.active().disk_state,
        DiskState::ChangedOnDisk,
        "disk_state must be ChangedOnDisk"
    );
    let _ = std::fs::remove_file(&path);
}

#[test]
fn checktime_with_autoreload_off_does_not_reload_clean_buffer() {
    let path = std::env::temp_dir().join("hjkl_ct_noar.txt");
    std::fs::write(&path, "original\n").unwrap();
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();

    // Disable autoreload (default is on).
    app.dispatch_ex("set noautoreload");
    assert!(!app.active_editor().settings().autoreload);

    write_and_wait(&path, "changed on disk\n");
    app.checktime_all();

    // Clean buffer but autoreload off → must NOT reload; flagged ChangedOnDisk.
    assert_eq!(
        app.active_editor()
            .buffer()
            .rope()
            .lines()
            .map(|s| s.to_string().trim_end_matches('\n').to_string())
            .collect::<Vec<_>>(),
        vec!["original"],
        "autoreload off must leave the clean buffer untouched"
    );
    assert_eq!(app.active().disk_state, DiskState::ChangedOnDisk);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn checktime_reload_preserves_cursor_column() {
    let path = std::env::temp_dir().join("hjkl_ct_curcol.txt");
    std::fs::write(&path, "abcdefgh\nsecond\n").unwrap();
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();
    // Park the cursor mid-line (row 0, col 4).
    app.active_editor_mut().jump_cursor(0, 4);

    // External change keeps row 0 long enough that col 4 is still valid.
    write_and_wait(&path, "abXXdefgh longer\nsecond\n");
    app.checktime_all();

    let (row, col) = app.active_editor().cursor();
    assert_eq!(
        (row, col),
        (0, 4),
        "reload must preserve cursor row + column"
    );
    let _ = std::fs::remove_file(&path);
}

#[test]
fn checktime_marks_deleted_when_file_removed() {
    let path = std::env::temp_dir().join("hjkl_ct_deleted.txt");
    std::fs::write(&path, "content\n").unwrap();
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();

    std::fs::remove_file(&path).unwrap();
    app.checktime_all();

    assert_eq!(app.active().disk_state, DiskState::DeletedOnDisk);
    // View content preserved.
    assert_eq!(
        rope_to_lines_vec(&app.active_editor().buffer().rope()),
        vec!["content"]
    );
}

#[test]
fn checktime_recovers_after_file_recreated() {
    let path = std::env::temp_dir().join("hjkl_ct_recover.txt");
    std::fs::write(&path, "v1\n").unwrap();
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();

    // Delete → marks DeletedOnDisk.
    std::fs::remove_file(&path).unwrap();
    app.checktime_all();
    assert_eq!(app.active().disk_state, DiskState::DeletedOnDisk);

    // Recreate with new content — next checktime should reload (not dirty).
    write_and_wait(&path, "v2\n");
    app.checktime_all();

    assert_eq!(
        rope_to_lines_vec(&app.active_editor().buffer().rope()),
        vec!["v2"],
        "recreated file should be reloaded"
    );
    assert_eq!(app.active().disk_state, DiskState::Synced);
    let _ = std::fs::remove_file(&path);
}

// ── Event-driven autoreload (fs-watch, #242) ───────────────────────────────
//
// These drive `apply_fs_events` directly (the reconcile half of the watcher),
// so they need no live notify thread and stay hermetic. The watcher wiring
// (filter set, drain) is exercised end-to-end by the PTY test in
// tests/pty_harness/autoreload.rs.

/// Read a slot's lines with trailing newlines stripped.
fn fsw_lines(app: &App, idx: usize) -> Vec<String> {
    app.slots[idx]
        .buffer()
        .rope()
        .lines()
        .map(|s| s.to_string().trim_end_matches('\n').to_string())
        .collect()
}

/// A `Modified` event on a clean+autoreload buffer reloads it in place and
/// reports the reload via the return value.
#[test]
fn fs_event_modified_reloads_clean_buffer() {
    let path = std::env::temp_dir().join("hjkl_fsw_modify.txt");
    std::fs::write(&path, "old\n").unwrap();
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();

    write_and_wait(&path, "fresh\n");
    let reloaded = app.apply_fs_events(vec![hjkl_fs_watch::FsEvent::Modified(path.clone())]);

    assert!(reloaded, "a clean buffer must report a reload");
    assert_eq!(fsw_lines(&app, app.focused_slot_idx()), vec!["fresh"]);
    assert!(!app.active_is_dirty());
    assert_eq!(app.active().disk_state, DiskState::Synced);
    let _ = std::fs::remove_file(&path);
}

/// A `Rescan` event (the watcher dropped events under load and can't say which
/// files changed) re-checks every open slot, so a clean+autoreload buffer whose
/// file changed on disk is still reloaded even though no path was reported.
#[test]
fn fs_event_rescan_reloads_clean_buffer() {
    let path = std::env::temp_dir().join(format!("hjkl_fsw_rescan_{}.txt", std::process::id()));
    std::fs::write(&path, "old\n").unwrap();
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();

    write_and_wait(&path, "fresh\n");
    let reloaded = app.apply_fs_events(vec![hjkl_fs_watch::FsEvent::Rescan]);

    assert!(
        reloaded,
        "Rescan must re-check open slots and reload the changed file"
    );
    assert_eq!(fsw_lines(&app, app.focused_slot_idx()), vec!["fresh"]);
    assert!(!app.active_is_dirty());
    let _ = std::fs::remove_file(&path);
}

/// A dirty, focused buffer is never clobbered by a watch event — content
/// preserved, flagged ChangedOnDisk, and the interactive keep/reload/diff
/// prompt (#241) is raised (repaint requested).
#[test]
fn fs_event_dirty_buffer_raises_prompt_no_reload() {
    let path = std::env::temp_dir().join("hjkl_fsw_dirty.txt");
    std::fs::write(&path, "original\n").unwrap();
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();
    edit_focused(&mut app);

    write_and_wait(&path, "external\n");
    let needs_repaint = app.apply_fs_events(vec![hjkl_fs_watch::FsEvent::Modified(path.clone())]);

    assert!(needs_repaint, "raising the prompt must request a repaint");
    assert!(
        app.pending_disk_change.is_some(),
        "focused dirty buffer must raise the keep/reload/diff prompt"
    );
    assert_eq!(fsw_lines(&app, app.focused_slot_idx()), vec!["+original"]);
    assert_eq!(app.active().disk_state, DiskState::ChangedOnDisk);
    let _ = std::fs::remove_file(&path);
}

/// `:set noautoreload` makes a watch event flag the change without reloading.
#[test]
fn fs_event_autoreload_off_no_reload() {
    let path = std::env::temp_dir().join("hjkl_fsw_noar.txt");
    std::fs::write(&path, "original\n").unwrap();
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();
    app.dispatch_ex("set noautoreload");

    write_and_wait(&path, "external\n");
    let reloaded = app.apply_fs_events(vec![hjkl_fs_watch::FsEvent::Modified(path.clone())]);

    assert!(!reloaded);
    assert_eq!(fsw_lines(&app, app.focused_slot_idx()), vec!["original"]);
    assert_eq!(app.active().disk_state, DiskState::ChangedOnDisk);
    let _ = std::fs::remove_file(&path);
}

/// A `Removed` event flags the buffer DeletedOnDisk without dropping content.
#[test]
fn fs_event_removed_flags_deleted() {
    let path = std::env::temp_dir().join("hjkl_fsw_removed.txt");
    std::fs::write(&path, "content\n").unwrap();
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();

    std::fs::remove_file(&path).unwrap();
    let reloaded = app.apply_fs_events(vec![hjkl_fs_watch::FsEvent::Removed(path)]);

    assert!(!reloaded);
    assert_eq!(app.active().disk_state, DiskState::DeletedOnDisk);
    assert_eq!(fsw_lines(&app, app.focused_slot_idx()), vec!["content"]);
}

/// An event for a path no buffer has open is a no-op.
#[test]
fn fs_event_unrelated_path_is_noop() {
    let path = std::env::temp_dir().join("hjkl_fsw_open.txt");
    std::fs::write(&path, "open\n").unwrap();
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();

    let other = std::env::temp_dir().join("hjkl_fsw_unrelated.txt");
    std::fs::write(&other, "noise\n").unwrap();
    let reloaded = app.apply_fs_events(vec![hjkl_fs_watch::FsEvent::Modified(other.clone())]);

    assert!(!reloaded, "event for an unopened path must do nothing");
    assert_eq!(fsw_lines(&app, app.focused_slot_idx()), vec!["open"]);
    assert_eq!(app.active().disk_state, DiskState::Synced);
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(&other);
}

/// A `Renamed { to }` whose destination is an open buffer reloads that buffer
/// (the `to` end is matched, not just `from`).
#[test]
fn fs_event_rename_to_open_path_reloads() {
    let path = std::env::temp_dir().join("hjkl_fsw_rename_to.txt");
    std::fs::write(&path, "old\n").unwrap();
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();

    write_and_wait(&path, "renamed-in\n");
    let from = std::env::temp_dir().join("hjkl_fsw_rename_from.txt");
    let reloaded = app.apply_fs_events(vec![hjkl_fs_watch::FsEvent::Renamed {
        from,
        to: path.clone(),
    }]);

    assert!(reloaded);
    assert_eq!(fsw_lines(&app, app.focused_slot_idx()), vec!["renamed-in"]);
    let _ = std::fs::remove_file(&path);
}

/// Two `Modified` events for the same file in one batch reload exactly once
/// (canonicalized + deduped), emitting a single reload notice.
#[test]
fn fs_event_duplicate_events_reload_once() {
    let path = std::env::temp_dir().join("hjkl_fsw_dedup.txt");
    std::fs::write(&path, "old\n").unwrap();
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();

    write_and_wait(&path, "deduped\n");
    let reloaded = app.apply_fs_events(vec![
        hjkl_fs_watch::FsEvent::Modified(path.clone()),
        hjkl_fs_watch::FsEvent::Modified(path.clone()),
    ]);

    assert!(reloaded);
    assert_eq!(fsw_lines(&app, app.focused_slot_idx()), vec!["deduped"]);
    let reload_notices = app
        .bus
        .history()
        .filter(|h| h.display_body().contains("reloaded from disk"))
        .count();
    assert_eq!(reload_notices, 1, "duplicate events must reload only once");
    let _ = std::fs::remove_file(&path);
}

/// Reloading from a watch event preserves the cursor row + column.
#[test]
fn fs_event_reload_preserves_cursor_column() {
    let path = std::env::temp_dir().join("hjkl_fsw_cursor.txt");
    std::fs::write(&path, "abcdefgh\nsecond\n").unwrap();
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();
    app.active_editor_mut().jump_cursor(0, 4);

    write_and_wait(&path, "abXXdefgh longer\nsecond\n");
    app.apply_fs_events(vec![hjkl_fs_watch::FsEvent::Modified(path.clone())]);

    assert_eq!(app.active_editor().cursor(), (0, 4));
    let _ = std::fs::remove_file(&path);
}

/// With two files open, an event for one reloads only that slot.
#[test]
fn fs_event_only_matching_slot_reloads() {
    let a = std::env::temp_dir().join("hjkl_fsw_multi_a.txt");
    let b = std::env::temp_dir().join("hjkl_fsw_multi_b.txt");
    std::fs::write(&a, "a-old\n").unwrap();
    std::fs::write(&b, "b-old\n").unwrap();
    let mut app = App::new(Some(a.clone()), false, None, None).unwrap();
    let b_idx = app.open_new_slot(b.clone()).unwrap();
    let a_idx = app.focused_slot_idx();

    write_and_wait(&a, "a-new\n");
    write_and_wait(&b, "b-new\n");
    // Only `a` changed as far as the watcher reports.
    let reloaded = app.apply_fs_events(vec![hjkl_fs_watch::FsEvent::Modified(a.clone())]);

    assert!(reloaded);
    assert_eq!(fsw_lines(&app, a_idx), vec!["a-new"], "a reloads");
    assert_eq!(
        fsw_lines(&app, b_idx),
        vec!["b-old"],
        "b must be untouched (no event for it)"
    );
    let _ = std::fs::remove_file(&a);
    let _ = std::fs::remove_file(&b);
}

/// An empty event batch is a no-op.
#[test]
fn fs_event_empty_batch_is_noop() {
    let mut app = App::new(None, false, None, None).unwrap();
    assert!(!app.apply_fs_events(Vec::new()));
}

/// The watched-set sync helper is a safe no-op when fs-watch isn't enabled
/// (the default in tests / `App::new`).
#[test]
fn fs_watch_helpers_noop_without_watcher() {
    let mut app = App::new(None, false, None, None).unwrap();
    // Must not panic; fs_watch is None.
    app.fs_watch_sync();
}

/// Idle fs-watch drains do not reconcile unchanged slot topology.
#[test]
fn fs_watch_idle_drains_do_not_reconcile() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("idle.txt");
    std::fs::write(&path, "idle\n").unwrap();
    let mut app = App::new(Some(path), false, None, None).unwrap();
    app.enable_fs_watch();
    let sync_count = app.fs_watch_sync_count();

    for _ in 0..3 {
        assert!(!app.drain_fs_watch_events());
    }

    assert_eq!(app.fs_watch_sync_count(), sync_count);
}

/// Open, close, and rename topology changes update watched files and directories.
#[test]
fn fs_watch_topology_changes_update_watched_files_and_directories() {
    let dir = tempfile::tempdir().unwrap();
    let a_dir = dir.path().join("a");
    let b_dir = dir.path().join("b");
    let c_dir = dir.path().join("c");
    std::fs::create_dir_all(&a_dir).unwrap();
    std::fs::create_dir_all(&b_dir).unwrap();
    std::fs::create_dir_all(&c_dir).unwrap();
    let a = a_dir.join("a.txt");
    let b = b_dir.join("b.txt");
    let c = c_dir.join("c.txt");
    std::fs::write(&a, "a\n").unwrap();
    std::fs::write(&b, "b\n").unwrap();
    let mut app = App::new(Some(a.clone()), false, None, None).unwrap();
    app.enable_fs_watch();
    let b_idx = app.open_new_slot(b.clone()).unwrap();
    let (a, b) = (canon_for_match(&a), canon_for_match(&b));

    let watched = app.fs_watch_watched_files();
    let dirs = app.fs_watch_watched_dirs();
    assert!(watched.contains(&a));
    assert!(watched.contains(&b));
    assert!(dirs.contains(a.parent().unwrap()));
    assert!(dirs.contains(b.parent().unwrap()));

    std::fs::rename(&a, &c).unwrap();
    app.active_mut().filename = Some(c.clone());
    assert!(!app.drain_fs_watch_events());
    let c = canon_for_match(&c);
    let watched = app.fs_watch_watched_files();
    let dirs = app.fs_watch_watched_dirs();
    assert!(!watched.contains(&a));
    assert!(watched.contains(&b));
    assert!(watched.contains(&c));
    assert!(!dirs.contains(a.parent().unwrap()));
    assert!(dirs.contains(c.parent().unwrap()));

    app.switch_to(b_idx);
    app.buffer_delete(true);
    let watched = app.fs_watch_watched_files();
    let dirs = app.fs_watch_watched_dirs();
    assert_eq!(watched.len(), 1);
    assert!(watched.contains(&c));
    assert_eq!(dirs.len(), 1);
    assert!(dirs.contains(c.parent().unwrap()));
}

/// Changing cwd through `:cd` re-resolves relative filenames without a slot
/// mutation, so fs-watch must refresh its filter and parent-directory watches.
#[test]
fn fs_watch_cd_reresolves_relative_slot_filename() {
    let root = tempfile::tempdir().unwrap();
    let old_cwd = root.path().join("old");
    let new_cwd = root.path().join("new");
    std::fs::create_dir_all(&old_cwd).unwrap();
    std::fs::create_dir_all(&new_cwd).unwrap();
    let old_file = old_cwd.join("relative.txt");
    let new_file = new_cwd.join("relative.txt");
    std::fs::write(&old_file, "old\n").unwrap();
    std::fs::write(&new_file, "new\n").unwrap();
    let (old_file, new_file) = (canon_for_match(&old_file), canon_for_match(&new_file));
    let old_dir = old_file.parent().unwrap().to_path_buf();
    let new_dir = new_file.parent().unwrap().to_path_buf();
    let _cwd = crate::test_cwd::CwdGuard::enter(&old_cwd);

    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("file relative.txt");
    app.enable_fs_watch();
    assert!(app.fs_watch_watched_files().contains(&old_file));
    assert!(app.fs_watch_watched_dirs().contains(&old_dir));

    app.dispatch_ex(&format!("cd {}", new_cwd.display()));

    let watched = app.fs_watch_watched_files();
    let dirs = app.fs_watch_watched_dirs();
    assert!(watched.contains(&new_file));
    assert!(!watched.contains(&old_file));
    assert!(dirs.contains(&new_dir));
    assert!(!dirs.contains(&old_dir));
}

/// A `Removed` event flags DeletedOnDisk; a later `Created` event for a
/// recreated file reloads the new content (the delete→reappear branch reached
/// over the event channel, not just via `:checktime`).
#[test]
fn fs_event_recreate_after_delete_reloads() {
    let path = std::env::temp_dir().join("hjkl_fsw_recreate.txt");
    std::fs::write(&path, "v1\n").unwrap();
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();

    std::fs::remove_file(&path).unwrap();
    let r1 = app.apply_fs_events(vec![hjkl_fs_watch::FsEvent::Removed(path.clone())]);
    assert!(!r1);
    assert_eq!(app.active().disk_state, DiskState::DeletedOnDisk);

    write_and_wait(&path, "v2-recreated\n");
    let r2 = app.apply_fs_events(vec![hjkl_fs_watch::FsEvent::Created(path.clone())]);

    assert!(r2, "recreated file must reload");
    assert_eq!(
        fsw_lines(&app, app.focused_slot_idx()),
        vec!["v2-recreated"]
    );
    assert_eq!(app.active().disk_state, DiskState::Synced);
    let _ = std::fs::remove_file(&path);
}

/// A `Renamed` whose neither end is an open buffer is a no-op.
#[test]
fn fs_event_rename_unrelated_is_noop() {
    let path = std::env::temp_dir().join("hjkl_fsw_rename_noop_open.txt");
    std::fs::write(&path, "open\n").unwrap();
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();

    let from = std::env::temp_dir().join("hjkl_fsw_rn_from.txt");
    let to = std::env::temp_dir().join("hjkl_fsw_rn_to.txt");
    let reloaded = app.apply_fs_events(vec![hjkl_fs_watch::FsEvent::Renamed { from, to }]);

    assert!(!reloaded);
    assert_eq!(fsw_lines(&app, app.focused_slot_idx()), vec!["open"]);
    assert_eq!(app.active().disk_state, DiskState::Synced);
    let _ = std::fs::remove_file(&path);
}

/// A mixed batch (events for an open file + unrelated files) reloads only the
/// open file and ignores the rest.
#[test]
fn fs_event_mixed_batch_reloads_only_open() {
    let open = std::env::temp_dir().join("hjkl_fsw_mixed_open.txt");
    std::fs::write(&open, "old\n").unwrap();
    let mut app = App::new(Some(open.clone()), false, None, None).unwrap();

    write_and_wait(&open, "mixed-new\n");
    let noise_a = std::env::temp_dir().join("hjkl_fsw_mixed_noise_a.txt");
    let noise_b = std::env::temp_dir().join("hjkl_fsw_mixed_noise_b.txt");
    let reloaded = app.apply_fs_events(vec![
        hjkl_fs_watch::FsEvent::Created(noise_a),
        hjkl_fs_watch::FsEvent::Modified(open.clone()),
        hjkl_fs_watch::FsEvent::Removed(noise_b),
    ]);

    assert!(reloaded);
    assert_eq!(fsw_lines(&app, app.focused_slot_idx()), vec!["mixed-new"]);
    let _ = std::fs::remove_file(&open);
}

// ── :DiffOrig (#208) ──────────────────────────────────────────────────────

#[test]
fn diff_orig_opens_readonly_diff_split_with_hunks() {
    let path = std::env::temp_dir().join("hjkl_diff_orig_hunks.txt");
    std::fs::write(&path, "alpha\nbeta\ngamma\n").unwrap();
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();
    let original_win = app.focused_window();

    // Edit the buffer in memory only (do not save).
    seed_buffer(&mut app, "alpha\nBETA\ngamma\n");
    edit_focused(&mut app);

    app.dispatch_ex("DiffOrig");

    // A new split opened and is focused.
    assert_eq!(
        app.windows.iter().filter(|w| w.is_some()).count(),
        2,
        "expected 2 open windows after :DiffOrig"
    );
    let new_win = app.focused_window();
    assert_ne!(new_win, original_win, ":DiffOrig must focus the new split");

    let new_slot = app.windows[new_win].as_ref().unwrap().slot;
    let slot = &app.slots[new_slot];
    assert!(
        slot.filename.is_none(),
        "diff buffer must be an unnamed scratch slot"
    );
    assert_eq!(
        slot.settings().filetype,
        "diff",
        "diff buffer filetype must be `diff`"
    );
    assert!(!slot.is_modifiable(), "diff buffer must be read-only");

    let content = slot.buffer().rope().to_string();
    assert!(
        content.contains("@@"),
        "diff must contain a hunk header: {content}"
    );
    assert!(
        content.contains("-beta"),
        "diff must show removed line: {content}"
    );
    assert!(
        content.contains("+BETA"),
        "diff must show added line: {content}"
    );

    let _ = std::fs::remove_file(&path);
}

#[test]
fn diff_orig_no_changes_shows_no_difference_message() {
    let path = std::env::temp_dir().join("hjkl_diff_orig_clean.txt");
    std::fs::write(&path, "same\ncontent\n").unwrap();
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();

    // View matches disk exactly.
    app.dispatch_ex("DiffOrig");

    let new_win = app.focused_window();
    let new_slot = app.windows[new_win].as_ref().unwrap().slot;
    let content = app.slots[new_slot].buffer().rope().to_string();
    assert!(
        content.contains("no differences"),
        "clean buffer must report no differences: {content}"
    );
    assert!(
        !content.contains("@@"),
        "clean buffer must not produce a hunk: {content}"
    );

    let _ = std::fs::remove_file(&path);
}

#[test]
fn diff_orig_without_filename_errors_and_opens_no_split() {
    let mut app = App::new(None, false, None, None).unwrap();
    let before = app.windows.iter().filter(|w| w.is_some()).count();

    app.dispatch_ex("DiffOrig");

    let msg = app.bus.last_body_or_empty().to_string();
    assert!(msg.contains("E32"), "expected E32 no-file-name, got: {msg}");
    assert_eq!(
        app.windows.iter().filter(|w| w.is_some()).count(),
        before,
        ":DiffOrig on an unnamed buffer must not open a split"
    );
}

#[test]
fn diff_orig_file_deleted_on_disk_shows_all_additions() {
    let path = std::env::temp_dir().join("hjkl_diff_orig_deleted.txt");
    std::fs::write(&path, "placeholder\n").unwrap();
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();

    // View has content, but the file vanishes from disk (old side empty).
    seed_buffer(&mut app, "line one\nline two\n");
    edit_focused(&mut app);
    std::fs::remove_file(&path).unwrap();

    app.dispatch_ex("DiffOrig");

    let new_win = app.focused_window();
    let new_slot = app.windows[new_win].as_ref().unwrap().slot;
    let content = app.slots[new_slot].buffer().rope().to_string();
    assert!(
        content.contains("+line one"),
        "expected added line: {content}"
    );
    assert!(
        content.contains("+line two"),
        "expected added line: {content}"
    );
    assert!(
        !content.contains("no differences"),
        "deleted-on-disk buffer must produce a real diff: {content}"
    );
}

#[test]
fn diff_orig_leaves_original_buffer_untouched() {
    let path = std::env::temp_dir().join("hjkl_diff_orig_untouched.txt");
    std::fs::write(&path, "disk\n").unwrap();
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();
    let original_win = app.focused_window();
    let original_slot = app.windows[original_win].as_ref().unwrap().slot;

    seed_buffer(&mut app, "edited\n");
    edit_focused(&mut app);

    app.dispatch_ex("DiffOrig");

    // The source buffer keeps its (still-unsaved) content and stays modifiable.
    let src = &app.slots[original_slot];
    assert_eq!(
        src.buffer().rope().to_string(),
        "edited\n",
        "source buffer content must be unchanged by :DiffOrig"
    );
    assert!(src.is_modifiable(), "source buffer must remain modifiable");
    assert_eq!(
        src.filename.as_deref(),
        Some(path.as_path()),
        "source buffer must keep its filename"
    );

    let _ = std::fs::remove_file(&path);
}

// ── Dirty-buffer disk-change prompt (#241) ────────────────────────────────

/// Set up a focused, dirty buffer whose file then changes on disk, and drive
/// the fs-watch path so the keep/reload/diff prompt is raised. Returns the app
/// and the file path (caller removes it).
fn raise_disk_change_prompt(tag: &str) -> (App, std::path::PathBuf) {
    let path = std::env::temp_dir().join(format!("hjkl_dc_{tag}.txt"));
    std::fs::write(&path, "disk one\n").unwrap();
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();
    seed_buffer(&mut app, "buffer edit\n");
    edit_focused(&mut app);

    write_and_wait(&path, "disk changed\n");
    let repaint = app.apply_fs_events(vec![hjkl_fs_watch::FsEvent::Modified(path.clone())]);
    assert!(repaint, "raising the prompt must request a repaint");
    assert!(
        app.pending_disk_change.is_some(),
        "dirty focused buffer must raise the disk-change prompt"
    );
    (app, path)
}

#[test]
fn disk_change_prompt_raised_and_buffer_intact() {
    let (app, path) = raise_disk_change_prompt("raise");
    // View content untouched while the prompt is up.
    assert_eq!(
        app.active_editor().buffer().rope().to_string(),
        "buffer edit\n"
    );
    let _ = std::fs::remove_file(&path);
}

#[test]
fn disk_change_prompt_keep_preserves_buffer() {
    let (mut app, path) = raise_disk_change_prompt("keep");
    app.handle_disk_change_key(key(KeyCode::Char('k')));

    assert!(
        app.pending_disk_change.is_none(),
        "keep dismisses the prompt"
    );
    let content = app.active_editor().buffer().rope().to_string();
    assert!(
        content.contains("buffer edit"),
        "keep must preserve buffer: {content}"
    );
    // Still flagged changed so the :w guard stays armed.
    assert_eq!(app.active().disk_state, DiskState::ChangedOnDisk);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn disk_change_prompt_reload_discards_changes() {
    let (mut app, path) = raise_disk_change_prompt("reload");
    app.handle_disk_change_key(key(KeyCode::Char('r')));

    assert!(
        app.pending_disk_change.is_none(),
        "reload dismisses the prompt"
    );
    let content = app.active_editor().buffer().rope().to_string();
    assert!(
        content.contains("disk changed"),
        "reload must load disk content: {content}"
    );
    assert!(
        !content.contains("buffer edit"),
        "reload must discard buffer edits: {content}"
    );
    assert!(!app.active_is_dirty(), "reloaded buffer must be clean");
    assert_eq!(app.active().disk_state, DiskState::Synced);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn disk_change_prompt_diff_opens_readonly_split() {
    let (mut app, path) = raise_disk_change_prompt("diff");
    let before = app.windows.iter().filter(|w| w.is_some()).count();
    app.handle_disk_change_key(key(KeyCode::Char('d')));

    assert!(
        app.pending_disk_change.is_none(),
        "diff dismisses the prompt"
    );
    assert_eq!(
        app.windows.iter().filter(|w| w.is_some()).count(),
        before + 1,
        "diff must open a new split"
    );
    let win = app.focused_window();
    let slot = app.windows[win].as_ref().unwrap().slot;
    assert_eq!(app.slots[slot].settings().filetype, "diff");
    assert!(!app.slots[slot].is_modifiable());
    let _ = std::fs::remove_file(&path);
}

#[test]
fn disk_change_prompt_esc_keeps_buffer() {
    let (mut app, path) = raise_disk_change_prompt("esc");
    app.handle_disk_change_key(key(KeyCode::Esc));
    assert!(
        app.pending_disk_change.is_none(),
        "Esc dismisses the prompt"
    );
    assert!(
        app.active_editor()
            .buffer()
            .rope()
            .to_string()
            .contains("buffer edit"),
        "Esc must keep the buffer"
    );
    let _ = std::fs::remove_file(&path);
}

#[test]
fn disk_change_no_prompt_for_background_dirty_slot() {
    // Two files: `a` is edited+dirty, then we focus `b`. A disk change to the
    // background `a` must only warn (no interactive prompt — you can't answer
    // it for an unfocused buffer).
    let a = std::env::temp_dir().join("hjkl_dc_bg_a.txt");
    let b = std::env::temp_dir().join("hjkl_dc_bg_b.txt");
    std::fs::write(&a, "a one\n").unwrap();
    std::fs::write(&b, "b one\n").unwrap();
    let mut app = App::new(Some(a.clone()), false, None, None).unwrap();
    seed_buffer(&mut app, "a edited\n");
    edit_focused(&mut app);
    // Open + focus b.
    app.dispatch_ex(&format!("e {}", b.display()));
    assert_ne!(
        app.active().filename.as_deref(),
        Some(a.as_path()),
        "b must be focused"
    );

    write_and_wait(&a, "a changed\n");
    app.apply_fs_events(vec![hjkl_fs_watch::FsEvent::Modified(a.clone())]);

    assert!(
        app.pending_disk_change.is_none(),
        "a background dirty slot must not raise the interactive prompt"
    );
    let _ = std::fs::remove_file(&a);
    let _ = std::fs::remove_file(&b);
}

// ── Non-interactive disk changes ─────────────────────────────────────────────

/// In a non-interactive session (`--nvim-api`) a disk change to a dirty focused
/// buffer cannot prompt: the buffer stays unchanged and a warning is pushed
/// instead of raising `pending_disk_change`.
#[test]
fn non_interactive_checktime_warns_instead_of_prompting_for_a_dirty_buffer() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nonint_disk_change.txt");
    std::fs::write(&path, "disk one\n").unwrap();
    let mut app = App::new_non_interactive(Some(path.clone())).unwrap();
    assert!(app.non_interactive, "precondition: non-interactive app");
    seed_buffer(&mut app, "buffer edit\n");
    edit_focused(&mut app);

    write_and_wait(&path, "disk changed\n");
    let outcome = app.dispatch_ex_from("checktime", Origin::Rpc);

    assert_eq!(outcome.error, None, "a warning is not an error");
    assert!(
        app.pending_disk_change.is_none(),
        "a non-interactive session must not queue an unanswerable prompt"
    );
    assert_eq!(
        app.active_editor().buffer().as_string(),
        "buffer edit\n",
        "the buffer must be left unchanged"
    );
    assert_eq!(app.active().disk_state, DiskState::ChangedOnDisk);
    assert!(
        outcome.messages.iter().any(|m| {
            m.severity == hjkl_holler::Severity::Warn
                && m.text.contains("changed on disk")
                && m.text.contains("use :e! to reload")
        }),
        "a warning must name the non-interactive disk change; got {:?}",
        outcome.messages
    );
}

/// The fs-watch path shares `checktime_slot`, so a non-interactive session
/// warns there too instead of raising the unanswerable prompt.
#[test]
fn non_interactive_fs_event_warns_instead_of_prompting_for_a_dirty_buffer() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nonint_fs_change.txt");
    std::fs::write(&path, "disk one\n").unwrap();
    let mut app = App::new_non_interactive(Some(path.clone())).unwrap();
    seed_buffer(&mut app, "buffer edit\n");
    edit_focused(&mut app);

    write_and_wait(&path, "disk changed\n");
    let needs_repaint = app.apply_fs_events(vec![hjkl_fs_watch::FsEvent::Modified(path.clone())]);

    assert!(!needs_repaint, "no prompt was raised, so no repaint is due");
    assert!(
        app.pending_disk_change.is_none(),
        "a non-interactive session must not queue an unanswerable prompt"
    );
    assert_eq!(
        app.active_editor().buffer().as_string(),
        "buffer edit\n",
        "the buffer must be left unchanged"
    );
    assert_eq!(app.active().disk_state, DiskState::ChangedOnDisk);
    assert!(
        app.bus.history().any(|h| {
            h.severity == hjkl_holler::Severity::Warn
                && h.body.contains("changed on disk")
                && h.body.contains("use :e! to reload")
        }),
        "a warning must name the non-interactive disk change; got {:?}",
        app.bus
            .history()
            .map(|h| (h.severity, h.body.as_str()))
            .collect::<Vec<_>>()
    );
}
