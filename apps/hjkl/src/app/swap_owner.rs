//! Single-owner swap-file lifecycle: claim, flush, save, rename, and exit cleanup.

use std::path::{
    Path,
    PathBuf,
};

use hjkl_app::swap::{
    self,
    SwapHeader,
};

use super::App;
use super::AppSession;
use super::disk_baseline::DiskBaseline;

/// Who owns a [`BufferSlot`](super::BufferSlot)'s swap file on disk.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum SwapOwnership {
    /// No swap file is currently claimed by this slot.
    #[default]
    None,
    /// Slot owns the file's canonical swap (`<swap_root>/<hash>.swp`).
    Named { canonical: PathBuf, path: PathBuf },
    /// Slot owns a session-private scratch swap (`scratch_<pid>_<bufid>.swp`).
    Scratch { path: PathBuf },
}

impl SwapOwnership {
    /// Path to the owned swap file, if any.
    pub fn path(&self) -> Option<&PathBuf> {
        match self {
            Self::None => None,
            Self::Named { path, .. } | Self::Scratch { path } => Some(path),
        }
    }

    /// `true` when this slot owns a scratch swap.
    #[cfg(test)]
    pub fn is_scratch(&self) -> bool {
        matches!(self, Self::Scratch { .. })
    }

    /// `true` when no swap is currently owned.
    pub fn is_none(&self) -> bool {
        matches!(self, Self::None)
    }
}

/// Swap-file ownership and flush tracking for a [`BufferSlot`](super::BufferSlot).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SwapState {
    /// Currently owned swap file, if any.
    pub ownership: SwapOwnership,
    /// `dirty_gen` of the last attempted swap flush (both `Ok` and `Err`),
    /// so a failed write never busy-spins the event loop.
    pub last_flushed_gen: Option<u64>,
    /// Swap path for this buffer's file whose recovery was declined (`q`/`N`
    /// or non-interactive open) or left intact, so `:w` / idle / exit never
    /// overwrite or delete it.
    pub declined_file_swap: Option<PathBuf>,
}

impl SwapState {
    /// Path to the currently owned swap file, if any.
    pub fn path(&self) -> Option<&PathBuf> {
        self.ownership.path()
    }
}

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

/// The swap state a slot starts with when loaded from `path`.
pub(super) fn initial_swap_state(
    path: Option<&Path>,
    swap_root: &swap::SwapRoot,
    session: AppSession,
) -> SwapState {
    // Compute initial swap ownership for named files (best-effort; ignore
    // errors here — the write path handles errors per-write). `swap_root`
    // names the directory: production passes the app's `SwapRoot::Xdg`, tests
    // inject an explicit one so no swap file lands under the real XDG cache.
    // With both writing (`swapfiles`) and recovery reads (`swap_recovery`)
    // off — `--headless` — skip the path computation entirely: resolving it
    // creates the swap directory. `-n` keeps recovery on, so its slots still
    // resolve the path to read a swap, while arming and writing stay gated by
    // `swapfile_enabled`.
    if (session.swapfiles || session.swap_recovery)
        && let Some(p) = path
    {
        let canonical = canonical_swap_target(p);
        match hjkl_app::swap::swap_path_in(swap_root, &canonical) {
            Ok(swap_path) => SwapState {
                ownership: SwapOwnership::Named {
                    canonical,
                    path: swap_path,
                },
                last_flushed_gen: None,
                declined_file_swap: None,
            },
            Err(_) => SwapState::default(),
        }
    } else {
        SwapState::default()
    }
}

impl App {
    /// Whether any slot other than `idx` currently owns the named swap for `canonical`.
    pub(super) fn other_slot_owns_canonical(&self, idx: usize, canonical: &Path) -> bool {
        self.slots.iter().enumerate().any(|(i, s)| {
            i != idx
                && matches!(
                    &s.swap.ownership,
                    SwapOwnership::Named { canonical: c, .. } if c == canonical
                )
        })
    }

    /// Whether any slot other than `idx` currently references `path`.
    pub(super) fn other_slot_uses_path(&self, idx: usize, path: &Path) -> bool {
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
    pub(super) fn write_swap_contents(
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
}
