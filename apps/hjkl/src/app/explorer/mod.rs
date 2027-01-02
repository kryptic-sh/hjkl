//! File-explorer as a real read-only buffer window (#55) — Neovim neo-tree/oil style.
//!
//! The tree **model** (`ExplorerTree`: root, expanded set, flat node list) is
//! kept from the previous implementation. `render_text` produces the buffer
//! text and a line→node map. Everything else (custom render, key handler,
//! focus flag, scroll, selection, mouse zone) is gone — the engine provides
//! those for free because the explorer is now a real left window in the layout
//! tree.

pub mod apply;
mod fs_steps;
mod git;
mod pane;
pub mod reconcile;
mod render;
#[cfg(test)]
mod tests;
mod tree;

use std::path::{
    Path,
    PathBuf,
};

pub use git::git_status_priority;
pub use pane::ExplorerPane;
pub use render::{
    ExplorerRenderCache,
    ExplorerRenderData,
};
pub use tree::{
    ExplorerNode,
    ExplorerTree,
};

// ── App methods ────────────────────────────────────────────────────────────────

use hjkl_vim::VimEditorExt;

impl super::App {
    /// Current slot index of the ACTIVE TAB's explorer scratch buffer.
    ///
    /// Derived from the pane's window rather than by scanning slots for
    /// [`BufKind::Explorer`](super::BufKind::Explorer): explorers are per-tab
    /// (#63 Phase 3), so two tabs with the explorer open mean two explorer
    /// slots and a scan would pick whichever comes first — silently rewriting
    /// the other tab's tree. `BufKind` answers "is this slot an explorer?",
    /// never "*which* explorer"; that question only the owning pane's window
    /// can answer. The window's `slot` field stays right across the slot
    /// re-indexing that `:bd`/`:bn` cause.
    fn explorer_slot_idx(&self) -> Option<usize> {
        let win_id = self.tabs[self.active_tab].explorer.as_ref()?.win_id;
        self.windows.get(win_id)?.as_ref().map(|w| w.slot)
    }

    /// Rebuild the explorer buffer text (after expand/collapse). Keeps the
    /// cursor row on the same path when possible.
    ///
    /// This is a full structural reset: it calls `set_content` (which clears
    /// undo history) and then syncs `baseline` and `last_reconcile_gen` so
    /// the next reconcile starts from the new content — not from the
    /// pre-toggle state. Undo across a fold-toggle is not expected.
    pub(crate) fn explorer_rebuild_buffer(&mut self) {
        let Some(slot_idx) = self.explorer_slot_idx() else {
            return;
        };
        let (text, win_id) = match self.tabs[self.active_tab].explorer.as_ref() {
            Some(ep) => (ep.tree.render_text(), ep.win_id),
            None => return,
        };
        // Stash the path currently under cursor before we rebuild.
        let prev_row = self.window_cursor(win_id).0;
        let prev_path = self.tabs[self.active_tab]
            .explorer
            .as_ref()
            .and_then(|ep| ep.tree.nodes.get(prev_row))
            .map(|n| n.path.clone());

        // Write new content directly (bypasses readonly guard intentionally).
        // set_content clears undo/redo — correct for structural nav (toggle/root).
        self.slots[slot_idx].set_content(&text);
        self.slots[slot_idx].snapshot_saved();
        let _ = self.slots[slot_idx].take_content_edits();
        let _ = self.slots[slot_idx].take_content_reset();

        // Apply folds derived from the current `expanded` set so collapsed dirs
        // hide their subtrees. Must happen after set_content so row indices are
        // correct for the new text. `set_folds` is idempotent when unchanged.
        let folds = self.tabs[self.active_tab]
            .explorer
            .as_ref()
            .map(|ep| ep.tree.compute_folds())
            .unwrap_or_default();
        self.slots[slot_idx].buffer_mut().set_folds(&folds);
        self.sync_explorer_window_folds();

        // Sync the baseline from the freshly-rendered tree so the next
        // reconcile diffs against the post-toggle state. Also update
        // last_reconcile_gen to the new dirty_gen so the structural reset
        // doesn't trigger a spurious reconcile.
        let new_baseline = self.tabs[self.active_tab]
            .explorer
            .as_ref()
            .map(|ep| ep.tree.baseline())
            .unwrap_or_default();
        let new_gen = self.slots[slot_idx].buffer().dirty_gen();
        if let Some(ep) = self.tabs[self.active_tab].explorer.as_mut() {
            ep.baseline = new_baseline;
            ep.last_reconcile_gen = new_gen;
        }

        // Try to keep cursor on the same path.
        let new_row = if let Some(ref p) = prev_path {
            self.tabs[self.active_tab]
                .explorer
                .as_ref()
                .and_then(|ep| ep.tree.nodes.iter().position(|n| &n.path == p))
                .unwrap_or(prev_row)
        } else {
            prev_row
        };
        let clamped = new_row.min(
            self.tabs[self.active_tab]
                .explorer
                .as_ref()
                .map_or(0, |ep| ep.tree.nodes.len().saturating_sub(1)),
        );
        self.set_explorer_window_cursor(clamped, 0, None);
    }

    /// Take the app's trash registry, with the active pane's trash root.
    fn take_explorer_trash(&mut self) -> (Vec<(String, PathBuf)>, hjkl_app::trash::TrashRoot) {
        let trash_root = self.tabs[self.active_tab]
            .explorer
            .as_ref()
            .map(|ep| ep.trash_root.clone())
            .unwrap_or_default();
        (std::mem::take(&mut self.explorer_trash), trash_root)
    }

    /// When the explorer is open and in Normal mode and the buffer has changed
    /// since the last reconcile, diff the buffer against the pane's explicit
    /// `baseline` and apply the resulting filesystem ops.
    ///
    /// **Git-aware rebuild model**: after applying ops the tree is rebuilt from
    /// disk + git so that tracked-but-deleted files reappear in red
    /// (git WT_DELETED injection). The buffer is fully reset via
    /// `explorer_rebuild_buffer` → `set_content`, which clears vim's undo
    /// stack. Explicit undo/redo is provided by the pane's `undo_stack` /
    /// `redo_stack` journal (see [`App::explorer_undo`] /
    /// [`App::explorer_redo`]).
    pub(crate) fn maybe_reconcile_explorer(&mut self) {
        use hjkl_engine::VimMode;

        // Nothing to do if the explorer is not open.
        if self.tabs[self.active_tab].explorer.is_none() {
            return;
        }

        // Find the explorer slot index.
        let Some(slot_idx) = self.explorer_slot_idx() else {
            return;
        };

        // Must be in Normal mode — don't reconcile mid-edit. The mode lives on
        // the explorer window's editor (#151 Phase D). When no window editor
        // exists yet (e.g. unit tests that drive the explorer without running
        // the reconcile tick — #151 Stage 2b: there's no slot-level editor to
        // fall back to anymore), default to Normal — an editor that was never
        // dispatched is always at rest in Normal mode, which is exactly what
        // the old slot-bridge-editor fallback always read too.
        let vim_mode = self.tabs[self.active_tab]
            .explorer
            .as_ref()
            .and_then(|e| self.window_editors.get(&e.win_id))
            .map_or(VimMode::Normal, |ed| ed.vim_mode());
        if vim_mode != VimMode::Normal {
            return;
        }

        // Read the buffer's current dirty_gen.
        let cur_gen = self.slots[slot_idx].buffer().dirty_gen();

        // Guard: nothing changed since last reconcile.
        let last_gen = self.tabs[self.active_tab]
            .explorer
            .as_ref()
            .map_or(0, |ep| ep.last_reconcile_gen);
        if cur_gen == last_gen {
            return;
        }

        // Clone what we need out of the tab's explorer pane before borrowing
        // self mutably.
        let (baseline, text, root) = {
            let ep = self.tabs[self.active_tab].explorer.as_ref().unwrap();
            let baseline = ep.baseline.clone();
            let text = self.slots[slot_idx].buffer().as_string();
            let root = ep.tree.root.clone();
            (baseline, text, root)
        };

        let ops = self::reconcile::reconcile(&baseline, &text, &root);

        if ops.is_empty() {
            // No fs changes. But the buffer may still hold cosmetic cruft that
            // parsed to nothing — most commonly a stray blank line left by
            // `o<Esc>` / `O<Esc>` (open-line with no name typed). If the text no
            // longer matches the tree's canonical render, rebuild to normalize
            // it away; otherwise just advance the gen (a pure cursor move on
            // unchanged content).
            let canonical = self.tabs[self.active_tab]
                .explorer
                .as_ref()
                .map(|ep| ep.tree.render_text())
                .unwrap_or_default();
            if text != canonical {
                self.explorer_rebuild_buffer(); // also syncs baseline + gen
            } else if let Some(ep) = self.tabs[self.active_tab].explorer.as_mut() {
                ep.last_reconcile_gen = cur_gen;
            }
            return;
        }

        // Take the trashed registry out so we can mutate it, and copy the trash
        // root out with it.
        let (mut trashed, trash_root) = self.take_explorer_trash();

        let (newly_created, applied, errors) =
            self::apply::apply_ops(&ops, &mut trashed, &trash_root);

        // Paths produced by this transaction (created / pasted-moved / renamed
        // destinations) — used below to land the cursor on the result (the
        // topmost when several), e.g. moving onto a pasted file.
        let result_paths: Vec<PathBuf> = {
            use self::apply::AppliedOp;
            applied
                .iter()
                .filter_map(|op| match op {
                    AppliedOp::Created(p) => Some(p.clone()),
                    AppliedOp::Restored { to, .. } => Some(to.clone()),
                    AppliedOp::Renamed { to, .. } => Some(to.clone()),
                    AppliedOp::MadeDir(_) | AppliedOp::Trashed { .. } => None,
                })
                .collect()
        };

        // Put the trashed registry back.
        self.explorer_trash = trashed;

        // A create that took its content from the trash looks like any other,
        // so say which did.
        for op in &applied {
            if let self::apply::AppliedOp::Restored { to, .. } = op
                && let Some(name) = to.file_name()
            {
                self.bus.info(format!(
                    "restored {} from the trash",
                    name.to_string_lossy()
                ));
            }
        }

        // Toast any errors, after the restores: only the newest messages are on
        // screen, and errors come last to stay visible.
        for err in &errors {
            self.bus.error(format!("explorer: {err}"));
        }

        // Keep open buffers consistent with what just happened on disk:
        // renamed files/dirs retarget their slots, trashed files flag theirs.
        self.retarget_slots_after_fs_ops(&applied);

        // Push to undo stack if ops actually happened; clear redo stack.
        if !applied.is_empty()
            && let Some(ep) = self.tabs[self.active_tab].explorer.as_mut()
        {
            ep.undo_stack.push(applied);
            ep.redo_stack.clear();
        }

        // Reveal newly-created nested items: expand the ancestor directories of
        // every result path so a multi-level create (`somedir/test.txt`) shows
        // the new leaf rather than leaving `somedir` collapsed. Walk each result
        // path's parents up to (and including) the root.
        if let Some(ep) = self.tabs[self.active_tab].explorer.as_mut() {
            let root = ep.tree.root.clone();
            for p in &result_paths {
                if !p.starts_with(&root) {
                    continue;
                }
                let mut dir = p.parent();
                while let Some(d) = dir {
                    ep.tree.set_expanded(d, true);
                    if d == root {
                        break;
                    }
                    dir = d.parent();
                }
            }
        }

        // Rebuild the tree from disk + git so that tracked-but-deleted files
        // appear as red nodes (WT_DELETED injection in push_children).
        if let Some(ep) = self.tabs[self.active_tab].explorer.as_mut() {
            ep.tree.rebuild();
        }
        // Reset the buffer content from the freshly-rebuilt tree and sync
        // baseline + last_reconcile_gen so the next tick is a no-op.
        self.explorer_rebuild_buffer();
        // Refresh git colors after rebuild.
        self.recompute_explorer_git_base();

        // Land the cursor on the transaction result (topmost created/pasted/
        // renamed path), overriding the sticky-cursor restore — so after a
        // paste you're on the pasted file.
        if !result_paths.is_empty() {
            let target = self.tabs[self.active_tab].explorer.as_ref().and_then(|ep| {
                ep.tree
                    .nodes
                    .iter()
                    .position(|n| result_paths.contains(&n.path))
                    .map(|row| (ep.win_id, row))
            });
            if let Some((_win_id, row)) = target {
                self.set_explorer_window_cursor(row, 0, None);
            }
        }

        // Spawn a background buffer for each newly-created file WITHOUT focusing
        // it — `open_new_slot` just builds the slot (no window/focus change), so
        // a long restructure session stays in the explorer. Skip files already
        // open in a slot.
        for path in newly_created {
            let already = self
                .slots
                .iter()
                .any(|s| s.filename.as_deref() == Some(path.as_path()));
            if !already && let Ok(idx) = self.open_new_slot(path) {
                self.check_and_arm_opened_slot(idx);
            }
        }
    }

    /// After a reconcile transaction touched disk, keep open buffers
    /// consistent with it:
    /// - `Renamed{from,to}`: any slot whose file IS `from`, or lives UNDER a
    ///   renamed directory `from`, is retargeted to the rebased path — so the
    ///   next `:w` writes the new location instead of silently recreating the
    ///   old path (which would fork the file).
    /// - `Trashed{original,..}`: a slot open on the trashed path (or under a
    ///   trashed directory) keeps its buffer + content and is flagged
    ///   [`super::DiskState::DeletedOnDisk`] with a one-shot warning —
    ///   mirroring the fs-watch/checktime delete path. An explicit `:w`
    ///   re-creates the file (vim semantics for an externally-deleted file).
    ///
    /// Ops are processed in journal order so multi-step transactions (the
    /// temp hop `a→tmp, b→a, tmp→b` of a name swap) resolve each slot to its
    /// correct final path.
    fn retarget_slots_after_fs_ops(&mut self, applied: &[self::apply::AppliedOp]) {
        use self::apply::AppliedOp;
        let mut any_rename = false;
        for op in applied {
            match op {
                AppliedOp::Renamed { from, to } => {
                    // Component-wise prefix match (Path::strip_prefix), NOT a
                    // string prefix — renaming dir `d` must rebase `d/inner.txt`
                    // but never the sibling `dx.txt`.
                    let targets: Vec<(usize, PathBuf)> = self
                        .slots
                        .iter()
                        .enumerate()
                        .filter_map(|(i, s)| {
                            if s.is_explorer() {
                                return None;
                            }
                            let p = s.filename.as_deref()?;
                            let rel = super::canon_for_match(p)
                                .strip_prefix(from)
                                .ok()?
                                .to_path_buf();
                            let new_path = if rel.as_os_str().is_empty() {
                                to.clone()
                            } else {
                                to.join(rel)
                            };
                            Some((i, new_path))
                        })
                        .collect();
                    for (i, new_path) in targets {
                        self.retarget_slot_file(i, new_path);
                        any_rename = true;
                    }
                }
                AppliedOp::Trashed { original, .. } => {
                    for i in 0..self.slots.len() {
                        if self.slots[i].is_explorer() {
                            continue;
                        }
                        let Some(p) = self.slots[i].filename.clone() else {
                            continue;
                        };
                        if super::canon_for_match(&p).strip_prefix(original).is_err() {
                            continue;
                        }
                        // Keep the buffer + content; flag + warn once — the
                        // same treatment checktime gives an external delete.
                        let prev = self.slots[i].disk_state;
                        self.slots[i].disk_state = super::DiskState::DeletedOnDisk;
                        if prev != super::DiskState::DeletedOnDisk {
                            self.bus.warn(format!(
                                "W: \"{}\" deleted on disk (moved to trash)",
                                p.display()
                            ));
                        }
                    }
                }
                _ => {}
            }
        }
        if any_rename {
            // Watch the new parent dirs / drop watches on the old ones.
            self.fs_watch_sync();
        }
    }

    /// Point slot `idx` at `new_path`, migrating every piece of state that
    /// hangs off the filename — the same set `:saveas` (`save_slot` with a
    /// new path) maintains, plus the pieces armed at open time:
    /// - LSP: `didClose` the old URI before the identity changes, `didOpen`
    ///   the new one after (the detach/attach pair `restart_lsp` uses).
    /// - swap: remove the old path's swap file, derive + re-arm the new one.
    /// - `"%` register, git re-probe, the name of the disk baseline.
    /// - syntax: re-detect the language (the extension may have changed).
    pub(super) fn retarget_slot_file(&mut self, idx: usize, new_path: PathBuf) {
        self.lsp_detach_buffer(idx);

        self.slots[idx].filename = Some(new_path.clone());
        self.swap_on_rename(idx, &new_path);
        self.slots[idx].git_repo_present = None; // re-probe for new path
        // `%` register — session-shared Arc, same one every editor (window or
        // otherwise) is wired to, so writing it directly needs no live editor
        // (#151 Stage 2b).
        self.registers
            .lock()
            .unwrap()
            .set_filename(Some(new_path.to_string_lossy().into_owned()));
        if let Some(disk) = self.slots[idx].disk.as_mut() {
            disk.renamed_to(&new_path);
        }

        // Language may change with the extension (`notes.txt` → `notes.rs`).
        // Content is unchanged by a rename, so the buffer is the content
        // source for the seam — an extensionless target with a shebang or
        // modeline `ft=` detects correctly too.
        let content = self.slots[idx].buffer().content_joined();
        self.redetect_language_for_slot(idx, &content);
        if idx == self.focused_slot_idx() {
            self.pending_recompute = true;
        }

        self.lsp_attach_buffer(idx);
    }

    fn rebuild_explorer_after_transaction(&mut self) {
        if let Some(ep) = self.tabs[self.active_tab].explorer.as_mut() {
            ep.tree.rebuild();
        }
        self.explorer_rebuild_buffer();
        self.recompute_explorer_git_base();
    }

    /// Undo the last explorer filesystem transaction.
    ///
    /// Pops one entry from `undo_stack`, reverses it on disk via
    /// [`self::apply::revert_ops`], pushes the redo journal, if
    /// any step could be reversed, onto `redo_stack`, and rebuilds the buffer
    /// so the tree reflects the reverted state. Returns `true` when something
    /// was undone.
    ///
    /// After this call `last_reconcile_gen` matches the new buffer gen so the
    /// subsequent `maybe_reconcile_explorer` tick is a no-op.
    pub(crate) fn explorer_undo(&mut self) -> bool {
        // Pop the top transaction from the undo stack.
        let txn = {
            let Some(ep) = self.tabs[self.active_tab].explorer.as_mut() else {
                return false;
            };
            match ep.undo_stack.pop() {
                Some(t) => t,
                None => return false,
            }
        };

        // Take the trashed registry (and the trash root alongside it).
        let (mut trashed, trash_root) = self.take_explorer_trash();

        let (redo_journal, errors) = self::apply::revert_ops(&txn, &mut trashed, &trash_root);

        // Put the trashed registry back and push to redo stack.
        self.explorer_trash = trashed;
        if let Some(ep) = self.tabs[self.active_tab].explorer.as_mut()
            && !redo_journal.is_empty()
        {
            ep.redo_stack.push(redo_journal);
        }

        for err in &errors {
            self.bus.error(format!("explorer undo: {err}"));
        }

        // Rebuild tree + buffer from disk + git.
        self.rebuild_explorer_after_transaction();

        true
    }

    /// Redo the last undone explorer filesystem transaction.
    ///
    /// Pops one entry from `redo_stack`, re-applies it via
    /// [`self::apply::apply_applied`], pushes the new applied
    /// journal back onto `undo_stack`, and rebuilds the buffer.
    pub(crate) fn explorer_redo(&mut self) {
        // Pop the top transaction from the redo stack.
        let redo_txn = {
            let Some(ep) = self.tabs[self.active_tab].explorer.as_mut() else {
                return;
            };
            match ep.redo_stack.pop() {
                Some(t) => t,
                None => return,
            }
        };

        // Take the trashed registry (and the trash root alongside it).
        let (mut trashed, trash_root) = self.take_explorer_trash();

        let (_newly_created, new_applied, errors) =
            self::apply::apply_applied(&redo_txn, &mut trashed, &trash_root);

        // Put the trashed registry back and push to undo stack.
        self.explorer_trash = trashed;
        if let Some(ep) = self.tabs[self.active_tab].explorer.as_mut()
            && !new_applied.is_empty()
        {
            ep.undo_stack.push(new_applied);
        }

        for err in &errors {
            self.bus.error(format!("explorer redo: {err}"));
        }

        // Rebuild tree + buffer from disk + git.
        self.rebuild_explorer_after_transaction();
    }

    /// Enter/l/o on the explorer: toggle dir or open file.
    pub(crate) fn explorer_activate(&mut self) {
        // Determine the cursor row in the explorer window (its own editor).
        let cursor_row = {
            let wid = self.tabs[self.active_tab].explorer.as_ref().unwrap().win_id;
            self.window_cursor(wid).0
        };

        // Get the node at cursor.
        let node = self.tabs[self.active_tab]
            .explorer
            .as_ref()
            .and_then(|ep| ep.tree.nodes.get(cursor_row))
            .cloned();

        let Some(node) = node else { return };

        if node.is_dir {
            // Lazy expand/collapse: flip the dir's `expanded` state and rebuild.
            // Expanding reads that dir's one level from disk (instant); collapsing
            // drops its subtree from `nodes`. `explorer_rebuild_buffer` re-renders
            // and keeps the cursor on this dir's path.
            let path = node.path;
            if let Some(ref mut ep) = self.tabs[self.active_tab].explorer {
                let now = ep.tree.is_expanded(&path);
                ep.tree.set_expanded(&path, !now);
                ep.tree.rebuild();
            }
            self.explorer_rebuild_buffer();
        } else {
            // File: open in a regular editor window (prefers the last one
            // the user focused — see `editor_target_window`).
            self.focus_editor_window_for_open();
            let s = Self::explorer_open_path(&node.path);
            // Suppress the `"file" NL` open toast — opening from the tree is an
            // explicit action and the buffer visibly changes.
            self.suppress_open_notice = true;
            self.do_edit(&s, false);
            self.suppress_open_notice = false;
        }
    }

    /// `o`/`O` when the cursor is on a DIRECTORY: create the new entry as a
    /// CHILD of that dir (not a sibling). Opens the dir's fold so the new line
    /// sits right under it, runs the normal open-line-below, then indents the
    /// fresh line to child depth so reconcile resolves the parent to this dir.
    /// Returns `false` (not handled) when the cursor isn't on a directory — the
    /// caller then lets the normal `o`/`O` create a sibling.
    pub(crate) fn explorer_open_in_dir(&mut self) -> bool {
        let node = match self.explorer_cursor_node() {
            Some(n) if n.is_dir => n,
            _ => return false,
        };
        let Some(_slot_idx) = self.explorer_slot_idx() else {
            return false;
        };
        // Expand the dir (lazy-load its one level) so the new line lands as its
        // first child, then re-render. If already expanded this is a cheap
        // re-read. `explorer_rebuild_buffer` keeps the cursor on the dir row.
        if let Some(ref mut ep) = self.tabs[self.active_tab].explorer
            && !ep.tree.is_expanded(&node.path)
        {
            ep.tree.set_expanded(&node.path, true);
            ep.tree.rebuild();
        }
        self.explorer_rebuild_buffer();
        // Open a line below + enter insert (autoindent copies the dir's indent).
        // Dispatch to the focused window's editor (#151 Phase D / #252) — that's
        // the one render + reconcile read; the slot editor is just a content
        // bridge and is never the dispatched editor.
        hjkl_vim_tui::handle_key(
            self.active_editor_mut(),
            &ttyr::event::KeyEvent::new(
                ttyr::event::KeyCode::Char('o'),
                ttyr::event::KeyModifiers::NONE,
            ),
        );
        // Indent the new line to CHILD depth (dir.depth + 1) so reconcile nests
        // it under this dir. Pad from the current cursor column (robust whether
        // or not autoindent already copied the dir's indent).
        let target_col = (node.depth + 1) * 2 + 2;
        let col = self.active_editor().cursor().1;
        if col < target_col {
            let pad = " ".repeat(target_col - col);
            self.active_editor_mut().insert_str(&pad);
        }
        true
    }

    /// `p` when the cursor is on a DIRECTORY: paste the cut/yanked tree lines
    /// INSIDE that dir (re-indented as its children) so `dd` a dir/file then
    /// `p` on another dir MOVES the entry into it. The pasted lines have their
    /// `<US><id>` tails stripped, so reconcile treats them as fresh creates —
    /// files are restored from trash by name (contents preserved), making the
    /// whole thing a real move.
    ///
    /// Returns `false` (not handled) when the cursor isn't on a directory or the
    /// register isn't a linewise tree block — the caller then runs the normal
    /// sibling paste.
    pub(crate) fn explorer_paste_in_dir(&mut self) -> bool {
        use self::reconcile::ID_SEP;
        // Guard: explorer slot must exist. Editing goes through the focused
        // window's editor (#151 Phase D / #252), not the slot bridge.
        if self.explorer_slot_idx().is_none() {
            return false;
        }
        let cursor_row = self.active_editor().cursor().0;
        // Node under the editor cursor must be a directory.
        let node = match self.tabs[self.active_tab]
            .explorer
            .as_ref()
            .and_then(|ep| ep.tree.nodes.get(cursor_row))
            .cloned()
        {
            Some(n) if n.is_dir => n,
            _ => return false,
        };

        // Register must hold a linewise tree block (from `dd`/`yy` of rows).
        let slot = self.active_editor().with_registers(|r| r.unnamed.clone());
        if !slot.linewise || slot.text.trim().is_empty() {
            return false;
        }

        // Strip the id tail from each line + drop blanks.
        let lines: Vec<String> = slot
            .text
            .trim_end_matches('\n')
            .split('\n')
            .map(|l| l.split(ID_SEP).next().unwrap_or(l).to_string())
            .filter(|l| !l.trim().is_empty())
            .collect();
        if lines.is_empty() {
            return false;
        }

        // Re-indent so the block's shallowest line becomes a child of this dir
        // (depth+1); deeper lines keep their relative offset.
        let min_indent = lines
            .iter()
            .map(|l| l.len() - l.trim_start_matches(' ').len())
            .min()
            .unwrap_or(0);
        let target_indent = (node.depth + 1) * 2 + 2;
        let delta = target_indent as isize - min_indent as isize;
        let block: String = lines
            .iter()
            .map(|l| {
                let cur = l.len() - l.trim_start_matches(' ').len();
                let new_indent = (cur as isize + delta).max(0) as usize;
                format!("{}{}", " ".repeat(new_indent), &l[cur..])
            })
            .collect::<Vec<_>>()
            .join("\n");

        // Expand the dir (lazy-load its one level) so the paste lands as visible
        // children right after the dir line, not after a collapsed subtree.
        if let Some(ref mut ep) = self.tabs[self.active_tab].explorer
            && !ep.tree.is_expanded(&node.path)
        {
            ep.tree.set_expanded(&node.path, true);
            ep.tree.rebuild();
        }
        // `explorer_rebuild_buffer` keeps the editor cursor on the dir's row, so
        // `paste_after` below targets the dir's first-child position.
        self.explorer_rebuild_buffer();

        // Install the re-indented, id-less block as a linewise register and
        // paste below the dir line.
        self.active_editor_mut().with_registers_mut(|r| {
            r.unnamed = hjkl_engine::Slot {
                text: block,
                linewise: true,
                ..Default::default()
            };
        });
        self.active_editor_mut().paste_after(1);
        true
    }

    // NOTE: window targeting for opens lives on `App` now —
    // `editor_target_window` / `focus_editor_window_for_open` (focus.rs)
    // replaced the old `nearest_non_explorer_window`, adding last-focused
    // preference and cmdline-window exclusion.

    // ── Cursor-node helpers ───────────────────────────────────────────────────

    /// Return the node currently under the explorer cursor.
    fn explorer_cursor_node(&self) -> Option<ExplorerNode> {
        let ep = self.tabs[self.active_tab].explorer.as_ref()?;
        let row = self.window_cursor(ep.win_id).0;
        ep.tree.nodes.get(row).cloned()
    }

    /// Path string for an open action (`:edit`/`:split`/… or the direct open
    /// helpers). Relative to the cwd when the file is under it (so buffer
    /// names match normally-opened files instead of showing absolute paths in
    /// the picker / buffer line), else absolute.
    fn explorer_open_path(path: &Path) -> String {
        if let Ok(cwd) = std::env::current_dir()
            && let Ok(rel) = path.strip_prefix(&cwd)
        {
            return rel.to_string_lossy().into_owned();
        }
        path.to_string_lossy().into_owned()
    }

    // ── Refresh / hidden / root ───────────────────────────────────────────────

    /// Toggle dotfile visibility and rebuild.
    pub(crate) fn explorer_toggle_hidden(&mut self) {
        if let Some(ref mut ep) = self.tabs[self.active_tab].explorer {
            ep.tree.toggle_hidden();
        }
        self.explorer_rebuild_buffer();
    }

    /// Toggle git-ignore honoring (show/hide ignored entries) and rebuild.
    pub(crate) fn explorer_toggle_gitignore(&mut self) {
        if let Some(ref mut ep) = self.tabs[self.active_tab].explorer {
            ep.tree.toggle_gitignore();
        }
        self.explorer_rebuild_buffer();
    }

    /// Move the tree root up to its parent directory.
    pub(crate) fn explorer_root_up(&mut self) {
        let parent = self.tabs[self.active_tab]
            .explorer
            .as_ref()
            .and_then(|ep| ep.tree.root.parent().map(|p| p.to_path_buf()));
        if let Some(parent) = parent {
            if let Some(ref mut ep) = self.tabs[self.active_tab].explorer {
                ep.tree.set_root(parent);
            }
            self.explorer_rebuild_buffer();
        }
    }

    // ── Open modes ───────────────────────────────────────────────────────────

    /// Open the file under cursor in a horizontal split.
    pub(crate) fn explorer_open_split(&mut self) {
        let node = match self.explorer_cursor_node() {
            Some(n) if !n.is_dir => n,
            _ => return,
        };
        self.focus_editor_window_for_open();
        let s = Self::explorer_open_path(&node.path);
        self.do_split(&s);
    }

    /// Open the file under cursor in a vertical split.
    pub(crate) fn explorer_open_vsplit(&mut self) {
        let node = match self.explorer_cursor_node() {
            Some(n) if !n.is_dir => n,
            _ => return,
        };
        self.focus_editor_window_for_open();
        let s = Self::explorer_open_path(&node.path);
        self.do_vsplit(&s);
    }

    /// Open the file under cursor in a new tab.
    pub(crate) fn explorer_open_tab(&mut self) {
        let node = match self.explorer_cursor_node() {
            Some(n) if !n.is_dir => n,
            _ => return,
        };
        let s = Self::explorer_open_path(&node.path);
        self.do_tabnew(&s);
    }

    /// Route an explorer [`AppAction`](crate::keymap_actions::AppAction) to the
    /// corresponding `explorer_*` method. Called from `dispatch_action` when the
    /// match arm groups all `Explorer*` variants together.
    pub(crate) fn dispatch_explorer_action(&mut self, action: crate::keymap_actions::AppAction) {
        use crate::keymap_actions::AppAction;
        match action {
            AppAction::ExplorerActivate => self.explorer_activate(),
            AppAction::ExplorerOpenSplit => self.explorer_open_split(),
            AppAction::ExplorerOpenVsplit => self.explorer_open_vsplit(),
            AppAction::ExplorerOpenTab => self.explorer_open_tab(),
            AppAction::ExplorerRootUp => self.explorer_root_up(),
            AppAction::ExplorerToggleHidden => self.explorer_toggle_hidden(),
            AppAction::ExplorerToggleGitignore => self.explorer_toggle_gitignore(),
            AppAction::ExplorerGitStageToggle => self.explorer_git_stage_toggle(),
            AppAction::ExplorerGitDiscard => self.explorer_git_discard(),
            AppAction::ExplorerGitCommit => self.explorer_git_commit(),
            _ => {}
        }
    }
}
