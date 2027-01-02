//! External changes to open files: the keep/reload/diff prompt, reload and
//! checktime.

use hjkl_engine::Query;

use super::App;
use super::disk_baseline::{
    DiskBaseline,
    OnDisk,
};

/// Whether the on-disk file is in sync with what was last loaded/saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiskState {
    /// File matches what we loaded/saved last.
    Synced,
    /// File changed on disk since last load/save (and buffer is dirty — no auto-reload).
    ChangedOnDisk,
    /// File no longer exists on disk.
    DeletedOnDisk,
}

/// Pending dirty-buffer disk-change prompt state (issue #241).
///
/// Set when the focused, modified buffer's on-disk file changes underneath it.
/// Key presses route to [`App::handle_disk_change_key`] while this is `Some`:
/// `k` keeps the buffer, `r` reloads from disk (discarding edits), `d` opens a
/// `:DiffOrig` split of buffer vs disk.
pub struct PendingDiskChange {
    /// Buffer whose file changed (the focused one when it was raised).
    pub buffer_id: u64,
    /// Path of the file that changed on disk.
    pub path: std::path::PathBuf,
}

impl App {
    /// Handle a keypress while the dirty-buffer disk-change prompt is active (#241).
    ///
    /// - `k` / Esc → keep the in-memory buffer; the slot stays `ChangedOnDisk`
    ///   so the `:w` guard still applies (use `:e!` to reload later).
    /// - `r` → reload from disk, discarding the buffer's unsaved changes
    ///   (equivalent to `:e!`).
    /// - `d` → open a `:DiffOrig` split of buffer vs disk, then dismiss.
    ///
    /// Returns `true` once the prompt is dismissed (any handled key), so the
    /// caller can request a repaint.
    pub(crate) fn handle_disk_change_key(&mut self, key: ttyr::event::KeyEvent) -> bool {
        use ttyr::event::KeyCode;
        let Some(pdc) = self.pending_disk_change.as_ref() else {
            return false;
        };
        let Some(slot_idx) = self.slot_of(pdc.buffer_id) else {
            self.pending_disk_change = None;
            return true;
        };
        // The prompt only ever targets the focused buffer; bail safely if focus
        // drifted (e.g. a mouse click) so we never reload the wrong one.
        let targets_focused = slot_idx == self.focused_slot_idx();
        match key.key {
            KeyCode::Char('r') | KeyCode::Char('R') if targets_focused => {
                self.pending_disk_change = None;
                self.reload_current(true);
                self.sync_after_engine_mutation();
            }
            KeyCode::Char('d') | KeyCode::Char('D') if targets_focused => {
                self.pending_disk_change = None;
                self.diff_orig();
                self.sync_after_engine_mutation();
            }
            KeyCode::Char('k') | KeyCode::Char('K') | KeyCode::Esc => {
                self.pending_disk_change = None;
                self.bus
                    .info("Kept buffer; disk change ignored (use :e! to reload).");
            }
            _ => {
                // Unknown key (or action key while focus drifted) — stay in prompt.
            }
        }
        true
    }

    /// Reload the active slot from disk (`:e` no-arg / `:e %`).
    pub(crate) fn reload_current(&mut self, force: bool) {
        let Some(name) = self.active().filename.clone() else {
            self.bus.error("E32: No file name");
            return;
        };
        // RPC FS-policy gate: a buffer renamed via the RPC API to a path outside
        // the working directory must not be readable back through a bare `:e`
        // reload (the same gate `:e <path>` applies). No-op in the TUI.
        let path = match self.resolve_read_path(&name) {
            Ok(p) => p,
            Err(msg) => {
                self.bus.error(msg);
                return;
            }
        };
        if !force && self.active_is_dirty() {
            self.bus
                .error("E37: No write since last change (add ! to override)");
            return;
        }
        let read = DiskBaseline::record_and_read(&name, &path, |at| {
            if hjkl_engine::policy::fs_restricted() {
                // RPC mode: the slot's path can point at a file whose size an
                // untrusted client controls, so the reload read is capped.
                hjkl_fs::read_to_string_capped(at, hjkl_engine::policy::rpc_read_cap())
            } else {
                hjkl_fs::read_to_string_unbounded(at)
            }
        });
        let (content, recorded) = match read {
            Ok(read) => read,
            Err(e) => {
                self.bus
                    .error(format!("E484: Can't open file {}: {e}", path.display()));
                return;
            }
        };
        // Re-derive `'endofline'` from the freshly read bytes — a reload is a
        // load (vim resets 'eol' on `:e` too).
        self.active_mut().eol = crate::save::EolState::from_loaded(&content);
        let trimmed = content.strip_suffix('\n').unwrap_or(&content);
        let line_count = trimmed.lines().count();
        let byte_count = content.len();
        // Preserve cursor across reload (vim/nvim :e behaviour). Clamp the
        // saved (row, col) to the new buffer size; reload_current is only
        // called for the active slot so the pre-reload cursor is the user's
        // current position.
        let (prev_row, prev_col) = self.active_editor().cursor();
        self.active_editor_mut().set_content(trimmed);
        let new_rows = self.active_editor().buffer().line_count() as usize;
        let target_row = prev_row.min(new_rows.saturating_sub(1));
        self.active_editor_mut().jump_cursor(target_row, prev_col);
        // Reposition viewport so the restored cursor is visible (with scrolloff).
        // Without this the viewport stays at its pre-reload top_row and the
        // cursor can land offscreen if the file shrank or grew.
        self.active_editor_mut().ensure_cursor_in_scrolloff();
        self.active_mut().is_new_file = false;
        // Take over what the read recorded and clear the disk-change flag.
        self.active_mut().disk = recorded;
        self.active_mut().disk_state = DiskState::Synced;
        // Non-blocking: Loading case activates via poll_grammar_loads each tick.
        // Re-detect through the filetype seam — a reload is a load (vim
        // re-runs filetype detection on BufRead), so a shebang / modeline `ft=`
        // added since open is picked up here.
        self.redetect_language_for_slot(self.focused_slot_idx(), &content);
        // `set_content` above left `pending_content_reset` + a bumped
        // `dirty_gen`: settle resets the syntax tree, rebuilds the spans and
        // refreshes git signs for the reloaded buffer.
        self.settle();
        self.active_mut().snapshot_saved();
        self.refresh_git_signs_force();
        self.bus.info(format!(
            "\"{}\" {line_count}L, {byte_count}B",
            path.display()
        ));
    }

    /// Check all open slots for external changes. Called on focus-regain
    /// and by `:checktime`. Non-dirty slots whose file changed are reloaded
    /// automatically; dirty slots and deleted files get a status warning
    /// (emitted once per state transition).
    pub(crate) fn checktime_all(&mut self) {
        let mut messages: Vec<String> = Vec::new();
        for idx in 0..self.slots.len() {
            self.checktime_slot(idx, &mut messages);
        }
        // Any reload's `set_content` left `pending_content_reset` + a bumped
        // `dirty_gen`; settle drains them for every reloaded slot.
        self.settle();
        if !messages.is_empty() {
            self.bus.warn(messages.join(" | "));
        }
    }

    /// Check a single slot for external changes, mirroring [`checktime_all`]'s
    /// per-slot logic. Reloads a clean+autoreload buffer in place (cursor
    /// preserved, syntax/git refreshed); a dirty buffer, `noautoreload` or a
    /// non-interactive session (which cannot answer the keep/reload/diff
    /// prompt) only flips `disk_state` + pushes a one-shot `W:` warning into
    /// `messages`; a missing file flags `DeletedOnDisk`. Returns `true` when
    /// the buffer content was reloaded (so the event-driven caller can request
    /// a repaint).
    ///
    /// Shared by the poll path ([`checktime_all`] on focus-regain / `:checktime`)
    /// and the event-driven fs-watch path (`drain_fs_watch_events`).
    pub(crate) fn checktime_slot(&mut self, idx: usize, messages: &mut Vec<String>) -> bool {
        let Some(path) = self.slots[idx].filename.clone() else {
            return false;
        };
        // RPC FS-policy gate: `:checktime` / the fs-watch autoreload must not
        // read back a slot whose filename escapes the working directory
        // (renamed via the RPC API) — refuse before even stat'ing it. No-op in
        // the TUI (policy off).
        let path = match self.resolve_read_path(&path) {
            Ok(p) => p,
            Err(msg) => {
                self.bus.error(msg);
                return false;
            }
        };
        match self.slots[idx].on_disk(&path) {
            Ok(OnDisk::Deleted) => {
                let prev = self.slots[idx].disk_state;
                self.slots[idx].disk_state = DiskState::DeletedOnDisk;
                if prev != DiskState::DeletedOnDisk {
                    messages.push(format!("W: \"{}\" deleted on disk", path.display()));
                }
                false
            }
            // Another I/O error — skip silently.
            Err(_) => false,
            Ok(OnDisk::Unchanged) => {
                if self.slots[idx].disk_state == DiskState::DeletedOnDisk {
                    // File reappeared. If we were in Deleted state,
                    // reset to Synced so a follow-up checktime can pick
                    // it up properly (the next block below handles
                    // the actual reload when dirty==false).
                    self.slots[idx].disk_state = DiskState::Synced;
                }
                false
            }
            Ok(OnDisk::Changed(seen) | OnDisk::Appeared(seen)) => {
                // File changed. Warn (don't reload) when the buffer is dirty
                // OR `:set noautoreload` is active; otherwise auto-reload.
                let autoreload = self.slots[idx].settings().autoreload;
                if self.is_dirty(idx) || !autoreload {
                    let prev = self.slots[idx].disk_state;
                    self.slots[idx].disk_state = DiskState::ChangedOnDisk;
                    if prev != DiskState::ChangedOnDisk {
                        // A modified, focused buffer raises an interactive
                        // keep/reload/diff prompt (#241) instead of just a
                        // warning. Background or clean-but-noautoreload slots
                        // still get the one-shot status warning.
                        if self.is_dirty(idx)
                            && idx == self.focused_slot_idx()
                            && self.pending_disk_change.is_none()
                            && self.pending_recovery.is_none()
                            && !self.non_interactive
                        {
                            self.pending_disk_change = Some(super::PendingDiskChange {
                                buffer_id: self.slots[idx].buffer_id,
                                path: path.clone(),
                            });
                        } else {
                            let why = if self.is_dirty(idx) {
                                if self.non_interactive && idx == self.focused_slot_idx() {
                                    "non-interactive, left unchanged, use :e! to reload"
                                } else {
                                    "buffer is dirty, use :e! to reload"
                                }
                            } else {
                                "autoreload off, use :e to reload"
                            };
                            messages
                                .push(format!("W: \"{}\" changed on disk ({why})", path.display()));
                        }
                    }
                    false
                } else {
                    // Clean buffer — reload automatically. In RPC mode the read
                    // is capped: the slot's path can point at a file whose size
                    // an untrusted client controls.
                    let read = if hjkl_engine::policy::fs_restricted() {
                        hjkl_fs::read_to_string_capped(&path, hjkl_engine::policy::rpc_read_cap())
                    } else {
                        hjkl_fs::read_to_string_unbounded(&path)
                    };
                    let Ok(content) = read else {
                        return false;
                    };
                    // An autoread is a load — re-derive `'endofline'` too.
                    self.slots[idx].eol = crate::save::EolState::from_loaded(&content);
                    let trimmed = content.strip_suffix('\n').unwrap_or(&content);
                    // Preserve cursor row + column, clamped to the new
                    // content (vim's autoread keeps the cursor where it was).
                    let (cur_row, cur_col) = {
                        let c = self.slots[idx].buffer().cursor();
                        (c.row, c.col)
                    };
                    self.slots[idx].set_content(trimmed);
                    let new_line_count = self.slots[idx].buffer().line_count() as usize;
                    let clamped_row = cur_row.min(new_line_count.saturating_sub(1));
                    // Slot's own View cursor (#151 Stage 2b — read by
                    // `make_view_editor` for any not-yet-windowed case);
                    // windows showing this slot right now are updated below.
                    {
                        let clamped = self.slots[idx]
                            .buffer()
                            .clamp_position(hjkl_buffer::Position::new(clamped_row, cur_col));
                        self.slots[idx].buffer_mut().set_cursor(clamped);
                    }
                    // Each window editor (#151 View) keeps its own cursor; the
                    // shared-content swap can leave it past EOF — clamp per view.
                    let reload_wins: Vec<usize> = self
                        .windows
                        .iter()
                        .enumerate()
                        .filter_map(|(id, w)| w.as_ref().filter(|w| w.slot == idx).map(|_| id))
                        .collect();
                    for id in reload_wins {
                        if let Some(e) = self.window_editors.get_mut(&id) {
                            let c = e.buffer().cursor();
                            e.jump_cursor(c.row.min(new_line_count.saturating_sub(1)), c.col);
                        }
                    }
                    self.slots[idx].is_new_file = false;
                    // Update disk metadata baseline.
                    self.slots[idx].disk = Some(seen);
                    self.slots[idx].disk_state = DiskState::Synced;
                    self.slots[idx].snapshot_saved();
                    // Non-blocking: Loading case activates via poll_grammar_loads
                    // each tick. Re-detect through the filetype seam (a reload
                    // is a load), so a shebang / modeline `ft=` gained on disk
                    // is picked up here. `set_content` above left
                    // `pending_content_reset` + a bumped `dirty_gen`; the
                    // caller settles (`checktime_all` / `apply_fs_events`).
                    self.redetect_language_for_slot(idx, &content);
                    if idx == self.focused_slot_idx() {
                        self.refresh_git_signs_force();
                    }
                    messages.push(format!("\"{}\" reloaded from disk", path.display()));
                    true
                }
            }
        }
    }
}
