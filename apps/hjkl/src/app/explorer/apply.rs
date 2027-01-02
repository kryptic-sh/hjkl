//! Carrying out reconcile's ops on disk, with the journal that undo replays.

use std::collections::HashSet;
use std::path::{
    Path,
    PathBuf,
};

use super::fs_steps::{
    create_empty_file,
    create_new_dir,
    destination_exists,
    is_case_change,
    is_real_dir,
    move_back,
    move_no_replace,
    trash_entry,
};
use super::reconcile::FsOp;

// ── Applied-op journal ────────────────────────────────────────────────────────

/// A concrete action that was carried out by [`apply_ops`].
///
/// Carries enough information to reverse the action (undo) and, from the
/// undo side, to re-apply it (redo).  The undo / redo path is implemented by
/// [`revert_ops`].
#[derive(Debug, Clone)]
pub enum AppliedOp {
    /// A new file or directory was created at `path`.
    /// Reverse: trash it.
    Created(PathBuf),
    /// A directory was made on the way to another step's destination.
    /// Reverse: remove it, if it is empty.
    MadeDir(PathBuf),
    /// A file or directory at `original` was moved to the trash at `dest`.
    /// Reverse: move `dest` back to `original`.
    Trashed { original: PathBuf, dest: PathBuf },
    /// A file or directory was renamed / moved from `from` to `to`.
    /// Reverse: rename `to` back to `from`.
    Renamed { from: PathBuf, to: PathBuf },
    /// A trashed entry at `from_trash` was restored to `to` (the
    /// trash-restore branch of CreateFile).
    /// Reverse: trash `to` again.
    Restored { from_trash: PathBuf, to: PathBuf },
}

// ── Filesystem application ────────────────────────────────────────────────────

/// Move whatever is at `src` to `dst`, through the disk-I/O seam
/// ([`hjkl_fs::move_atomic`]: `rename`, and across a filesystem boundary a
/// staged copy-then-delete).
///
/// This replaces the explorer's own pair of movers — `move_file` / `move_dir`,
/// picked at each call site from `from.is_dir()`, with a hand-rolled recursive
/// copy behind `move_dir`'s `CrossesDevices` arm. Every difference bites on
/// that fallback: the path that runs when the entry being moved and the trash
/// under `$XDG_CACHE_HOME` (or the destination of a rename) sit on different
/// filesystems.
///
/// - The fallback copy is **staged** beside its destination and swapped in only
///   once it is complete, so a move that dies partway leaves the destination
///   exactly as it was. The old walk copied in place, so a failure left a
///   half-populated directory that reads as a finished one.
/// - A **fifo, socket or device node** anywhere in the tree is an error rather
///   than a hang. The old walk classified with `symlink_metadata` but had only
///   three branches: anything that was not a symlink or a directory went to
///   `std::fs::copy`, which blocks forever on a fifo waiting for a writer — the
///   editor wedged with no way to cancel it.
/// - **All three shapes** — file, directory tree, symlink — are handled here,
///   so the call sites no longer choose a mover from `is_dir()`, which follows
///   symlinks. A symlink to a directory used to be walked as if it were the
///   tree it points at and then `remove_dir_all`-ed, which copied the target's
///   contents and then failed on the removal. Now the link's *target string* is
///   moved and the data it points at is neither copied nor deleted.
///
/// This replaces an occupied destination as `std::fs::rename` does. Every
/// explorer step goes through [`move_no_replace`], which refuses one.
pub(super) fn move_entry(src: &Path, dst: &Path) -> std::io::Result<()> {
    // `WriteOptions::default()`: durable, and a copied file carries the
    // source's mode. Durability for the same reason `hjkl_app::trash` uses the
    // default — this is the inverse of `move_to_trash`, and an entry the user
    // renamed, or pulled back out of the trash, must still be where they put it
    // after a crash.
    //
    // Not `preserve_mode`: for a file that means "keep the DESTINATION's mode",
    // which is the wrong answer for a move — the entry must keep its own bits.
    hjkl_fs::move_atomic(src, dst, &hjkl_fs::WriteOptions::default())
}

/// True when `a` and `b` resolve to the same existing file — e.g. a pure
/// case-change rename on a case-insensitive filesystem, where the destination
/// "exists" but IS the source. Both sides must exist for a `true`.
pub(in crate::app) fn is_same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
}

/// Pick a non-existing temp sibling path next to `from` for the two-step
/// rename used to break same-batch rename cycles (swap `a↔b`).
fn temp_sibling_path(from: &Path) -> PathBuf {
    let parent = from.parent().unwrap_or_else(|| Path::new("."));
    let base = from
        .file_name()
        .map_or_else(|| "file".to_string(), |n| n.to_string_lossy().into_owned());
    let pid = std::process::id();
    (0u64..)
        .map(|n| parent.join(format!(".hjkl-rename-{pid}-{n}-{base}")))
        .find(|cand| cand.symlink_metadata().is_err())
        .expect("some counter yields a fresh temp name")
}

/// `create_dir_all`, noting each directory it had to make in `made` and, for
/// undo to remove again, in `applied`.
fn create_parents(
    dir: &Path,
    made: &mut HashSet<PathBuf>,
    applied: &mut Vec<AppliedOp>,
) -> std::io::Result<()> {
    let missing: Vec<PathBuf> = dir
        .ancestors()
        .take_while(|d| d.symlink_metadata().is_err())
        .map(Path::to_path_buf)
        .collect();
    let result = std::fs::create_dir_all(dir);
    // Outermost first, so that undo removes the innermost first.
    for dir in missing.into_iter().rev().filter(|d| is_real_dir(d)) {
        applied.push(AppliedOp::MadeDir(dir.clone()));
        made.insert(dir);
    }
    result
}

/// True when another rename of the batch, of a directory above `from`, takes
/// this entry to `to` along with it, so that it needs no rename of its own.
fn moves_with_parent(ops: &[FsOp], from: &Path, to: &Path) -> bool {
    ops.iter().any(|op| {
        let FsOp::Rename {
            from: dir,
            to: new_dir,
        } = op
        else {
            return false;
        };
        from.strip_prefix(dir).is_ok_and(|rest| {
            !rest.as_os_str().is_empty() && to.strip_prefix(new_dir).is_ok_and(|r| r == rest)
        })
    })
}

/// Move the trashed entry `trashed[idx]` to `to`. It leaves the registry only
/// once it has left the trash. The error names both paths.
fn restore_trashed(
    trashed: &mut Vec<(String, PathBuf)>,
    idx: usize,
    to: &Path,
) -> Result<AppliedOp, String> {
    let from_trash = trashed[idx].1.clone();
    match move_no_replace(&from_trash, to) {
        Ok(()) => {
            trashed.remove(idx);
            Ok(AppliedOp::Restored {
                from_trash,
                to: to.to_path_buf(),
            })
        }
        Err(e) => {
            // Someone emptied the trash: forget the entry, or it would stand
            // in the way of every later create of that name.
            if from_trash.symlink_metadata().is_err() {
                trashed.remove(idx);
            }
            Err(format!("{from_trash:?} → {to:?}: {e}"))
        }
    }
}

/// Finish the parked temp hops: the vacating op has run, so `to` should be
/// free now. If it is not (the vacating op failed), or the entry cannot be
/// moved there, put it back under its original name.
fn finish_parked(
    parked: &mut Vec<(PathBuf, PathBuf, PathBuf)>,
    applied: &mut Vec<AppliedOp>,
    errors: &mut Vec<String>,
) {
    for (orig_from, temp, to) in parked.drain(..) {
        if to.symlink_metadata().is_ok() {
            errors.push(format!(
                "rename {orig_from:?} → {to:?}: destination still exists — keeping original name"
            ));
        } else {
            match move_no_replace(&temp, &to) {
                Ok(()) => {
                    applied.push(AppliedOp::Renamed { from: temp, to });
                    continue;
                }
                Err(e) => errors.push(format!("rename {temp:?} → {to:?}: {e}")),
            }
        }
        unpark(&orig_from, &temp, applied, errors);
    }
}

/// Move a parked entry back to `orig_from`. If that is taken too, it stays
/// under the temp name, which the error gives, and the journal keeps the hop so
/// that undo can reverse it.
fn unpark(orig_from: &Path, temp: &Path, applied: &mut Vec<AppliedOp>, errors: &mut Vec<String>) {
    match move_no_replace(temp, orig_from) {
        Ok(()) => {
            // Drop the park journal entry — the disk is back to where it
            // started, so undo must not replay the hop.
            if let Some(pos) = applied.iter().rposition(|a| {
                matches!(a, AppliedOp::Renamed { from, to }
                    if from == orig_from && to == temp)
            }) {
                applied.remove(pos);
            }
        }
        Err(e) => errors.push(format!("restore {temp:?} → {orig_from:?}: {e}")),
    }
}

/// Apply reconcile ops to disk. Deletions go to the trash (recoverable);
/// a `CreateFile` / `CreateDir` whose basename matches a pending trashed entry
/// is **restored** from trash instead of created empty (this is how `dd` then
/// `p` becomes a move) — except when the op carries `restore: false`, which a
/// type change at an unchanged path does, so the just-trashed entry of the same
/// name is not moved back over the user's edit. Returns the paths of genuinely
/// newly-created FILES (to open), the
/// concrete [`AppliedOp`] journal entries (for undo/redo), and a list of error
/// strings from non-fatal op failures (best-effort).
///
/// Nothing that exists is ever replaced or emptied. A create or a trash
/// restore whose destination is taken is **refused** with an error, is not
/// journalled, and leaves the trashed entry in the trash and the registry. A
/// directory that exists is refused too, unless a rename earlier in the batch
/// made it on the way. The parents a create or a rename has to make are
/// journalled as [`AppliedOp::MadeDir`], and every entry trashed gets a slot no
/// other will ever have.
///
/// A `Rename` whose destination already exists (and is not the source in
/// another letter case, so case-change renames still work) is **refused** with
/// an error — never a silent clobber — unless a *later op in the same batch*
/// vacates the destination (name swap `a↔b`, or rename-onto-trashed). Those are
/// routed through a unique temp sibling name: `from → temp` now, `temp → to`
/// once the renames and trashes are done, before any create can take `to`. The
/// temp hop is journaled as two `Renamed` entries so undo/redo replay it
/// without clobbering.
///
/// # Arguments
/// - `ops`: output of [`reconcile`], already in renames→trashes→creates order.
/// - `trashed`: mutable registry of `(original_file_name, trash_dest)` pairs
///   built up by this call and carried across reconcile cycles so that a
///   `Trash` on tick N and a `CreateFile` on tick N+1 correctly restores.
/// - `trash_root`: where trashed entries go. Production passes
///   [`hjkl_app::trash::TrashRoot::Xdg`] (via `ExplorerPane::trash_root`);
///   tests pass an explicit directory so they never have to override
///   `XDG_CACHE_HOME`, which is process-global and therefore visible to every
///   other thread in the test binary.
///
/// [`reconcile`]: super::reconcile::reconcile
pub fn apply_ops(
    ops: &[FsOp],
    trashed: &mut Vec<(String, PathBuf)>,
    trash_root: &hjkl_app::trash::TrashRoot,
) -> (Vec<PathBuf>, Vec<AppliedOp>, Vec<String>) {
    let mut created: Vec<PathBuf> = Vec::new();
    let mut applied: Vec<AppliedOp> = Vec::new();
    let mut errors: Vec<String> = Vec::new();

    // Paths this batch will vacate later (rename sources + trash targets).
    // A rename whose occupied destination is in this set is a same-batch
    // swap/cycle — parked at a temp name and finalized after the loop.
    let will_vacate: HashSet<&Path> = ops
        .iter()
        .filter_map(|op| match op {
            FsOp::Rename { from, .. } => Some(from.as_path()),
            FsOp::Trash(p) => Some(p.as_path()),
            _ => None,
        })
        .collect();
    // Parked temp hops: (original from, temp holding it, final destination).
    let mut deferred: Vec<(PathBuf, PathBuf, PathBuf)> = Vec::new();
    // Directories that renames had to make for their destinations.
    let mut made_dirs: HashSet<PathBuf> = HashSet::new();

    for op in ops {
        // The creates come last: finish the renames first, so that no create
        // takes a parked entry's destination or its old name.
        if matches!(op, FsOp::CreateDir(..) | FsOp::CreateFile(..)) {
            finish_parked(&mut deferred, &mut applied, &mut errors);
        }
        match op {
            FsOp::Rename { from, to } => {
                if moves_with_parent(ops, from, to) {
                    continue;
                }
                // The same name in the same directory under another spelling
                // of its path (a parent changed case, or is a symlink): the
                // entry is where it should be.
                if from.file_name() == to.file_name()
                    && let (Some(old), Some(new)) = (from.parent(), to.parent())
                    && is_same_file(old, new)
                {
                    continue;
                }
                // No parents are made for a move that cannot happen.
                if from.symlink_metadata().is_err() {
                    errors.push(format!(
                        "rename {from:?} → {to:?}: the source no longer exists"
                    ));
                    continue;
                }
                // Occupied destination (`symlink_metadata` also catches a
                // dangling symlink squatting on the name). A pure case-change
                // rename finds only itself there — let it through.
                if to.symlink_metadata().is_ok() && !is_case_change(from, to) {
                    if will_vacate.contains(to.as_path()) {
                        // Same-batch swap/cycle: a later op moves `to` away.
                        // Park `from` under a temp sibling; `finish_parked`
                        // completes it. Journal the hop so undo replays it.
                        let temp = temp_sibling_path(from);
                        match move_no_replace(from, &temp) {
                            Ok(()) => {
                                applied.push(AppliedOp::Renamed {
                                    from: from.clone(),
                                    to: temp.clone(),
                                });
                                deferred.push((from.clone(), temp, to.clone()));
                            }
                            Err(e) => {
                                errors.push(format!(
                                    "rename {from:?} → {to:?}: park at {temp:?} failed: {e}"
                                ));
                            }
                        }
                    } else {
                        errors.push(format!(
                            "rename {from:?} → {to:?}: {}",
                            destination_exists()
                        ));
                    }
                    continue;
                }
                if let Some(parent) = to.parent()
                    && let Err(e) = create_parents(parent, &mut made_dirs, &mut applied)
                {
                    errors.push(format!("rename: create_dir_all({parent:?}): {e}"));
                    continue;
                }
                match move_no_replace(from, to) {
                    Ok(()) => {
                        applied.push(AppliedOp::Renamed {
                            from: from.clone(),
                            to: to.clone(),
                        });
                    }
                    Err(e) => {
                        errors.push(format!("rename {from:?} → {to:?}: {e}"));
                    }
                }
            }

            FsOp::Trash(path) => match trash_entry(trash_root, path) {
                Ok(dest) => {
                    let name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    trashed.push((name, dest.clone()));
                    applied.push(AppliedOp::Trashed {
                        original: path.clone(),
                        dest,
                    });
                }
                Err(e) => {
                    errors.push(format!("trash {path:?}: {e}"));
                }
            },

            FsOp::CreateDir(path, restore) => {
                // Like CreateFile, restore a trashed entry of the same name —
                // restoring the WHOLE subtree. This is what makes moving a
                // *collapsed* directory lossless: with the lazy explorer the
                // dir's children aren't in the buffer, so `dd` emits only
                // `Trash(dir)` and `p` only `CreateDir(dir)`; restoring the
                // trashed dir wholesale brings its contents along.
                let dir_name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                // `restore: false` (type change at an unchanged path) skips
                // the trash lookup entirely and creates fresh: a restore would
                // move the just-trashed entry of the same basename back over
                // the path, silently undoing the type change. The entry stays
                // in the registry so a later `p` can still restore it.
                let restore_idx = if *restore {
                    trashed
                        .iter()
                        .enumerate()
                        .rev()
                        .find(|(_, (name, _))| name == &dir_name)
                        .map(|(i, _)| i)
                } else {
                    None
                };

                if let Some(parent) = path.parent()
                    && let Err(e) = create_parents(parent, &mut made_dirs, &mut applied)
                {
                    errors.push(format!("create_dir: create_dir_all({parent:?}): {e}"));
                    continue;
                }

                if let Some(idx) = restore_idx {
                    match restore_trashed(trashed, idx, path) {
                        Ok(op) => applied.push(op),
                        Err(e) => errors.push(format!("restore dir {e}")),
                    }
                } else {
                    match create_new_dir(path) {
                        Ok(()) => applied.push(AppliedOp::Created(path.clone())),
                        // A rename's parent, made and journalled already.
                        Err(e)
                            if e.kind() == std::io::ErrorKind::AlreadyExists
                                && made_dirs.contains(path) => {}
                        Err(e) => errors.push(format!("create_dir({path:?}): {e}")),
                    }
                }
            }

            FsOp::CreateFile(path, restore) => {
                // Check whether a trashed entry can be restored here.
                let file_name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();

                // `restore: false` (type change at an unchanged path) skips
                // the trash lookup entirely and creates fresh — see the
                // CreateDir arm.
                let restore_idx = if *restore {
                    trashed
                        .iter()
                        .enumerate()
                        .rev()
                        .find(|(_, (name, _))| name == &file_name)
                        .map(|(i, _)| i)
                } else {
                    None
                };

                if let Some(parent) = path.parent()
                    && let Err(e) = create_parents(parent, &mut made_dirs, &mut applied)
                {
                    errors.push(format!("create_file: create_dir_all({parent:?}): {e}"));
                    continue;
                }

                if let Some(idx) = restore_idx {
                    // Not a new file — do NOT add to `created`.
                    match restore_trashed(trashed, idx, path) {
                        Ok(op) => applied.push(op),
                        Err(e) => errors.push(format!("restore {e}")),
                    }
                } else {
                    match create_empty_file(path) {
                        Ok(()) => {
                            created.push(path.clone());
                            applied.push(AppliedOp::Created(path.clone()));
                        }
                        Err(e) => {
                            errors.push(format!("create_file({path:?}): {e}"));
                        }
                    }
                }
            }
        }
    }

    finish_parked(&mut deferred, &mut applied, &mut errors);

    (created, applied, errors)
}

/// Reverse a slice of [`AppliedOp`]s **in reverse order** (last op undone first).
///
/// Each reversal is applied to the filesystem immediately.  The function
/// returns a new `Vec<AppliedOp>` that, when passed to [`apply_applied`],
/// re-performs the original forward actions (i.e. the redo journal).
///
/// A step whose destination is taken is refused with an error and left out of
/// the returned journal; a trashed entry then stays in the trash.
///
/// `trashed` is the app's trash registry; it is updated as new trash
/// destinations are created during the reversal. `trash_root` is where new
/// trash destinations are reserved — see [`apply_ops`].
pub fn revert_ops(
    applied: &[AppliedOp],
    trashed: &mut Vec<(String, PathBuf)>,
    trash_root: &hjkl_app::trash::TrashRoot,
) -> (Vec<AppliedOp>, Vec<String>) {
    let mut redo_journal: Vec<AppliedOp> = Vec::new();
    let mut errors: Vec<String> = Vec::new();

    // Reverse-iterate so the last op is undone first (symmetrical with apply
    // order: if we created dir/file in order A→B, undo is B→A).
    for op in applied.iter().rev() {
        match op {
            // A file/dir was created → trash it to undo.
            AppliedOp::Created(path) => match trash_entry(trash_root, path) {
                Ok(dest) => {
                    let name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    trashed.push((name, dest.clone()));
                    // Redo = restore from this new trash dest back to path.
                    redo_journal.push(AppliedOp::Restored {
                        from_trash: dest,
                        to: path.clone(),
                    });
                }
                Err(e) => {
                    errors.push(format!("revert created: trash {path:?}: {e}"));
                }
            },

            // A directory made on the way → remove it if nothing is in it.
            AppliedOp::MadeDir(dir) => match std::fs::remove_dir(dir) {
                Ok(()) => redo_journal.push(AppliedOp::MadeDir(dir.clone())),
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::DirectoryNotEmpty | std::io::ErrorKind::NotFound
                    ) => {}
                Err(e) => errors.push(format!("revert made dir: remove {dir:?}: {e}")),
            },

            // A file/dir was trashed → move it back from trash to original.
            AppliedOp::Trashed { original, dest } => {
                match move_back(dest, original) {
                    Ok(()) => {
                        // Remove the now-restored entry from the trashed registry
                        // (it's back on disk).
                        if let Some(pos) = trashed.iter().position(|(_, d)| d == dest) {
                            trashed.remove(pos);
                        }
                        redo_journal.push(AppliedOp::Trashed {
                            original: original.clone(),
                            dest: dest.clone(),
                        });
                    }
                    Err(e) => {
                        errors.push(format!(
                            "revert trashed: restore {dest:?} → {original:?}: {e}"
                        ));
                    }
                }
            }

            // A rename from→to → rename back to→from.
            AppliedOp::Renamed { from, to } => {
                match move_back(to, from) {
                    Ok(()) => {
                        // Redo = rename from→to again.
                        redo_journal.push(AppliedOp::Renamed {
                            from: from.clone(),
                            to: to.clone(),
                        });
                    }
                    Err(e) => {
                        errors.push(format!("revert renamed: {to:?} → {from:?}: {e}"));
                    }
                }
            }

            // A trashed entry was restored to `to` → back into its slot.
            AppliedOp::Restored { from_trash, to } => {
                match trash_root.dir().and_then(|_| move_back(to, from_trash)) {
                    Ok(()) => {
                        let name = to
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        trashed.push((name, from_trash.clone()));
                        redo_journal.push(AppliedOp::Restored {
                            from_trash: from_trash.clone(),
                            to: to.clone(),
                        });
                    }
                    Err(e) => {
                        errors.push(format!("revert restored: trash {to:?}: {e}"));
                    }
                }
            }
        }
    }

    // The redo journal was built in undo order (reversed). Reverse it once more
    // so that re-applying it (via apply_applied) repeats the original forward
    // order.
    redo_journal.reverse();
    (redo_journal, errors)
}

/// Re-apply a set of [`AppliedOp`]s that were produced by [`revert_ops`] as the
/// "redo" journal. This is the forward direction of redo. Like [`revert_ops`],
/// it refuses a step whose destination is taken. Re-trashed entries go back
/// into the slots the journal names, under `trash_root`.
///
/// Returns the newly-created file paths (for opening) and any errors.
pub fn apply_applied(
    ops: &[AppliedOp],
    trashed: &mut Vec<(String, PathBuf)>,
    trash_root: &hjkl_app::trash::TrashRoot,
) -> (Vec<PathBuf>, Vec<AppliedOp>, Vec<String>) {
    let mut created: Vec<PathBuf> = Vec::new();
    let mut new_applied: Vec<AppliedOp> = Vec::new();
    let mut errors: Vec<String> = Vec::new();

    for op in ops {
        match op {
            AppliedOp::Created(path) => {
                // Re-create the entry as a file. `Created` carries no is_dir
                // bit, but a reverted creation (file or dir) is journalled
                // for redo as `Restored`, not `Created`, so no dir lands here.
                match create_empty_file(path) {
                    Ok(()) => {
                        created.push(path.clone());
                        new_applied.push(AppliedOp::Created(path.clone()));
                    }
                    Err(e) => {
                        errors.push(format!("redo created: create {path:?}: {e}"));
                    }
                }
            }

            AppliedOp::MadeDir(dir) => match create_new_dir(dir) {
                Ok(()) => new_applied.push(AppliedOp::MadeDir(dir.clone())),
                // Somebody made it since: not ours to remove again.
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && is_real_dir(dir) => {}
                Err(e) => errors.push(format!("redo made dir: create {dir:?}: {e}")),
            },

            AppliedOp::Trashed { original, dest } => {
                // Re-trash: original should be back on disk (from the undo),
                // and its slot is still its own.
                match trash_root.dir().and_then(|_| move_back(original, dest)) {
                    Ok(()) => {
                        let name = original
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        trashed.push((name, dest.clone()));
                        new_applied.push(AppliedOp::Trashed {
                            original: original.clone(),
                            dest: dest.clone(),
                        });
                    }
                    Err(e) => {
                        errors.push(format!("redo trashed: trash {original:?}: {e}"));
                    }
                }
            }

            AppliedOp::Renamed { from, to } => match move_back(from, to) {
                Ok(()) => {
                    new_applied.push(AppliedOp::Renamed {
                        from: from.clone(),
                        to: to.clone(),
                    });
                }
                Err(e) => {
                    errors.push(format!("redo renamed: {from:?} → {to:?}: {e}"));
                }
            },

            AppliedOp::Restored { from_trash, to } => {
                match move_back(from_trash, to) {
                    Ok(()) => {
                        // Remove from the trashed registry.
                        if let Some(pos) = trashed.iter().position(|(_, d)| d == from_trash) {
                            trashed.remove(pos);
                        }
                        new_applied.push(AppliedOp::Restored {
                            from_trash: from_trash.clone(),
                            to: to.clone(),
                        });
                    }
                    Err(e) => {
                        errors.push(format!("redo restored: {from_trash:?} → {to:?}: {e}"));
                    }
                }
            }
        }
    }

    (created, new_applied, errors)
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::super::reconcile::reconcile;
    use super::super::reconcile::tests::{
        idline,
        root_header,
    };
    use super::*;

    // ── apply_ops integration tests ───────────────────────────────────────────

    /// A trash root under `td`, for the `apply_ops` / `revert_ops` /
    /// `apply_applied` calls below.
    ///
    /// This used to override `XDG_CACHE_HOME` behind a mutex. The variable is
    /// process-global, so the override was visible to every other thread in the
    /// binary — including all the tests that never took that mutex and merely
    /// *read* the environment (any that construct an `App` resolve a swap
    /// directory under it). Naming the directory outright removes the shared
    /// resource instead of taking a lock on it, and leaves the environment
    /// untouched. Same location as before: `<td>/hjkl/trash`.
    fn isolated_trash(td: &tempfile::TempDir) -> hjkl_app::trash::TrashRoot {
        hjkl_app::trash::TrashRoot::At(td.path().join("hjkl").join("trash"))
    }

    #[test]
    fn apply_create_file_makes_empty_file() {
        let td = tempfile::tempdir().unwrap();
        let trash = isolated_trash(&td);
        let target = td.path().join("new.rs");
        let ops = vec![FsOp::CreateFile(target.clone(), true)];
        let (created, applied, errors) = apply_ops(&ops, &mut Vec::new(), &trash);
        assert!(errors.is_empty(), "unexpected errors: {errors:?}");
        assert_eq!(created, vec![target.clone()]);
        assert_eq!(applied.len(), 1, "one AppliedOp must be recorded");
        assert!(
            matches!(&applied[0], AppliedOp::Created(p) if p == &target),
            "must record Created AppliedOp"
        );
        assert!(target.exists(), "file must exist after CreateFile");
        assert_eq!(
            std::fs::metadata(&target).unwrap().len(),
            0,
            "created file must be empty"
        );
    }

    #[test]
    fn apply_create_nested_makes_parents() {
        let td = tempfile::tempdir().unwrap();
        let trash = isolated_trash(&td);
        let target = td.path().join("a").join("b").join("c.rs");
        let ops = vec![FsOp::CreateFile(target.clone(), true)];
        let (created, applied, errors) = apply_ops(&ops, &mut Vec::new(), &trash);
        assert!(errors.is_empty(), "unexpected errors: {errors:?}");
        assert_eq!(created, vec![target.clone()]);
        assert!(
            matches!(&applied[..], [AppliedOp::MadeDir(a), AppliedOp::MadeDir(b), AppliedOp::Created(c)]
                if a == &td.path().join("a") && b == &a.join("b") && c == &target),
            "the parents must be journalled, outermost first: {applied:?}"
        );
        assert!(target.exists(), "nested file must exist");
    }

    #[test]
    fn apply_trash_moves_into_trash_not_deleted() {
        let td = tempfile::tempdir().unwrap();
        let trash = isolated_trash(&td);
        // Create the source file.
        let src = td.path().join("source.txt");
        std::fs::write(&src, b"hello").unwrap();
        let ops = vec![FsOp::Trash(src.clone())];
        let mut trashed = Vec::new();
        let (created, applied, errors) = apply_ops(&ops, &mut trashed, &trash);
        assert!(errors.is_empty(), "unexpected errors: {errors:?}");
        assert!(created.is_empty());
        assert_eq!(applied.len(), 1, "one AppliedOp must be recorded");
        // Source must be gone.
        assert!(!src.exists(), "source must be gone after Trash");
        // A file must exist inside the trash dir.
        assert_eq!(trashed.len(), 1, "one entry must be in trashed registry");
        let (name, dest) = &trashed[0];
        assert_eq!(name, "source.txt");
        assert!(dest.exists(), "trash destination must exist: {dest:?}");
        // Verify content survived.
        assert_eq!(std::fs::read(dest).unwrap(), b"hello");
        // AppliedOp::Trashed must record the correct original + dest.
        assert!(
            matches!(&applied[0], AppliedOp::Trashed { original, dest: d }
                if original == &src && d.exists()),
            "AppliedOp::Trashed must record original + dest"
        );
    }

    #[test]
    fn apply_rename_preserves_content() {
        let td = tempfile::tempdir().unwrap();
        let trash = isolated_trash(&td);
        let foo = td.path().join("foo.rs");
        std::fs::write(&foo, b"hi").unwrap();
        let bar = td.path().join("bar.rs");
        let ops = vec![FsOp::Rename {
            from: foo.clone(),
            to: bar.clone(),
        }];
        let (created, applied, errors) = apply_ops(&ops, &mut Vec::new(), &trash);
        assert!(errors.is_empty(), "unexpected errors: {errors:?}");
        assert!(created.is_empty());
        assert_eq!(applied.len(), 1);
        assert!(
            matches!(&applied[0], AppliedOp::Renamed { from, to }
                if from == &foo && to == &bar),
            "must record Renamed AppliedOp"
        );
        assert!(!foo.exists(), "source must be gone after rename");
        assert!(bar.exists(), "destination must exist after rename");
        assert_eq!(
            std::fs::read(&bar).unwrap(),
            b"hi",
            "content must be preserved"
        );
    }

    /// A rename whose destination is an existing, different file must be
    /// REFUSED (error reported, nothing journaled) — never a silent clobber.
    /// Pre-fix this destroyed the target's content unrecoverably.
    #[test]
    fn apply_rename_onto_existing_file_is_refused() {
        let td = tempfile::tempdir().unwrap();
        let trash = isolated_trash(&td);
        let a = td.path().join("a.txt");
        let b = td.path().join("b.txt");
        std::fs::write(&a, b"AAA").unwrap();
        std::fs::write(&b, b"BBB").unwrap();
        let ops = vec![FsOp::Rename {
            from: a.clone(),
            to: b.clone(),
        }];
        let (created, applied, errors) = apply_ops(&ops, &mut Vec::new(), &trash);
        assert!(created.is_empty());
        assert!(
            applied.is_empty(),
            "refused rename must journal nothing, got {applied:?}"
        );
        assert_eq!(
            errors.len(),
            1,
            "refusal must be reported to the user, got {errors:?}"
        );
        assert_eq!(std::fs::read(&a).unwrap(), b"AAA", "source must be intact");
        assert_eq!(
            std::fs::read(&b).unwrap(),
            b"BBB",
            "target content must NOT be clobbered"
        );
    }

    /// Swapping two filenames in one explorer edit emits `Rename a→b` +
    /// `Rename b→a` in one batch. Both must succeed via a temp hop, with each
    /// file's CONTENT following its new name. Pre-fix the first rename
    /// clobbered b, then the second propagated a's content into both names —
    /// b's content was permanently lost.
    #[test]
    fn apply_swap_two_files_in_one_batch() {
        let td = tempfile::tempdir().unwrap();
        let trash = isolated_trash(&td);
        let a = td.path().join("a.txt");
        let b = td.path().join("b.txt");
        std::fs::write(&a, b"AAA").unwrap();
        std::fs::write(&b, b"BBB").unwrap();
        let ops = vec![
            FsOp::Rename {
                from: a.clone(),
                to: b.clone(),
            },
            FsOp::Rename {
                from: b.clone(),
                to: a.clone(),
            },
        ];
        let mut trashed = Vec::new();
        let (created, applied, errors) = apply_ops(&ops, &mut trashed, &trash);
        assert!(errors.is_empty(), "swap must succeed, got {errors:?}");
        assert!(created.is_empty());
        assert_eq!(
            std::fs::read(&a).unwrap(),
            b"BBB",
            "a must now hold b's old content"
        );
        assert_eq!(
            std::fs::read(&b).unwrap(),
            b"AAA",
            "b must now hold a's old content"
        );
        // No stray temp-hop files left behind. (Other concurrent tests may
        // drop unrelated entries — e.g. the XDG cache dir — into this tempdir,
        // so only check for our `.hjkl-rename-*` names.)
        let names: Vec<String> = std::fs::read_dir(td.path())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            names.iter().all(|n| !n.starts_with(".hjkl-rename-")),
            "no temp-hop files may remain, got {names:?}"
        );
        // Undo must restore the original contents.
        let (_redo, errs) = revert_ops(&applied, &mut trashed, &trash);
        assert!(errs.is_empty(), "undo of swap: {errs:?}");
        assert_eq!(std::fs::read(&a).unwrap(), b"AAA", "undo restores a");
        assert_eq!(std::fs::read(&b).unwrap(), b"BBB", "undo restores b");
    }

    /// Rename `a→b` while `b` is trashed in the same batch (user deleted b's
    /// line and renamed a to b). Reconcile orders renames before trashes, so
    /// the rename's target is still occupied — it must defer through the temp
    /// hop until the Trash vacates `b`, not clobber and not refuse.
    #[test]
    fn apply_rename_onto_trashed_target_in_one_batch() {
        let td = tempfile::tempdir().unwrap();
        let trash = isolated_trash(&td);
        let a = td.path().join("a.txt");
        let b = td.path().join("b.txt");
        std::fs::write(&a, b"AAA").unwrap();
        std::fs::write(&b, b"BBB").unwrap();
        let ops = vec![
            FsOp::Rename {
                from: a.clone(),
                to: b.clone(),
            },
            FsOp::Trash(b.clone()),
        ];
        let mut trashed = Vec::new();
        let (_, _, errors) = apply_ops(&ops, &mut trashed, &trash);
        assert!(errors.is_empty(), "must succeed, got {errors:?}");
        assert!(!a.exists(), "a was renamed away");
        assert_eq!(
            std::fs::read(&b).unwrap(),
            b"AAA",
            "b must hold a's content after the trash vacated it"
        );
        assert_eq!(trashed.len(), 1, "old b must be in the trash");
        assert_eq!(
            std::fs::read(&trashed[0].1).unwrap(),
            b"BBB",
            "old b content must be recoverable from trash"
        );
    }

    /// The ancestor-rename skip must survive the clobber guard: when a dir
    /// rename already moved a child, the child's own Rename op (source gone,
    /// dest present) is silently skipped — not refused, not an error.
    #[test]
    fn apply_ancestor_rename_skip_still_works() {
        let td = tempfile::tempdir().unwrap();
        let trash = isolated_trash(&td);
        let olddir = td.path().join("olddir");
        std::fs::create_dir_all(&olddir).unwrap();
        std::fs::write(olddir.join("child.txt"), b"C").unwrap();
        let newdir = td.path().join("newdir");
        let ops = vec![
            FsOp::Rename {
                from: olddir.clone(),
                to: newdir.clone(),
            },
            FsOp::Rename {
                from: olddir.join("child.txt"),
                to: newdir.join("child.txt"),
            },
        ];
        let (_, applied, errors) = apply_ops(&ops, &mut Vec::new(), &trash);
        assert!(
            errors.is_empty(),
            "ancestor skip must not error: {errors:?}"
        );
        assert_eq!(
            applied.len(),
            1,
            "only the dir rename is journaled (child op skipped), got {applied:?}"
        );
        assert_eq!(
            std::fs::read(newdir.join("child.txt")).unwrap(),
            b"C",
            "child moved with its dir"
        );
    }

    #[test]
    fn apply_move_via_trash_then_create_restores_content() {
        let td = tempfile::tempdir().unwrap();
        let trash = isolated_trash(&td);
        // Set up: foo.rs in src_dir with content "x".
        let src_dir = td.path().join("src_dir");
        std::fs::create_dir_all(&src_dir).unwrap();
        let foo = src_dir.join("foo.rs");
        std::fs::write(&foo, b"x").unwrap();

        // Step 1: Trash foo.rs.
        let mut trashed: Vec<(String, PathBuf)> = Vec::new();
        let trash_ops = vec![FsOp::Trash(foo.clone())];
        let (c, _a1, e) = apply_ops(&trash_ops, &mut trashed, &trash);
        assert!(e.is_empty(), "trash must succeed: {e:?}");
        assert!(c.is_empty());
        assert_eq!(trashed.len(), 1);
        assert!(!foo.exists());

        // Step 2: CreateFile at dir2/foo.rs — should restore from trash.
        let dir2 = td.path().join("dir2");
        let dest = dir2.join("foo.rs");
        let create_ops = vec![FsOp::CreateFile(dest.clone(), true)];
        let (created, applied, errors) = apply_ops(&create_ops, &mut trashed, &trash);
        assert!(errors.is_empty(), "restore must succeed: {errors:?}");
        // Restored from trash → NOT in the "created" list.
        assert!(
            created.is_empty(),
            "restored file must NOT appear in created list"
        );
        // trashed registry must be emptied.
        assert!(trashed.is_empty(), "trashed registry must be drained");
        // dest must exist with original content.
        assert!(dest.exists(), "destination must exist after restore");
        assert_eq!(
            std::fs::read(&dest).unwrap(),
            b"x",
            "content must be preserved through trash-restore cycle"
        );
        // AppliedOp::Restored must be recorded, after the parent.
        assert!(
            matches!(&applied[1], AppliedOp::Restored { to, .. } if to == &dest),
            "must record Restored AppliedOp"
        );
    }

    /// Moving a *collapsed* directory (`Trash(dir)` then `CreateDir(dir)` with no
    /// per-child ops, as the lazy explorer emits) restores the WHOLE subtree from
    /// trash — contents preserved — rather than creating an empty directory.
    #[test]
    fn apply_create_dir_restores_trashed_subtree() {
        let td = tempfile::tempdir().unwrap();
        let trash = isolated_trash(&td);
        // src/mover/inner.txt — `mover` is the dir being moved while collapsed.
        let mover = td.path().join("mover");
        std::fs::create_dir_all(&mover).unwrap();
        std::fs::write(mover.join("inner.txt"), b"deep").unwrap();

        let mut trashed: Vec<(String, PathBuf)> = Vec::new();
        // Trash the dir (its contents go to trash with it).
        let (_, _, e) = apply_ops(&[FsOp::Trash(mover.clone())], &mut trashed, &trash);
        assert!(e.is_empty(), "trash dir: {e:?}");
        assert!(!mover.exists());
        assert_eq!(trashed.len(), 1);

        // CreateDir at a new parent — must restore the trashed `mover` wholesale.
        let dest = td.path().join("target").join("mover");
        let (created, applied, errors) =
            apply_ops(&[FsOp::CreateDir(dest.clone(), true)], &mut trashed, &trash);
        assert!(errors.is_empty(), "restore dir: {errors:?}");
        assert!(created.is_empty(), "restored dir is not a fresh create");
        assert!(trashed.is_empty(), "trashed registry drained");
        assert!(dest.is_dir(), "destination dir must exist");
        assert_eq!(
            std::fs::read(dest.join("inner.txt")).unwrap(),
            b"deep",
            "the dir's contents must survive the move (collapsed-dir move is lossless)"
        );
        assert!(
            matches!(&applied[1], AppliedOp::Restored { to, .. } if to == &dest),
            "must record Restored AppliedOp for the dir"
        );
    }

    /// A type change at an UNCHANGED path must not be silently undone by the
    /// trash registry. Reconcile emits `Trash(thing)` + `CreateDir(thing)`
    /// (restore=false) in one batch; `apply_ops` runs the trash first, so the
    /// create's basename matches a fresh trashed entry — but with `restore:
    /// false` it must create a NEW EMPTY directory instead of moving the old
    /// file back over the path. The old file stays in the trash, recoverable.
    #[test]
    fn apply_type_change_file_to_dir_creates_fresh_not_restores() {
        let td = tempfile::tempdir().unwrap();
        let trash = isolated_trash(&td);
        let root = td.path().join("project");
        std::fs::create_dir_all(&root).unwrap();
        // Baseline: a file at `thing` (id 1) with content.
        let p = root.join("thing");
        std::fs::write(&p, b"old file contents").unwrap();
        let baseline = vec![(0u64, root.clone(), true), (1u64, p.clone(), false)];
        // Buffer: the same id, same path, but with a dir marker.
        let buffer = format!("{}\n{}", root_header(), idline(1, "thing/", 1));

        let ops = reconcile(&baseline, &buffer, &root);
        // The type-change create must carry `restore: false`.
        assert!(ops.contains(&FsOp::Trash(p.clone())));
        assert!(
            ops.contains(&FsOp::CreateDir(p.clone(), false)),
            "type-change create must be a fresh CreateDir, got {ops:?}"
        );
        assert_eq!(ops.len(), 2, "exactly Trash + CreateDir, got {ops:?}");

        let mut trashed = Vec::new();
        let (created, applied, errors) = apply_ops(&ops, &mut trashed, &trash);
        assert!(errors.is_empty(), "unexpected errors: {errors:?}");
        assert!(created.is_empty(), "a dir create is not a file create");
        // P is a fresh EMPTY directory — the old file did not come back.
        let meta = std::fs::metadata(&p).expect("P must exist after the type change");
        assert!(
            meta.is_dir(),
            "P must be a directory, not the restored file"
        );
        assert_eq!(
            std::fs::read_dir(&p).unwrap().count(),
            0,
            "the new directory must be empty"
        );
        // The old file is still in the trash, intact and recoverable.
        assert_eq!(trashed.len(), 1, "the old file must stay in the trash");
        let (name, dest) = &trashed[0];
        assert_eq!(name, "thing");
        assert_eq!(
            std::fs::read(dest).unwrap(),
            b"old file contents",
            "trashed file must be recoverable"
        );
        // Journal: Trashed first, then a FRESH Created (never Restored).
        assert!(
            matches!(&applied[0], AppliedOp::Trashed { original, .. } if original == &p),
            "Trash must be journaled first, got {applied:?}"
        );
        assert!(
            matches!(&applied[1], AppliedOp::Created(c) if c == &p),
            "the dir create must be a fresh Created (not Restored), got {applied:?}"
        );
    }

    /// The `dd` + `p` flow emits `Trash(thing.rs)` + `CreateFile(thing.rs)` in
    /// ONE batch (same path, restore=true) — the create must still be satisfied
    /// from the trash registry, restoring the entry wholesale instead of
    /// creating an empty file. This is the constraint the type-change fix must
    /// not break.
    #[test]
    fn apply_trash_then_create_same_batch_restores_dd_p() {
        let td = tempfile::tempdir().unwrap();
        let trash = isolated_trash(&td);
        let root = td.path().join("project");
        std::fs::create_dir_all(&root).unwrap();
        let p = root.join("thing.rs");
        std::fs::write(&p, b"move me").unwrap();
        // Baseline: file at `thing.rs` (id 1); buffer pastes it back with NO id
        // (dd then p) — reconcile emits Trash + CreateFile(restore=true).
        let baseline = vec![(0u64, root.clone(), true), (1u64, p.clone(), false)];
        let buffer = format!("{}\n    thing.rs", root_header());
        let ops = reconcile(&baseline, &buffer, &root);
        assert!(ops.contains(&FsOp::Trash(p.clone())));
        assert!(
            ops.contains(&FsOp::CreateFile(p.clone(), true)),
            "dd+p create must carry restore=true, got {ops:?}"
        );

        let mut trashed = Vec::new();
        let (created, applied, errors) = apply_ops(&ops, &mut trashed, &trash);
        assert!(errors.is_empty(), "unexpected errors: {errors:?}");
        assert!(
            created.is_empty(),
            "restored file must NOT appear in created"
        );
        assert!(
            trashed.is_empty(),
            "trash registry must be drained by the restore"
        );
        assert_eq!(
            std::fs::read(&p).unwrap(),
            b"move me",
            "dd+p must restore the entry, not create an empty file"
        );
        assert!(
            matches!(&applied[1], AppliedOp::Restored { to, .. } if to == &p),
            "the create must be journaled as Restored, got {applied:?}"
        );
    }

    // ── revert_ops round-trip tests ───────────────────────────────────────────

    #[test]
    fn revert_create_removes_file_redo_recreates() {
        let td = tempfile::tempdir().unwrap();
        let trash = isolated_trash(&td);
        let target = td.path().join("round.rs");

        // Apply: create
        let ops = vec![FsOp::CreateFile(target.clone(), true)];
        let mut trashed = Vec::new();
        let (_, applied, errors) = apply_ops(&ops, &mut trashed, &trash);
        assert!(errors.is_empty());
        assert!(target.exists(), "file must exist before revert");

        // Revert (undo)
        let (redo_journal, errs) = revert_ops(&applied, &mut trashed, &trash);
        assert!(errs.is_empty(), "revert errors: {errs:?}");
        assert!(!target.exists(), "file must be gone after revert");

        // Redo: re-apply the redo journal
        let (_, _redo_applied, errs2) = apply_applied(&redo_journal, &mut trashed, &trash);
        assert!(errs2.is_empty(), "redo errors: {errs2:?}");
        assert!(target.exists(), "file must exist again after redo");
    }

    #[test]
    fn revert_trash_restores_file_redo_retrashes() {
        let td = tempfile::tempdir().unwrap();
        let trash = isolated_trash(&td);
        let src = td.path().join("restore_me.txt");
        std::fs::write(&src, b"data").unwrap();

        // Apply: trash
        let ops = vec![FsOp::Trash(src.clone())];
        let mut trashed = Vec::new();
        let (_, applied, errors) = apply_ops(&ops, &mut trashed, &trash);
        assert!(errors.is_empty());
        assert!(!src.exists(), "must be trashed");

        // Revert (undo): restore from trash
        let (redo_journal, errs) = revert_ops(&applied, &mut trashed, &trash);
        assert!(errs.is_empty(), "revert errors: {errs:?}");
        assert!(src.exists(), "file must be back on disk after revert");
        assert_eq!(
            std::fs::read(&src).unwrap(),
            b"data",
            "content must survive"
        );

        // Redo: re-trash
        let (_, _redo_applied, errs2) = apply_applied(&redo_journal, &mut trashed, &trash);
        assert!(errs2.is_empty(), "redo errors: {errs2:?}");
        assert!(!src.exists(), "file must be trashed again after redo");
    }

    #[test]
    fn revert_rename_swaps_back_redo_renames_again() {
        let td = tempfile::tempdir().unwrap();
        let trash = isolated_trash(&td);
        let foo = td.path().join("orig.rs");
        let bar = td.path().join("renamed.rs");
        std::fs::write(&foo, b"content").unwrap();

        // Apply: rename
        let ops = vec![FsOp::Rename {
            from: foo.clone(),
            to: bar.clone(),
        }];
        let mut trashed = Vec::new();
        let (_, applied, errors) = apply_ops(&ops, &mut trashed, &trash);
        assert!(errors.is_empty());
        assert!(!foo.exists() && bar.exists(), "rename must have happened");

        // Revert (undo)
        let (redo_journal, errs) = revert_ops(&applied, &mut trashed, &trash);
        assert!(errs.is_empty(), "revert errors: {errs:?}");
        assert!(
            foo.exists() && !bar.exists(),
            "must be back to orig after revert"
        );

        // Redo
        let (_, _, errs2) = apply_applied(&redo_journal, &mut trashed, &trash);
        assert!(errs2.is_empty(), "redo errors: {errs2:?}");
        assert!(!foo.exists() && bar.exists(), "redo must rename again");
    }

    #[test]
    fn revert_restore_retrashes_redo_restores() {
        let td = tempfile::tempdir().unwrap();
        let trash = isolated_trash(&td);
        let src = td.path().join("moved.txt");
        std::fs::write(&src, b"hello").unwrap();

        // Step 1: trash it
        let mut trashed: Vec<(String, PathBuf)> = Vec::new();
        let (_, applied_trash, e) = apply_ops(&[FsOp::Trash(src.clone())], &mut trashed, &trash);
        assert!(e.is_empty());
        assert!(!src.exists());

        // Step 2: restore to a new location (simulate dd + p move)
        let dest = td.path().join("dest_dir").join("moved.txt");
        let (_, applied_restore, e2) = apply_ops(
            &[FsOp::CreateFile(dest.clone(), true)],
            &mut trashed,
            &trash,
        );
        assert!(e2.is_empty());
        assert!(dest.exists(), "restored file must exist at dest");

        // Combined applied journal for the move
        let mut all_applied = applied_trash;
        all_applied.extend(applied_restore);

        // Revert (undo): dest must be trashed, src does NOT come back (only dest→trash)
        let (redo_journal, errs) = revert_ops(&all_applied, &mut trashed, &trash);
        assert!(errs.is_empty(), "revert errors: {errs:?}");
        assert!(!dest.exists(), "dest must be trashed after revert");

        // Redo: restore dest from trash again
        let (_, _, errs2) = apply_applied(&redo_journal, &mut trashed, &trash);
        assert!(errs2.is_empty(), "redo errors: {errs2:?}");
        assert!(dest.exists(), "dest must be restored again after redo");
    }

    #[test]
    fn revert_restore_dir_retrashes_redo_restores() {
        let td = tempfile::tempdir().unwrap();
        let trash = isolated_trash(&td);
        let dir = td.path().join("mydir");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("inner.txt"), b"deep").unwrap();

        // Step 1: trash the dir.
        let mut trashed: Vec<(String, PathBuf)> = Vec::new();
        let (_, _trash_applied, e) = apply_ops(&[FsOp::Trash(dir.clone())], &mut trashed, &trash);
        assert!(e.is_empty(), "trash dir: {e:?}");
        assert!(!dir.exists());
        assert_eq!(trashed.len(), 1);
        let trash_path = trashed[0].1.clone();

        // Build a Restored op the same way apply_ops would.
        let restored = AppliedOp::Restored {
            from_trash: trash_path,
            to: dir.clone(),
        };

        // Step 2: apply_applied (redo) — restore dir from trash.
        let (_, redo_applied, errs) = apply_applied(&[restored], &mut trashed, &trash);
        assert!(errs.is_empty(), "apply_applied dir: {errs:?}");
        assert!(dir.is_dir(), "dir must be restored after apply_applied");
        assert!(dir.join("inner.txt").exists(), "contents must survive");

        // Step 3: revert_ops (undo) — trash dir again.
        let (redo_journal, errs) = revert_ops(&redo_applied, &mut trashed, &trash);
        assert!(errs.is_empty(), "revert dir: {errs:?}");
        assert!(!dir.exists(), "dir must be trashed again after revert");

        // Step 4: apply_applied (redo again) — restore from the new trash path.
        let (_, _, errs) = apply_applied(&redo_journal, &mut trashed, &trash);
        assert!(errs.is_empty(), "redo dir: {errs:?}");
        assert!(dir.is_dir(), "dir must be restored again after redo");
        assert!(dir.join("inner.txt").exists(), "contents must survive redo");
    }

    /// The cross-device fallback of [`move_entry`] for a directory restore must
    /// preserve the full subtree including nested files.  The existing redo
    /// test above only exercises the same-device `rename` path; this test
    /// directly exercises the copy+remove fallback body on a directory with
    /// content.
    #[test]
    fn restore_dir_cross_device_fallback_preserves_contents() {
        // No trash root: this test calls the `hjkl_fs` move primitives directly
        // and never reaches `trash_path_in`.
        let td = tempfile::tempdir().unwrap();

        // Create a directory tree (simulating a trashed dir).
        let src = td.path().join("trashed_dir");
        std::fs::create_dir_all(src.join("sub")).unwrap();
        std::fs::write(src.join("sub/deep.txt"), b"nested").unwrap();
        std::fs::write(src.join("top.txt"), b"top-level").unwrap();

        // Restore target (simulating the original path being re-created).
        let restored = td.path().join("restored_dir");

        // Exercise the cross-device fallback body directly: `move_entry` does
        // `rename` first, and on `CrossesDevices` hands a directory to
        // `hjkl_fs::copy_dir_atomic` followed by the removal of the source.  We
        // can't force a `CrossesDevices` error inside one tempdir, so call that
        // body — which is the path that was previously untested for directory
        // restores.
        hjkl_fs::copy_dir_atomic(&src, &restored, &hjkl_fs::WriteOptions::default()).unwrap();
        hjkl_fs::remove_path_all(&src).unwrap();

        // Verify the restored directory has the full subtree.
        assert!(restored.is_dir(), "restored dir must exist");
        assert!(restored.join("sub").is_dir(), "subdir must be restored");
        assert_eq!(
            std::fs::read_to_string(restored.join("sub/deep.txt")).unwrap(),
            "nested"
        );
        assert_eq!(
            std::fs::read_to_string(restored.join("top.txt")).unwrap(),
            "top-level"
        );
        // Original is gone (removed by remove_dir_all).
        assert!(
            !src.exists(),
            "source must be removed after cross-device move"
        );
    }

    // ── cross-device copy fallback: symlink safety ────────────────────────────

    /// The copy fallback of [`move_entry`] must NOT follow symlinks: a
    /// directory symlink inside the moved tree is recreated as a symlink at
    /// the destination, and the tree it points at is left untouched (the old
    /// `is_dir()`-based walk recursed into it and later deleted through it).
    #[cfg(unix)]
    #[test]
    fn cross_device_copy_preserves_symlinks_without_following() {
        let td = tempfile::tempdir().unwrap();

        // A "real" tree that the symlink points at — must survive untouched.
        let real = td.path().join("real");
        std::fs::create_dir_all(real.join("inner")).unwrap();
        std::fs::write(real.join("inner/keep.txt"), "keep").unwrap();

        // The tree being moved: a regular file, a subdir, a dir symlink to
        // `real`, and a self-referential symlink loop.
        let src = td.path().join("tree");
        std::fs::create_dir_all(src.join("sub")).unwrap();
        std::fs::write(src.join("sub/file.txt"), "data").unwrap();
        std::os::unix::fs::symlink(&real, src.join("link_to_real")).unwrap();
        std::os::unix::fs::symlink(&src, src.join("loop")).unwrap();

        // Exercise the fallback body directly (rename can't be forced to
        // fail with CrossesDevices inside one tempdir), then the removal
        // step exactly as the seam performs it.
        let dst = td.path().join("moved");
        hjkl_fs::copy_dir_atomic(&src, &dst, &hjkl_fs::WriteOptions::default()).unwrap();
        hjkl_fs::remove_path_all(&src).unwrap();

        // Regular content copied.
        assert_eq!(
            std::fs::read_to_string(dst.join("sub/file.txt")).unwrap(),
            "data"
        );
        // The dir symlink was recreated as a symlink — not expanded.
        let meta = std::fs::symlink_metadata(dst.join("link_to_real")).unwrap();
        assert!(meta.file_type().is_symlink(), "symlink was materialized");
        assert_eq!(std::fs::read_link(dst.join("link_to_real")).unwrap(), real);
        // The loop symlink did not cause unbounded recursion.
        assert!(
            std::fs::symlink_metadata(dst.join("loop"))
                .unwrap()
                .file_type()
                .is_symlink()
        );
        // The real tree the link pointed at is fully intact after the
        // source removal.
        assert_eq!(
            std::fs::read_to_string(real.join("inner/keep.txt")).unwrap(),
            "keep"
        );
    }

    // ── cross-device copy fallback: fifo must error, never hang ───────────────

    /// A fifo in a tree the explorer moves across a filesystem boundary must
    /// **error**. The hand-rolled walk this replaced had three branches —
    /// symlink, directory, everything-else — so a fifo went to `std::fs::copy`,
    /// which opens it and blocks forever waiting for a writer. That hung the
    /// editor inside a `dd` or a rename, with no way to cancel.
    ///
    /// A genuine `EXDEV` needs two real filesystems and a unit test cannot mount
    /// one, so this follows what `hjkl-fs` does for its own cross-device tests:
    /// take the real thing via `/dev/shm` when the machine offers it (a separate
    /// tmpfs on essentially every Linux box), and otherwise call the staged copy
    /// that `move_atomic`'s `CrossesDevices` arm delegates to. The fifo is
    /// classified by the same code on both routes.
    ///
    /// The move runs on a worker thread behind a `recv_timeout`, so a regression
    /// **fails** this test rather than wedging the whole suite.
    #[cfg(unix)]
    #[test]
    fn cross_device_move_of_a_tree_with_a_fifo_errors_instead_of_hanging() {
        let td = tempfile::tempdir().unwrap();
        let src = td.path().join("tree");
        std::fs::create_dir_all(src.join("sub")).unwrap();
        std::fs::write(src.join("sub/file.txt"), "data").unwrap();
        let fifo = std::ffi::CString::new(src.join("pipe").to_str().unwrap()).unwrap();
        assert_eq!(
            unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) },
            0,
            "mkfifo failed"
        );

        // A second filesystem, when there is one to be had.
        #[cfg(target_os = "linux")]
        let shm: Option<tempfile::TempDir> = {
            use std::os::unix::fs::MetadataExt;
            let same_dev =
                |m: &std::fs::Metadata| m.dev() == std::fs::metadata(td.path()).unwrap().dev();
            match std::fs::metadata("/dev/shm") {
                Ok(m) if !same_dev(&m) => tempfile::tempdir_in("/dev/shm").ok(),
                _ => None,
            }
        };
        #[cfg(not(target_os = "linux"))]
        let shm: Option<tempfile::TempDir> = None;

        let real_exdev = shm.is_some();
        let dst = match &shm {
            Some(d) => d.path().join("moved"),
            None => td.path().join("moved"),
        };

        if real_exdev {
            // Proof that this run exercises the fallback and does not silently
            // take the `rename` fast path. A failed rename changes nothing.
            assert_eq!(
                std::fs::rename(&src, &dst).unwrap_err().kind(),
                std::io::ErrorKind::CrossesDevices,
                "expected a genuine cross-device boundary"
            );
        }

        let (tx, rx) = std::sync::mpsc::channel();
        let (thread_src, thread_dst) = (src.clone(), dst.clone());
        std::thread::spawn(move || {
            let opts = hjkl_fs::WriteOptions::default();
            let result = if real_exdev {
                // `rename` fails with `CrossesDevices` here, so this really does
                // take the fallback arm.
                hjkl_fs::move_atomic(&thread_src, &thread_dst, &opts)
            } else {
                hjkl_fs::copy_dir_atomic(&thread_src, &thread_dst, &opts)
            };
            let _ = tx.send(result.map_err(|e| e.kind()));
        });

        let outcome = rx
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("moving a tree containing a fifo hung — `fs::copy` blocks on a fifo forever");
        assert_eq!(
            outcome,
            Err(std::io::ErrorKind::Unsupported),
            "a fifo in the tree must be refused, not copied"
        );

        // A refused move loses nothing and leaves no partial destination.
        assert_eq!(
            std::fs::read_to_string(src.join("sub/file.txt")).unwrap(),
            "data",
            "source must survive a refused move"
        );
        assert!(
            std::fs::symlink_metadata(src.join("pipe")).is_ok(),
            "the fifo itself must still be there"
        );
        assert!(!dst.exists(), "no partial destination may be left behind");
    }
}
