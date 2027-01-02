//! Crash recovery of unsaved text from swap files.

use std::path::{
    Path,
    PathBuf,
};

use hjkl_app::swap::{
    self,
    SwapRoot,
};

use super::App;
use super::swap_owner::{
    canonical_swap_target,
    remove_owned_swap_file,
};
use super::types::{
    SwapOwnership,
    SwapState,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryOutcome {
    Prompted,
    Recovered,
    LiveLocked,
    None,
}

/// Pending crash-recovery prompt state (issue #185).
///
/// Set when a file is opened that has a swap file newer than the on-disk
/// content.  Key presses route to [`App::handle_recovery_key`] while this
/// is `Some`.
pub struct PendingRecovery {
    /// The loaded swap header.
    pub header: hjkl_app::swap::SwapHeader,
    /// The swap body text.
    pub body: String,
    /// The v3 undo section (serialized undo tree + live current node), if the
    /// swap carried one. Installed on `y` so `:recover` restores undo/redo, not
    /// just the text. `None` ⇒ content-only.
    pub undo: Option<hjkl_app::swap::SwapUndo>,
    /// Buffer whose content should be replaced on `y`.
    pub buffer_id: u64,
    /// Human-readable relative time string for the prompt ("42s ago", "3m ago", …).
    pub written_ago: String,
    /// Path to the swap file on disk that triggered this prompt.
    pub swap_path: PathBuf,
}

impl App {
    /// Load any orphan scratch swaps from `dir` into recovered unnamed buffers.
    pub(crate) fn recover_orphan_scratch_buffers_from(&mut self, dir: &Path) -> usize {
        let candidates: Vec<PathBuf> = swap::scan_orphan_scratch_swaps_in(dir)
            .into_iter()
            .map(|o| o.swap_path)
            .collect();
        if candidates.is_empty() {
            return 0;
        }

        let mut n = 0usize;
        for swap_path in candidates {
            let recovered = hjkl_fs::with_lock_exclusive(&swap_path, || {
                Ok(self.recover_one_orphan_locked(dir, &swap_path))
            })
            .unwrap_or(false);
            if recovered {
                n += 1;
            }
        }
        if n == 0 {
            return 0;
        }

        self.bus.info(format!(
            "Recovered {n} unsaved buffer(s) from a previous session"
        ));
        n
    }

    /// Recover a single orphan scratch swap while holding its exclusive lock.
    /// Writes this process's own scratch swap BEFORE deleting the old orphan
    /// so a second crash never loses the recovered text.
    fn recover_one_orphan_locked(&mut self, swap_dir: &Path, swap_path: &Path) -> bool {
        use hjkl_buffer::View;

        let Some(orphan) = swap::orphan_scratch_at(swap_path) else {
            return false;
        };

        let new_id = self.next_buffer_id;
        self.next_buffer_id += 1;
        let mut view = View::new();
        let stripped = orphan.body.strip_suffix('\n').unwrap_or(&orphan.body);
        hjkl_engine::BufferEdit::replace_all(&mut view, stripped);

        if let Some(u) = &orphan.undo {
            view.install_recovered_undo_tree(&u.tree, u.current_seq);
        }

        let (row, col) = orphan.header.cursor;
        let clamped = view.clamp_position(hjkl_buffer::Position::new(row as usize, col as usize));
        view.set_cursor(clamped);

        let mut slot = super::BufferSlot::new(new_id, view, self.settings_from_config());
        slot.mark_unsaved();
        self.slots.push(slot);
        let new_idx = self.slots.len() - 1;

        if !self.swapfile_enabled {
            let _ = swap::remove_swap(swap_path);
            return true;
        }

        let target_root = SwapRoot::At(swap_dir.to_path_buf());
        let new_scratch_path =
            match swap::scratch_swap_path_in(&target_root, std::process::id(), new_id) {
                Ok(p) => p,
                Err(e) => {
                    tracing::warn!(err = %e, "scratch_swap_path failed for recovered orphan");
                    return true;
                }
            };

        if self.write_swap_contents(new_idx, &new_scratch_path, true, None) {
            let current_gen = self.slots[new_idx].buffer().dirty_gen();
            self.slots[new_idx].swap = SwapState {
                ownership: SwapOwnership::Scratch {
                    path: new_scratch_path,
                },
                last_flushed_gen: Some(current_gen),
                declined_file_swap: None,
            };
            let _ = swap::remove_swap(swap_path);
        }
        true
    }

    /// Scan `self.swap_root` for orphan scratch buffers.
    pub(crate) fn recover_orphan_scratch_buffers(&mut self) -> usize {
        match self.swap_root.dir() {
            Ok(d) => self.recover_orphan_scratch_buffers_from(&d),
            Err(_) => 0,
        }
    }

    /// Check recovery for a newly opened slot and arm its PID-lock swap when
    /// no recovery prompt is pending.
    pub(crate) fn check_and_arm_opened_slot(&mut self, slot_idx: usize) -> RecoveryOutcome {
        let outcome = self.check_recovery_on_open_inner(slot_idx, false);
        if outcome != RecoveryOutcome::Prompted {
            self.arm_swap_on_open(slot_idx);
        }
        outcome
    }

    /// Check whether opening `slot_idx` hits a live lock or recoverable swap.
    pub(crate) fn check_recovery_on_open(&mut self, slot_idx: usize) -> bool {
        matches!(
            self.check_recovery_on_open_inner(slot_idx, false),
            RecoveryOutcome::Prompted
        )
    }

    fn check_recovery_on_open_inner(&mut self, slot_idx: usize, force: bool) -> RecoveryOutcome {
        if !self.swap_recovery {
            // Only a script App (`--headless`) skips swap recovery; `-n`
            // leaves `swap_recovery` on and only stops writing swaps, so a
            // live-locked file still opens read-only there.
            return RecoveryOutcome::None;
        }
        let Some(swap_path) = self.slots[slot_idx].swap.path().cloned() else {
            return RecoveryOutcome::None;
        };
        self.check_recovery_at(slot_idx, force, &swap_path)
    }

    /// Force recovery against a specific `swap_path` (e.g. a declined file swap).
    pub(crate) fn force_recovery_at(
        &mut self,
        slot_idx: usize,
        swap_path: &Path,
    ) -> RecoveryOutcome {
        self.check_recovery_at(slot_idx, true, swap_path)
    }

    fn check_recovery_at(
        &mut self,
        slot_idx: usize,
        force: bool,
        swap_path: &Path,
    ) -> RecoveryOutcome {
        let Some(filename) = self.slots[slot_idx].filename.clone() else {
            return RecoveryOutcome::None;
        };
        let canonical = canonical_swap_target(&filename);
        if !force && self.other_slot_owns_canonical(slot_idx, &canonical) {
            self.slots[slot_idx].swap.ownership = SwapOwnership::None;
            self.bus.warn(format!(
                "E325: \"{}\" is already open in another buffer",
                filename.display()
            ));
            return RecoveryOutcome::LiveLocked;
        }
        if !swap_path.exists() {
            return RecoveryOutcome::None;
        }
        hjkl_fs::with_lock_exclusive(swap_path, || {
            Ok(self.check_recovery_locked(slot_idx, force, &filename, swap_path))
        })
        .unwrap_or(RecoveryOutcome::None)
    }

    fn check_recovery_locked(
        &mut self,
        slot_idx: usize,
        force: bool,
        filename: &Path,
        swap_path: &Path,
    ) -> RecoveryOutcome {
        let (header, body, undo) = match swap::read_swap_full(swap_path) {
            Ok(r) => r,
            Err(e) => {
                tracing::debug!(%e, "failed to read swap on open");
                return RecoveryOutcome::None;
            }
        };

        let our_pid = std::process::id();
        if header.writer_pid != our_pid && swap::pid_is_alive(header.writer_pid) {
            let name = filename.display().to_string();
            let pid = header.writer_pid;
            self.slots[slot_idx].settings_mut().readonly = true;
            for wid in self.windows_for_slot(slot_idx) {
                if let Some(ed) = self.window_editors.get_mut(&wid) {
                    ed.settings_mut().readonly = true;
                }
            }
            self.slots[slot_idx].swap.ownership = SwapOwnership::None;
            self.bus.error(format!(
                "E325: \"{name}\" is already open in another hjkl (pid {pid}) — opened read-only"
            ));
            return RecoveryOutcome::LiveLocked;
        }

        let current_text = self.slots[slot_idx].buffer().content_joined();
        if !force && body == *current_text {
            let _ = swap::remove_swap(swap_path);
            return RecoveryOutcome::None;
        }

        if self.non_interactive {
            if force {
                let (row, col) = header.cursor;
                self.recover_install_content(
                    slot_idx,
                    &body,
                    row as usize,
                    col as usize,
                    undo.as_ref(),
                );
                let old_path = self.slots[slot_idx].swap.path().cloned();
                self.slots[slot_idx].swap.declined_file_swap = None;
                let canonical = canonical_swap_target(filename);
                if !self.other_slot_owns_canonical(slot_idx, &canonical) {
                    self.slots[slot_idx].swap.ownership = SwapOwnership::Named {
                        canonical,
                        path: swap_path.to_path_buf(),
                    };
                    if let Some(old) = old_path
                        && old != swap_path
                        && !self.other_slot_uses_path(slot_idx, &old)
                    {
                        remove_owned_swap_file(&old);
                    }
                }
                self.bus.info("Recovered from swap file. Use :w to save.");
                self.sync_after_engine_mutation();
                return RecoveryOutcome::Recovered;
            }
            let name = filename.display().to_string();
            self.slots[slot_idx].swap.declined_file_swap = Some(swap_path.to_path_buf());
            self.slots[slot_idx].swap.ownership = SwapOwnership::None;
            self.bus.warn(format!(
                "E325: swap file found for \"{name}\"; left intact (use :recover to recover)"
            ));
            return RecoveryOutcome::None;
        }

        let written_ago = format_swap_age(header.write_time_unix_ms);
        self.offer_recovery(PendingRecovery {
            header,
            body,
            undo,
            buffer_id: self.slots[slot_idx].buffer_id,
            written_ago,
            swap_path: swap_path.to_path_buf(),
        });
        RecoveryOutcome::Prompted
    }

    /// Resolve the swap path to inspect for `:recover` on `slot_idx`, preferring
    /// the file's canonical swap (or declined file swap) over a scratch swap.
    pub(crate) fn resolve_recover_swap_path(&self, slot_idx: usize) -> Option<PathBuf> {
        if let Some(declined) = self.slots[slot_idx].swap.declined_file_swap.as_ref()
            && declined.exists()
        {
            return Some(declined.clone());
        }
        if let Some(filename) = self.slots[slot_idx].filename.as_ref() {
            let canonical = canonical_swap_target(filename);
            if let Ok(p) = swap::swap_path_in(&self.swap_root, &canonical)
                && p.exists()
            {
                return Some(p);
            }
        }
        if let SwapOwnership::Named { path, .. } = &self.slots[slot_idx].swap.ownership {
            return Some(path.clone());
        }
        self.slots[slot_idx].swap.path().cloned()
    }

    /// `:recover [file]` — explicit swap-file recovery.
    pub(crate) fn do_recover(&mut self, path: &str) {
        if path.is_empty() {
            let slot_idx = self.focused_slot_idx();
            let name = self
                .active()
                .filename
                .as_ref()
                .map_or_else(|| "[No Name]".into(), |p| p.display().to_string());

            let Some(swap_path) = self.resolve_recover_swap_path(slot_idx) else {
                self.bus.info(format!("No swap file found for {name}"));
                return;
            };
            if !swap_path.exists() {
                self.bus.info(format!("No swap file found for {name}"));
                return;
            }
            if let Err(e) = swap::read_swap(&swap_path) {
                tracing::debug!(%e, ":recover failed to read swap");
                self.bus.info(format!("No swap file found for {name}"));
                return;
            }
            if self.force_recovery_at(slot_idx, &swap_path) == RecoveryOutcome::None {
                self.bus.info(format!("No swap file found for {name}"));
            }
        } else {
            self.do_edit(path, false);
            let slot_idx = self.focused_slot_idx();
            let buf_id = self.slots[slot_idx].buffer_id;
            if self
                .pending_recovery
                .as_ref()
                .is_some_and(|pr| pr.buffer_id == buf_id)
                || self.recovery_queue.iter().any(|pr| pr.buffer_id == buf_id)
            {
                return;
            }
            if self.slots[slot_idx].is_readonly()
                && self.slots[slot_idx].swap.ownership.is_none()
                && self.bus.last_body_or_empty().contains("E325:")
            {
                return;
            }
            let Some(swap_path) = self.resolve_recover_swap_path(slot_idx) else {
                self.bus.info(format!("No swap file found for {path}"));
                return;
            };
            if !swap_path.exists() {
                self.bus.info(format!("No swap file found for {path}"));
                return;
            }
            if self.force_recovery_at(slot_idx, &swap_path) == RecoveryOutcome::None {
                self.bus.info(format!("No swap file found for {path}"));
            }
        }
    }

    /// Install recovered swap content, cursor, and undo tree into `slot_idx`.
    pub(crate) fn recover_install_content(
        &mut self,
        slot_idx: usize,
        body: &str,
        row: usize,
        col: usize,
        undo: Option<&swap::SwapUndo>,
    ) {
        let stripped = body.strip_suffix('\n').unwrap_or(body);
        self.slots[slot_idx].set_content(stripped);
        {
            let clamped = self.slots[slot_idx]
                .buffer()
                .clamp_position(hjkl_buffer::Position::new(row, col));
            self.slots[slot_idx].buffer_mut().set_cursor(clamped);
        }
        let recover_wins: Vec<usize> = self
            .windows
            .iter()
            .enumerate()
            .filter_map(|(id, w)| w.as_ref().filter(|w| w.slot == slot_idx).map(|_| id))
            .collect();
        for id in recover_wins {
            if let Some(e) = self.window_editors.get_mut(&id) {
                e.jump_cursor(row, col);
            }
        }
        if let Some(u) = undo {
            self.slots[slot_idx]
                .buffer()
                .install_recovered_undo_tree(&u.tree, u.current_seq);
        }
        self.slots[slot_idx].mark_unsaved();
    }

    /// Handle a keypress while the recovery prompt is active.
    pub(crate) fn handle_recovery_key(&mut self, key: ttyr::event::KeyEvent) -> bool {
        use ttyr::event::KeyCode;
        let Some(pr) = self.pending_recovery.as_ref() else {
            return false;
        };
        let Some(slot_idx) = self.slot_of(pr.buffer_id) else {
            self.next_recovery();
            return true;
        };
        match key.key {
            KeyCode::Char('y') | KeyCode::Char('Y') => {
                let body = pr.body.clone();
                let (row, col) = pr.header.cursor;
                let undo = pr.undo.clone();
                let file_swap_path = pr.swap_path.clone();
                let old_path = self.slots[slot_idx].swap.path().cloned();
                self.recover_install_content(
                    slot_idx,
                    &body,
                    row as usize,
                    col as usize,
                    undo.as_ref(),
                );
                self.slots[slot_idx].swap.declined_file_swap = None;
                if let Some(f) = self.slots[slot_idx].filename.clone() {
                    let canonical = canonical_swap_target(&f);
                    if !self.other_slot_owns_canonical(slot_idx, &canonical) {
                        self.slots[slot_idx].swap.ownership = SwapOwnership::Named {
                            canonical,
                            path: file_swap_path.clone(),
                        };
                        if let Some(old) = old_path
                            && old != file_swap_path
                            && !self.other_slot_uses_path(slot_idx, &old)
                        {
                            remove_owned_swap_file(&old);
                        }
                    }
                }
                self.bus.info("Recovered from swap file. Use :w to save.");
                self.sync_after_engine_mutation();
                self.next_recovery();
            }
            KeyCode::Char('q') | KeyCode::Char('Q') => {
                let file_swap_path = pr.swap_path.clone();
                if self.is_dirty(slot_idx) {
                    self.bus
                        .error("E37: No write since last change; buffer kept");
                    self.slots[slot_idx].swap.declined_file_swap = Some(file_swap_path);
                    self.next_recovery();
                    if self.swapfile_enabled {
                        self.swap_aside(slot_idx);
                    }
                } else {
                    self.remove_slot(slot_idx);
                    self.reconcile_window_editors();
                    self.bus.info("Aborted file open.");
                    self.next_recovery();
                }
            }
            KeyCode::Char('N') | KeyCode::Char('n') | KeyCode::Esc => {
                let file_swap_path = pr.swap_path.clone();
                self.slots[slot_idx].swap.declined_file_swap = Some(file_swap_path);
                self.slots[slot_idx].swap.ownership = SwapOwnership::None;
                self.bus.info("Swap ignored; loaded from disk.");
                self.next_recovery();
            }
            _ => {}
        }
        true
    }

    /// Ask about `recovery` now, or after the ones already waiting. A buffer
    /// already waiting is asked about once, with the newer offer.
    pub(crate) fn offer_recovery(&mut self, recovery: PendingRecovery) {
        let waiting = self
            .pending_recovery
            .iter_mut()
            .chain(&mut self.recovery_queue)
            .find(|r| r.buffer_id == recovery.buffer_id);
        if let Some(waiting) = waiting {
            *waiting = recovery;
        } else if self.pending_recovery.is_none() {
            self.pending_recovery = Some(recovery);
        } else {
            self.recovery_queue.push_back(recovery);
        }
    }

    /// Whether the swap of buffer `buffer_id` still holds an unanswered
    /// recovery, which nothing may overwrite or delete.
    pub(crate) fn has_pending_recovery(&self, buffer_id: u64) -> bool {
        self.pending_recovery
            .iter()
            .chain(&self.recovery_queue)
            .any(|r| r.buffer_id == buffer_id)
    }

    /// Drop the answered prompt and show the buffer of the next one.
    pub(crate) fn next_recovery(&mut self) {
        self.pending_recovery = None;
        while let Some(recovery) = self.recovery_queue.pop_front() {
            if let Some(idx) = self.slot_of(recovery.buffer_id) {
                self.switch_to(idx);
                self.pending_recovery = Some(recovery);
                return;
            }
        }
    }
}

/// Format milliseconds-since-epoch delta as a human-readable relative time.
fn format_swap_age(write_time_unix_ms: u64) -> String {
    use std::time::{
        SystemTime,
        UNIX_EPOCH,
    };
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(write_time_unix_ms, |d| d.as_millis() as u64);
    let delta_secs = now_ms.saturating_sub(write_time_unix_ms) / 1000;
    if delta_secs < 60 {
        format!("{delta_secs}s ago")
    } else if delta_secs < 3600 {
        format!("{}m ago", delta_secs / 60)
    } else {
        format!("{}h ago", delta_secs / 3600)
    }
}
