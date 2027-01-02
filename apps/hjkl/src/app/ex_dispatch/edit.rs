//! Reading a file into a buffer.

use hjkl_engine::Query;
use std::path::PathBuf;

use super::super::App;

impl App {
    /// Open or reload a file via `:e [path]` / `:e!`.
    ///
    /// Switch-or-create semantics (Phase C):
    /// - `:e` with no arg → reload current buffer (blocked when dirty
    ///   unless `force`).
    /// - `:e %` → reload current (`%` expands to current filename).
    /// - `:e <path>` where `<path>` matches an open slot → switch to it.
    /// - `:e <path>` for a new path → load the file in a new slot,
    ///   append, and switch active. The previous slot is untouched.
    pub(crate) fn do_edit(&mut self, arg: &str, force: bool) {
        if arg.is_empty() {
            self.reload_current(force);
            return;
        }
        // Ex callers pass a line whose `%`/`#` expansion already happened
        // ONCE in `expand_argument` (via `hjkl_ex::expand_command_args`, where
        // the command's `ExpandRule` allows it), so their arg
        // may legitimately contain literal `%` characters — e.g. a current
        // filename that itself contains `%`. Direct callers — the explorer,
        // the picker, the quickfix jump and swap recovery — pass a literal
        // path that never went through expansion. Re-expanding here corrupted
        // such paths (double expansion). A bare `%` that reaches here from the
        // ex path is the "no current file" case → vim's E499.
        if arg == "%" {
            self.bus.error("E499: Empty file name for '%'");
            return;
        }
        let path_str = arg.to_string();
        let mut path = PathBuf::from(&path_str);
        // Confine `:e` to the working-directory subtree while the RPC
        // filesystem policy is active: `check_fs_path` refuses absolute and
        // `..` paths outright, then `resolve_under` catches symlink escapes a
        // purely lexical check would miss. Every downstream use (slot
        // matching, `open_new_slot`, the reload read) then sees the resolved
        // path. No-op in the TUI, where the policy is off.
        if hjkl_engine::policy::fs_restricted() {
            if let Err(e) = hjkl_engine::policy::check_fs_path(&path) {
                self.bus.error(format!("{path_str}: {e}"));
                return;
            }
            let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
            match hjkl_fs::resolve_under(&cwd, &path) {
                Ok(resolved) => path = resolved,
                Err(e) => {
                    self.bus.error(format!("{path_str}: {e}"));
                    return;
                }
            }
        }
        let target = super::super::canon_for_match(&path);

        // Switch when the path matches an open slot.
        if let Some(idx) = self.slots.iter().position(|s| {
            s.filename.as_deref().map(super::super::canon_for_match) == Some(target.clone())
        }) {
            if idx == self.focused_slot_idx() {
                self.reload_current(force);
                return;
            }
            self.switch_to(idx);
            self.bus.info(format!(
                "switched to buffer {}: \"{}\"",
                idx + 1,
                self.active()
                    .filename
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default()
            ));
            return;
        }

        // Otherwise create a new slot.
        //
        // Never into a dock: the focused window is about to be pointed at the
        // new slot, and if that window is the explorer / quickfix dock the
        // file lands INSIDE the dock — the window then reports `is_dock` while
        // showing a user file, and the tab still records it as its dock, so a
        // later `:cclose` / `<leader>e` disposes of the window and the slot
        // holding that file. Reroute first, exactly as `:sp`, `q:` and
        // `:DiffOrig` already do (`switch_to` does it for the switch path
        // above).
        self.focus_editor_window_for_open();
        let prev_idx = self.focused_slot_idx();
        let prev_pristine = {
            let s = &self.slots[prev_idx];
            // EVERY special scratch slot (explorer, quickfix/location dock,
            // `q:` cmdline history) is ALSO `filename.is_none() && !dirty` —
            // the same shape as the pristine-default buffer this check exists
            // to discard. Without the `is_special` guard, `:e <path>` with one
            // of those focused would delete that pane's own slot instead of a
            // throwaway default one (audit A8 follow-up; widened from
            // `is_explorer` in #63 Phase 5, which is when quickfix and cmdline
            // slots started satisfying it too).
            s.filename.is_none() && !self.is_dirty(prev_idx) && !s.is_special()
        };
        match self.open_new_slot(path) {
            Ok(new_slot_idx) => {
                // Track alt-buffer before switching.
                self.prev_active = Some(self.slots[prev_idx].buffer_id);
                // Point the focused window at the new slot.
                let fw = self.focused_window();
                self.windows[fw].as_mut().expect("focused_window open").slot = new_slot_idx;

                // Drop the pristine default buffer once a real file is open.
                if prev_pristine {
                    self.remove_slot(prev_idx);
                    self.prev_active = None;
                }

                // Rebuild the focused window's view editor onto the newly opened
                // slot's Buffer (#151 Phase D) before reading active_editor below.
                self.reconcile_window_editors();

                // Recovery check: if a swap file is newer than the on-disk
                // content, enter the recovery prompt instead of reporting
                // normal line count.  The slot is already loaded with the
                // disk content; 'y' replaces it from the swap.
                let current_slot_idx = self.focused_slot_idx();
                let recovery_pending = self.check_recovery_on_open(current_slot_idx);
                if !recovery_pending {
                    // Arm the PID-lock swap immediately on successful open so a
                    // concurrent second instance sees it before any edit is made.
                    self.arm_swap_on_open(current_slot_idx);
                    if !self.suppress_open_notice {
                        let line_count = self.active_editor().buffer().line_count() as usize;
                        let path_display = self
                            .active()
                            .filename
                            .as_ref()
                            .map(|p| p.display().to_string())
                            .unwrap_or_default();
                        self.bus.info(format!("\"{path_display}\" {line_count}L"));
                    }
                }
                self.refresh_git_signs_force();
                // Follow the opened buffer in the explorer (select its row).
                self.explorer_reveal_active();
            }
            Err(msg) => {
                self.bus.error(msg);
            }
        }
    }

    /// The path that may be read from disk for `path`, a path the caller typed
    /// or a buffer's stored name.
    ///
    /// Unconfined (the TUI), that is `path` unchanged. While
    /// [`hjkl_engine::policy::fs_restricted()`] is active, it is the resolved
    /// absolute path, which lies inside the working directory once symlinks and
    /// `..` are followed; `path` itself may be absolute, since `:e` stores the
    /// resolved path as a buffer's name.
    ///
    /// # Errors
    ///
    /// The reason the path is refused.
    pub(crate) fn resolve_read_path(
        &self,
        path: &std::path::Path,
    ) -> Result<std::path::PathBuf, String> {
        if !hjkl_engine::policy::fs_restricted() {
            return Ok(path.to_path_buf());
        }
        let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
        if let Err(e) = hjkl_engine::policy::check_fs_path(path) {
            // Refused spelling — but keep legitimately canonicalized absolute
            // filenames (files opened from inside the cwd) working.
            match hjkl_fs::resolve_under(&cwd, path) {
                Ok(resolved) => return Ok(resolved),
                Err(_) => return Err(format!("{}: {e}", path.display())),
            }
        }
        hjkl_fs::resolve_under(&cwd, path).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// The file of slot `idx`, for reading its content or its repository.
    /// `None` for an unnamed buffer, and for a name
    /// [`Self::resolve_read_path`] refuses.
    pub(crate) fn slot_read_path(&self, idx: usize) -> Option<std::path::PathBuf> {
        let name = self.slots.get(idx)?.filename.as_deref()?;
        self.resolve_read_path(name).ok()
    }
}
