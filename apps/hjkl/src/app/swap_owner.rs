//! Single-owner swap-file lifecycle: claim, flush, save, rename, recovery, and exit cleanup.

use std::path::{
    Path,
    PathBuf,
};

use hjkl_app::swap::{
    self,
    SwapHeader,
    SwapRoot,
};

use super::App;
use super::PendingRecovery;
use super::disk_baseline::DiskBaseline;
use super::types::{
    SwapOwnership,
    SwapState,
};

/// Canonicalize `target` for swap-path hashing, resolving symlinked ancestors
/// even when the leaf file does not exist yet so `:file new.txt` and `:w new.txt`
/// hash identically.
pub fn canonical_swap_target(target: &Path) -> PathBuf {
    if let Ok(c) = std::fs::canonicalize(target) {
        return c;
    }
    let abs = if target.is_absolute() {
        target.to_path_buf()
    } else if let Ok(cwd) = std::env::current_dir() {
        cwd.join(target)
    } else {
        target.to_path_buf()
    };
    let mut tail = Vec::new();
    let mut cur = abs.as_path();
    while let Some(name) = cur.file_name() {
        let Some(parent) = cur.parent() else {
            break;
        };
        tail.push(name);
        if let Ok(mut canon) = std::fs::canonicalize(parent) {
            for part in tail.into_iter().rev() {
                canon.push(part);
            }
            return canon;
        }
        cur = parent;
    }
    abs
}

/// Delete `path` only after verifying under an exclusive lock that it is owned
/// by this process (`header.writer_pid == std::process::id()`) or already gone.
/// Never deletes a swap file owned by another PID.
pub fn remove_owned_swap_file(path: &Path) -> bool {
    let our_pid = std::process::id();
    hjkl_fs::with_lock_exclusive(path, || match swap::read_swap(path) {
        Ok((header, _)) => {
            if header.writer_pid == our_pid {
                let _ = swap::remove_swap(path);
                Ok(true)
            } else {
                Ok(false)
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Err(_) => Ok(false),
    })
    .unwrap_or(false)
}

enum ClaimCheck {
    Proceed,
    LiveConflict(u32),
    DeadCrashConflict,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryOutcome {
    Prompted,
    Recovered,
    LiveLocked,
    None,
}

impl App {
    /// Whether any slot other than `idx` currently owns the named swap for `canonical`.
    fn other_slot_owns_canonical(&self, idx: usize, canonical: &Path) -> bool {
        self.slots.iter().enumerate().any(|(i, s)| {
            i != idx
                && matches!(
                    &s.swap.ownership,
                    SwapOwnership::Named { canonical: c, .. } if c == canonical
                )
        })
    }

    /// Whether any slot other than `idx` currently references `path`.
    fn other_slot_uses_path(&self, idx: usize, path: &Path) -> bool {
        self.slots
            .iter()
            .enumerate()
            .any(|(i, s)| i != idx && s.swap.path().is_some_and(|p| p == path))
    }

    /// Remove `old_path` if this slot still owns it, it is not `keep_path`,
    /// not a declined/pending recovery swap, and not used by any other slot.
    fn remove_prior_owned_path(
        &self,
        idx: usize,
        old_path: Option<PathBuf>,
        keep_path: Option<&Path>,
    ) {
        let Some(old) = old_path else {
            return;
        };
        if keep_path.is_some_and(|k| k == old.as_path()) {
            return;
        }
        if self.slots[idx].swap.declined_file_swap.as_deref() == Some(old.as_path()) {
            return;
        }
        if self.has_pending_recovery(self.slots[idx].buffer_id) {
            return;
        }
        if self.other_slot_uses_path(idx, &old) {
            return;
        }
        remove_owned_swap_file(&old);
    }

    /// `true` when [`App::write_swap_for_slot`] has work to do for slot `idx`.
    /// A slot whose write failed records `last_flushed_gen` so the event loop
    /// never busy-spins.
    pub(crate) fn slot_swap_pending(&self, idx: usize) -> bool {
        let s = &self.slots[idx];
        if !self.swapfile_enabled || s.is_special() || self.has_pending_recovery(s.buffer_id) {
            return false;
        }
        let current_gen = s.buffer().dirty_gen();
        if s.swap.last_flushed_gen == Some(current_gen) {
            return false;
        }
        match &s.swap.ownership {
            SwapOwnership::Named { .. } | SwapOwnership::Scratch { .. } => true,
            SwapOwnership::None => {
                if s.filename.is_none() || s.swap.declined_file_swap.is_some() {
                    self.is_dirty(idx) && s.buffer().byte_len() > 0
                } else {
                    false
                }
            }
        }
    }

    /// `true` when ANY slot has a pending swap flush or cleanup.
    pub(crate) fn any_swap_pending(&self) -> bool {
        (0..self.slots.len()).any(|idx| self.slot_swap_pending(idx))
    }

    /// Serialize and write slot `idx`'s swap file to `swap_path`.
    /// Returns `true` when the write succeeded.
    fn write_swap_contents(
        &mut self,
        idx: usize,
        swap_path: &Path,
        is_scratch: bool,
        canonical_override: Option<&Path>,
    ) -> bool {
        let (cursor_row, cursor_col) = self.slot_cursor(idx);
        let (canonical_path, file_mtime_unix_ms) = if is_scratch {
            (String::new(), 0u64)
        } else {
            let cp = if let Some(c) = canonical_override {
                c.to_string_lossy().into_owned()
            } else {
                match &self.slots[idx].swap.ownership {
                    SwapOwnership::Named { canonical, .. } => {
                        canonical.to_string_lossy().into_owned()
                    }
                    _ => self.slots[idx]
                        .filename
                        .as_deref()
                        .map(|f| canonical_swap_target(f).to_string_lossy().into_owned())
                        .unwrap_or_default(),
                }
            };
            let mtime = self.slots[idx]
                .disk
                .as_ref()
                .and_then(DiskBaseline::mtime)
                .and_then(|t| {
                    t.duration_since(std::time::SystemTime::UNIX_EPOCH)
                        .ok()
                        .map(|d| d.as_millis() as u64)
                })
                .unwrap_or(0);
            (cp, mtime)
        };

        let header = SwapHeader {
            magic: SwapHeader::MAGIC,
            version: SwapHeader::VERSION,
            canonical_path,
            file_mtime_unix_ms,
            write_time_unix_ms: swap::now_unix_ms(),
            cursor: (cursor_row as u32, cursor_col as u32),
            writer_pid: std::process::id(),
        };

        let rope = self.slots[idx].buffer().rope();
        let (mut tree, current_seq) = self.slots[idx].buffer().undo_to_serializable();
        swap::dedup_single_node_base(&mut tree, &rope);
        let swap_undo = swap::SwapUndo { tree, current_seq };
        if let Err(e) = swap::write_swap_full(swap_path, &header, &rope, Some(&swap_undo)) {
            tracing::warn!(path = %swap_path.display(), err = %e, "swap write failed");
            return false;
        }
        true
    }

    /// Flush slot `idx`'s swap state to disk when [`Self::slot_swap_pending`]
    /// says there is work to do.
    pub(crate) fn write_swap_for_slot(&mut self, idx: usize) {
        if !self.slot_swap_pending(idx) {
            return;
        }
        let current_gen = self.slots[idx].buffer().dirty_gen();
        match self.slots[idx].swap.ownership.clone() {
            SwapOwnership::Named { path, .. } => {
                let _ = self.write_swap_contents(idx, &path, false, None);
                self.slots[idx].swap.last_flushed_gen = Some(current_gen);
            }
            SwapOwnership::Scratch { path } => {
                if !self.is_dirty(idx) || self.slots[idx].buffer().byte_len() == 0 {
                    if !self.other_slot_uses_path(idx, &path) {
                        remove_owned_swap_file(&path);
                    }
                    self.slots[idx].swap.ownership = SwapOwnership::None;
                    self.slots[idx].swap.last_flushed_gen = Some(current_gen);
                    return;
                }
                let _ = self.write_swap_contents(idx, &path, true, None);
                self.slots[idx].swap.last_flushed_gen = Some(current_gen);
            }
            SwapOwnership::None => {
                let pid = std::process::id();
                let buffer_id = self.slots[idx].buffer_id;
                match swap::scratch_swap_path_in(&self.swap_root, pid, buffer_id) {
                    Ok(path) => {
                        if self.write_swap_contents(idx, &path, true, None) {
                            self.slots[idx].swap.ownership = SwapOwnership::Scratch { path };
                        }
                        self.slots[idx].swap.last_flushed_gen = Some(current_gen);
                    }
                    Err(e) => {
                        tracing::warn!(err = %e, "scratch_swap_path failed");
                        self.slots[idx].swap.last_flushed_gen = Some(current_gen);
                    }
                }
            }
        }
    }

    /// Move slot `idx` onto a session-private scratch swap, leaving any
    /// declined or pending file swap untouched on disk.
    pub(crate) fn swap_aside(&mut self, idx: usize) {
        let buffer_id = self.slots[idx].buffer_id;
        let current_gen = self.slots[idx].buffer().dirty_gen();
        if !self.swapfile_enabled {
            if !self.has_pending_recovery(buffer_id) {
                self.slots[idx].swap.ownership = SwapOwnership::None;
            }
            return;
        }
        let old_path = self.slots[idx].swap.path().cloned();
        let pid = std::process::id();
        match swap::scratch_swap_path_in(&self.swap_root, pid, buffer_id) {
            Ok(scratch_path) => {
                if self.write_swap_contents(idx, &scratch_path, true, None) {
                    self.slots[idx].swap.ownership = SwapOwnership::Scratch {
                        path: scratch_path.clone(),
                    };
                    self.slots[idx].swap.last_flushed_gen = Some(current_gen);
                    self.remove_prior_owned_path(idx, old_path, Some(&scratch_path));
                } else {
                    self.slots[idx].swap.ownership = SwapOwnership::None;
                    self.slots[idx].swap.last_flushed_gen = Some(current_gen);
                }
            }
            Err(e) => {
                self.slots[idx].swap.ownership = SwapOwnership::None;
                self.slots[idx].swap.last_flushed_gen = Some(current_gen);
                self.bus.warn(format!("no swap file for this buffer: {e}"));
            }
        }
    }

    /// Claim and immediately write the named swap for `target` under its lock,
    /// checking for live-PID or crashed-swap conflicts before touching disk.
    pub(crate) fn claim_named_swap(&mut self, idx: usize, target: &Path) {
        if !self.swapfile_enabled || self.slots[idx].is_special() {
            return;
        }
        let current_gen = self.slots[idx].buffer().dirty_gen();
        let old_path = self.slots[idx].swap.path().cloned();
        let canonical = canonical_swap_target(target);
        let target_swap = match swap::swap_path_in(&self.swap_root, &canonical) {
            Ok(p) => p,
            Err(e) => {
                tracing::warn!(err = %e, "swap_path_in failed");
                self.slots[idx].swap.last_flushed_gen = Some(current_gen);
                return;
            }
        };

        let buffer_id = self.slots[idx].buffer_id;
        let same_declined =
            self.slots[idx].swap.declined_file_swap.as_deref() == Some(target_swap.as_path());
        if self.has_pending_recovery(buffer_id) || same_declined {
            if self.is_dirty(idx) {
                match self.slots[idx].swap.ownership.clone() {
                    SwapOwnership::Scratch { path } => {
                        let _ = self.write_swap_contents(idx, &path, true, None);
                        self.slots[idx].swap.last_flushed_gen = Some(current_gen);
                    }
                    _ => self.swap_aside(idx),
                }
            } else {
                self.slots[idx].swap.ownership = SwapOwnership::None;
                self.slots[idx].swap.last_flushed_gen = Some(current_gen);
                self.remove_prior_owned_path(idx, old_path, Some(&target_swap));
            }
            return;
        }

        // Moving onto a new file clears any decline recorded for a prior path.
        self.slots[idx].swap.declined_file_swap = None;

        if self.other_slot_owns_canonical(idx, &canonical) {
            self.bus.warn(format!(
                "E325: \"{}\" is already open in another buffer",
                target.display()
            ));
            if self.is_dirty(idx) {
                self.swap_aside(idx);
            } else {
                self.slots[idx].swap.ownership = SwapOwnership::None;
                self.slots[idx].swap.last_flushed_gen = Some(current_gen);
                self.remove_prior_owned_path(idx, old_path, Some(&target_swap));
            }
            return;
        }

        let our_pid = std::process::id();
        let current_text = self.slots[idx].buffer().content_joined();
        let lock_res = hjkl_fs::with_lock_exclusive(&target_swap, || {
            let decision = if target_swap.exists() {
                match swap::read_swap(&target_swap) {
                    Ok((header, body)) => {
                        if header.writer_pid != our_pid && swap::pid_is_alive(header.writer_pid) {
                            ClaimCheck::LiveConflict(header.writer_pid)
                        } else if header.writer_pid != our_pid && body != *current_text {
                            ClaimCheck::DeadCrashConflict
                        } else {
                            ClaimCheck::Proceed
                        }
                    }
                    Err(_) => ClaimCheck::Proceed,
                }
            } else {
                ClaimCheck::Proceed
            };
            if matches!(decision, ClaimCheck::Proceed) {
                if !self.write_swap_contents(idx, &target_swap, false, Some(&canonical)) {
                    self.slots[idx].swap.last_flushed_gen = Some(current_gen);
                    return Ok(Err(()));
                }
                self.slots[idx].swap.ownership = SwapOwnership::Named {
                    canonical: canonical.clone(),
                    path: target_swap.clone(),
                };
                self.slots[idx].swap.last_flushed_gen = Some(current_gen);
                return Ok(Ok(ClaimCheck::Proceed));
            }
            Ok(Ok(decision))
        });

        match lock_res {
            Ok(Ok(ClaimCheck::Proceed)) => {
                self.remove_prior_owned_path(idx, old_path, Some(&target_swap));
            }
            Ok(Ok(ClaimCheck::LiveConflict(pid))) => {
                self.bus.warn(format!(
                    "E325: \"{}\" is already open in another hjkl (pid {pid})",
                    target.display()
                ));
                if self.is_dirty(idx) {
                    self.swap_aside(idx);
                } else {
                    self.slots[idx].swap.ownership = SwapOwnership::None;
                    self.slots[idx].swap.last_flushed_gen = Some(current_gen);
                    self.remove_prior_owned_path(idx, old_path, Some(&target_swap));
                }
            }
            Ok(Ok(ClaimCheck::DeadCrashConflict)) => {
                self.slots[idx].swap.declined_file_swap = Some(target_swap.clone());
                self.bus.warn(format!(
                    "E325: existing swap file found for \"{}\"; left intact (use :recover to recover)",
                    target.display()
                ));
                if self.is_dirty(idx) {
                    self.swap_aside(idx);
                } else {
                    self.slots[idx].swap.ownership = SwapOwnership::None;
                    self.slots[idx].swap.last_flushed_gen = Some(current_gen);
                    self.remove_prior_owned_path(idx, old_path, Some(&target_swap));
                }
            }
            Ok(Err(())) => {
                self.slots[idx].swap.last_flushed_gen = Some(current_gen);
            }
            Err(e) => {
                tracing::warn!(path = %target_swap.display(), err = %e, "swap lock failed");
                self.slots[idx].swap.last_flushed_gen = Some(current_gen);
            }
        }
    }

    /// Update swap ownership right after `save_slot` writes `saved_path` and
    /// refreshes `slot.filename` / `slot.disk` / `snapshot_saved`.
    pub(crate) fn swap_on_save(&mut self, idx: usize, saved_path: &Path) {
        let buffer_id = self.slots[idx].buffer_id;
        if self.has_pending_recovery(buffer_id) {
            if self.swapfile_enabled {
                if self.is_dirty(idx) {
                    self.swap_aside(idx);
                } else {
                    self.slots[idx].swap.ownership = SwapOwnership::None;
                }
            }
            return;
        }

        // Resolving the swap path creates the swap directory; a script App
        // (no swapfiles, no declined recovery swap) must leave that alone.
        if self.swapfile_enabled || self.slots[idx].swap.declined_file_swap.is_some() {
            let canonical = canonical_swap_target(saved_path);
            if let Ok(target_swap) = swap::swap_path_in(&self.swap_root, &canonical)
                && self.slots[idx].swap.declined_file_swap.as_deref() == Some(target_swap.as_path())
            {
                let old_path = self.slots[idx].swap.path().cloned();
                let current_gen = self.slots[idx].buffer().dirty_gen();
                self.slots[idx].swap.ownership = SwapOwnership::None;
                self.slots[idx].swap.last_flushed_gen = Some(current_gen);
                self.remove_prior_owned_path(idx, old_path, Some(&target_swap));
                return;
            }
        }

        self.claim_named_swap(idx, saved_path);
    }

    /// Update swap ownership when a buffer is renamed (`:file`, `nvim_buf_set_name`,
    /// or explorer file retarget).
    pub(crate) fn swap_on_rename(&mut self, idx: usize, new_path: &Path) {
        self.claim_named_swap(idx, new_path);
    }

    /// Release a named swap when a buffer is renamed to empty (`""`) via RPC.
    pub(crate) fn release_named_swap_on_unname(&mut self, idx: usize) {
        let buffer_id = self.slots[idx].buffer_id;
        if self.has_pending_recovery(buffer_id) {
            return;
        }
        let old_path = self.slots[idx].swap.path().cloned();
        self.slots[idx].swap.declined_file_swap = None;
        if self.swapfile_enabled && self.is_dirty(idx) && self.slots[idx].buffer().byte_len() > 0 {
            self.swap_aside(idx);
        } else {
            self.slots[idx].swap.ownership = SwapOwnership::None;
            self.slots[idx].swap.last_flushed_gen = Some(self.slots[idx].buffer().dirty_gen());
            self.remove_prior_owned_path(idx, old_path, None);
        }
    }

    /// Release slot `idx`'s swap when `:bdelete` / `:bwipeout` closes it.
    pub(crate) fn release_slot_swap_on_close(&mut self, idx: usize) {
        if self.has_pending_recovery(self.slots[idx].buffer_id) {
            return;
        }
        let old_path = self.slots[idx].swap.path().cloned();
        self.slots[idx].swap.ownership = SwapOwnership::None;
        self.remove_prior_owned_path(idx, old_path, None);
    }

    /// Write the initial PID-lock swap for a freshly opened named slot.
    pub(crate) fn arm_swap_on_open(&mut self, slot_idx: usize) {
        if !self.swapfile_enabled || slot_idx >= self.slots.len() {
            return;
        }
        if self.slots[slot_idx].is_special() || self.slots[slot_idx].filename.is_none() {
            return;
        }
        if self.has_pending_recovery(self.slots[slot_idx].buffer_id) {
            return;
        }
        if self.slots[slot_idx].swap.ownership.is_none() {
            return;
        }
        if let SwapOwnership::Named { canonical, .. } = &self.slots[slot_idx].swap.ownership
            && self.other_slot_owns_canonical(slot_idx, canonical)
        {
            self.slots[slot_idx].swap.ownership = SwapOwnership::None;
            return;
        }
        self.write_swap_for_slot(slot_idx);
    }

    /// `-n`: disable swap files for the rest of the session and drop any
    /// swap already armed by this process.
    pub(crate) fn disable_swapfiles(&mut self) {
        self.swapfile_enabled = false;
        for idx in 0..self.slots.len() {
            if !self.has_pending_recovery(self.slots[idx].buffer_id) {
                let old_path = self.slots[idx].swap.path().cloned();
                self.slots[idx].swap.ownership = SwapOwnership::None;
                self.remove_prior_owned_path(idx, old_path, None);
            } else {
                self.slots[idx].swap.ownership = SwapOwnership::None;
            }
        }
    }

    /// Remove owned swap files on graceful exit when nothing can be lost.
    pub(crate) fn cleanup_swaps_on_exit(&mut self) {
        for idx in 0..self.slots.len() {
            if !self.discard_unsaved && self.is_dirty(idx) {
                continue;
            }
            if self.has_pending_recovery(self.slots[idx].buffer_id) {
                continue;
            }
            let Some(path) = self.slots[idx].swap.path().cloned() else {
                continue;
            };
            if self.slots[idx].swap.declined_file_swap.as_deref() == Some(path.as_path()) {
                continue;
            }
            self.slots[idx].swap.ownership = SwapOwnership::None;
            if !self.other_slot_uses_path(idx, &path) {
                remove_owned_swap_file(&path);
            }
        }
    }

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
