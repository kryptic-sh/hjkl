//! The write and quit commands.

use std::path::Path;
use std::path::PathBuf;

use super::super::App;
use super::super::DiskState;
use super::super::disk_baseline::DiskBaseline;
use super::super::disk_baseline::OnDisk;
use super::super::explorer::apply::is_same_file;
use crate::save::confine_save_path;
use crate::save::save_file_durable;

/// Strip trailing `[ \t]` from every line of `slot`'s buffer, returning the
/// new joined content if anything changed (`None` — no allocation, no
/// dirty-gen bump — when no line had trailing whitespace).
///
/// Used by the `trim_trailing_whitespace` pre-save hook in
/// [`App::run_pre_save_hooks`], which installs the result via
/// `set_content_undoable` (a single undoable step; the syntax / LSP pipelines
/// see a clean `ContentReset` signal) — that needs a live `Editor`, hence the
/// split: this half only needs read access to the shared buffer (#151 Stage
/// 2b).
fn trimmed_trailing_whitespace(slot: &super::super::BufferSlot) -> Option<String> {
    let buf = slot.buffer();
    // Work on the raw rope bytes, not per-line `rope_line_str` strings: a CRLF
    // row's `\r` is kept as content for interior lines but stripped as a lone
    // break for the final line, so a `rope_line_str` + `join("\n")` + `set_content`
    // round-trip drops the final `\r` (the same class of bug the RPC splice fix
    // closed). Stripping `[ \t]` runs that immediately precede a line break (or
    // EOF) preserves every break byte-exactly.
    let raw = buf.content_joined();
    let trimmed = strip_trailing_ws_preserving_breaks(&raw);
    (trimmed != *raw).then_some(trimmed)
}

/// Strip runs of `[ \t]` that immediately precede a line break (`\r\n`, `\n`,
/// `\r`) or end-of-string, preserving the break itself. This mirrors vim's
/// `:s/[ \t]\+$//` on a file whose CRLF line endings must survive.
fn strip_trailing_ws_preserving_breaks(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut line_start = 0usize;
    let mut i = 0usize;
    while i < s.len() {
        let c = s[i..].chars().next().unwrap();
        if c == '\n' || c == '\r' {
            // Trim trailing [ \t] from the segment `[line_start, i)`.
            let mut end = i;
            while end > line_start {
                let prev = s[..end].chars().last().unwrap();
                if prev == ' ' || prev == '\t' {
                    end -= prev.len_utf8();
                } else {
                    break;
                }
            }
            out.push_str(&s[line_start..end]);
            if c == '\r' && i + 1 < s.len() && bytes[i + 1] == b'\n' {
                out.push_str("\r\n");
                i += 2;
            } else {
                out.push(c);
                i += 1;
            }
            line_start = i;
        } else {
            i += c.len_utf8();
        }
    }
    // Final segment (no break at end): strip its trailing [ \t].
    let mut end = s.len();
    while end > line_start {
        let prev = s[..end].chars().last().unwrap();
        if prev == ' ' || prev == '\t' {
            end -= prev.len_utf8();
        } else {
            break;
        }
    }
    out.push_str(&s[line_start..end]);
    out
}

/// Where a write goes.
struct SaveTarget {
    /// The buffer's name once written, as the command or the slot spells it.
    name: PathBuf,
    /// The path the disk is reached through.
    dest: PathBuf,
    /// The command spelled the path.
    typed: bool,
}

/// What a write put on the disk.
struct Written {
    line_count: usize,
    byte_count: usize,
    /// A newline was added after the text.
    trailing_nl: bool,
}

impl App {
    /// Write buffer content to `path` (or `self.active().filename` if `path` is `None`).
    /// `force` corresponds to `:w!` — overrides the guards of
    /// [`Self::save_slot`].
    /// Returns `true` on success, `false` on any failure (E13 / E32 / E45 / IO
    /// error).
    pub(crate) fn do_save(&mut self, path: Option<PathBuf>, force: bool) -> bool {
        let idx = self.focused_slot_idx();
        self.save_slot(idx, path, force)
    }

    /// Write slot `idx`'s buffer to `path` (or the slot's own filename if
    /// `path` is `None`). Pushes a notification on success or failure.
    /// Writing the buffer's own file is refused when the buffer is readonly
    /// (E45) or the file changed on disk (E13), and writing any other path is
    /// refused when something other than a directory is there (E13), unless
    /// `force`.
    /// Does NOT change `self.active`. Returns `true` on success.
    pub(super) fn save_slot(&mut self, idx: usize, path: Option<PathBuf>, force: bool) -> bool {
        let Some(target) = self.save_target(idx, path) else {
            return false;
        };
        if !self.may_write(idx, &target, force) {
            return false;
        }
        if !self.run_pre_save_hooks(idx, &target) {
            return false;
        }

        // The format-on-save / trim hooks may have rewritten the buffer
        // (via `set_content_undoable` → whole-buffer reset, or content
        // edits); settle at the end of the ex command fans those
        // changes into the syntax tree before the next render.

        let Some(written) = self.write_to_disk(idx, &target) else {
            return false;
        };
        self.report_written(&target.name, &written);
        self.mark_slot_written(idx, &target, written.trailing_nl);
        true
    }

    /// Name the file a write of slot `idx` goes to, or report why there is
    /// none.
    fn save_target(&mut self, idx: usize, path: Option<PathBuf>) -> Option<SaveTarget> {
        let typed = path.is_some();
        let Some(p) = path.or_else(|| self.slots[idx].filename.clone()) else {
            self.bus.error("E32: No file name");
            return None;
        };
        // `p` stays the buffer's name; the disk is reached through
        // `dest`. Decided first so a refused write has no effect.
        let dest = match confine_save_path(&p, typed) {
            Ok(dest) => dest,
            Err(e) => {
                self.bus.error(format!("E: {}: {e}", p.display()));
                return None;
            }
        };
        Some(SaveTarget {
            name: p,
            dest,
            typed,
        })
    }

    /// The checks before a write: whether `target` may be written, reporting
    /// why not. `force` overrides them.
    fn may_write(&mut self, idx: usize, target: &SaveTarget, force: bool) -> bool {
        // Vim semantics: `readonly` and a change on disk block writing the
        // buffer's OWN file; a different path (`:w other` / `:saveas`) is
        // blocked when it already exists. `!` overrides all three.
        // `self.slots[idx].settings()` is the single source of truth for
        // buffer-local options.
        let readonly = self.slots[idx].is_readonly();
        let SaveTarget {
            name: p,
            dest,
            typed,
        } = target;
        // Only now is `dest` a path the policy lets us look at.
        let own = self.slots[idx].filename.as_deref();
        let writing_own = !typed || own.is_some_and(|own| p == own || is_same_file(dest, own));
        if !force {
            if writing_own && readonly {
                self.bus.error(format!(
                    "E45: \"{}\": 'readonly' option is set (add ! to override)",
                    p.display()
                ));
                return false;
            }
            // Asks the disk itself: the watcher and `:checktime` may not
            // have noticed a change. A deleted file is written anew, and
            // the write itself reports a directory in the way. A device
            // or a fifo exists too, and needs `!` as in vim.
            let why = if writing_own {
                match self.slots[idx].on_disk(dest) {
                    Ok(OnDisk::Changed(_)) => Some("file has changed on disk"),
                    Ok(OnDisk::Appeared(_)) => Some("file exists"),
                    Ok(OnDisk::Unchanged | OnDisk::Deleted) | Err(_) => None,
                }
            } else {
                dest.exists().then_some("file exists")
            };
            if let Some(why) = why
                && !dest.is_dir()
            {
                self.bus.error(format!(
                    "E13: \"{}\": {why} (add ! to override)",
                    p.display()
                ));
                return false;
            }
        }
        true
    }

    /// The pre-save hooks: trim trailing whitespace, then format. Returns
    /// `false`, having reported it, when the formatter fails.
    fn run_pre_save_hooks(&mut self, idx: usize, target: &SaveTarget) -> bool {
        let SaveTarget { name: p, dest, .. } = target;
        // trim_trailing_whitespace runs first so that if format_on_save
        // is also on, the formatter sees already-trimmed input (formatters
        // like rustfmt/prettier normalise trailing whitespace themselves,
        // but trimming first keeps the two hooks independent and correct
        // on their own).
        //
        // Note: `:w!` is not distinguished from `:w` at the ExEffect
        // level in v1 — both hooks always fire when their option is true.
        let s = self.slots[idx].settings().clone();
        // Both hooks rewrite the buffer, so a buffer that cannot be
        // edited (`nomodifiable` or the blame view) skips them and
        // saves its text as it is.
        let editable = self.slot_unmodifiable_reason(idx).is_none();
        if editable
            && s.trim_trailing_whitespace
            && let Some(new_content) = trimmed_trailing_whitespace(&self.slots[idx])
        {
            self.set_content_undoable_for_slot(idx, &new_content);
        }
        // A formatter is a process, and can run code from the
        // project's config.
        if editable
            && s.format_on_save
            && !hjkl_engine::policy::shell_disabled()
            && let Some(formatter) = hjkl_mangler::formatter_for_path(p)
        {
            if !hjkl_mangler::is_tool_installed(formatter.tool_name()) {
                self.bus.warn(format!(
                    "format-on-save: {} not installed, skipping",
                    formatter.tool_name()
                ));
            } else {
                let content = self.slots[idx].buffer().content_joined();
                // `Path::parent()` of a bare relative filename is
                // `Some("")`, not `None`; an empty working dir makes
                // the formatter spawn fail with NotFound (misread as
                // "not installed"). Normalise empty → `.`.
                let project_root = match dest.parent() {
                    Some(par) if !par.as_os_str().is_empty() => par,
                    _ => std::path::Path::new("."),
                };
                match formatter.format(&content, project_root, None) {
                    Ok(formatted) => {
                        // Strip the single trailing newline that
                        // formatters (prettier, etc.) append — the
                        // buffer line model excludes the file-final
                        // EOL (matching file load), and save re-adds
                        // it. Without this the buffer gains a phantom
                        // empty last line after format-on-save.
                        let formatted = formatted.strip_suffix('\n').unwrap_or(&formatted);
                        self.set_content_undoable_for_slot(idx, formatted);
                    }
                    Err(e) => {
                        self.bus
                            .error(format!("format-on-save error: {}: {e}", p.display()));
                        return false;
                    }
                }
            }
            // No formatter registered for this extension → silent
            // fall-through (save proceeds unformatted).
        }
        true
    }

    /// Write slot `idx`'s buffer to `target`, creating missing parent
    /// directories. Reports a failure.
    fn write_to_disk(&mut self, idx: usize, target: &SaveTarget) -> Option<Written> {
        let SaveTarget { name: p, dest, .. } = target;
        // Reuse the per-dirty_gen Arc<String> from content_joined() so
        // saves share the same allocation that LSP / git / syntax paths
        // already paid for. Was View::lines().join() which re-cloned
        // every line (162k allocs on a 162k-row buffer).
        // Write in two pieces so the trailing newline doesn't force a
        // full-buffer clone just to push a byte.
        use hjkl_engine::Query;
        let joined = self.slots[idx].buffer().content_joined();
        let body: &[u8] = joined.as_bytes();
        // vim `'endofline'`/`'fixendofline'` — see
        // `save::EolState::trailing_newline` for the full rule (and
        // the one documented divergence from nvim).
        let fixendofline = self.slot_fixendofline(idx);
        let needs_trailing_nl = self.slots[idx].eol.trailing_newline(&joined, fixendofline);
        let line_count = self.slots[idx].buffer().line_count() as usize;
        let byte_count = body.len() + usize::from(needs_trailing_nl);
        // Create parent dir(s) if missing so writing into a fresh
        // path like ~/.config/hjkl/config.toml works first try.
        if let Some(parent) = dest.parent()
            && !parent.as_os_str().is_empty()
            && !parent.exists()
            && let Err(e) = std::fs::create_dir_all(parent)
        {
            self.bus.error(format!("E: {}: {e}", parent.display()));
            return None;
        }
        let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
        let write_result = save_file_durable(dest, body, needs_trailing_nl, &cwd);
        match write_result {
            Ok(()) => Some(Written {
                line_count,
                byte_count,
                trailing_nl: needs_trailing_nl,
            }),
            Err(e) => {
                self.bus.error(format!("E: {}: {e}", p.display()));
                None
            }
        }
    }

    /// Say that `p` was written, and how much.
    fn report_written(&mut self, p: &Path, written: &Written) {
        let Written {
            line_count,
            byte_count,
            ..
        } = written;
        self.bus.info(format!(
            "\"{}\" {}L, {}B written",
            p.display(),
            line_count,
            byte_count,
        ));
    }

    /// Bring slot `idx` and what follows its file up to date after `target`
    /// was written.
    fn mark_slot_written(&mut self, idx: usize, target: &SaveTarget, trailing_nl: bool) {
        let SaveTarget { name: p, dest, .. } = target;
        // Record disk metadata so checktime knows the new baseline.
        self.slots[idx].disk = DiskBaseline::record(p, dest);
        self.slots[idx].disk_state = DiskState::Synced;
        self.slots[idx].filename = Some(p.clone());
        self.slots[idx].git_repo_present = None; // re-probe for new path
        // Keep `"%` in sync when the buffer gets a (new) filename.
        self.registers
            .lock()
            .unwrap()
            .set_filename(Some(p.to_string_lossy().into_owned()));
        self.slots[idx].is_new_file = false;
        self.slots[idx].eol.newline_on_disk = trailing_nl;
        self.slots[idx].snapshot_saved();
        // Persist the last-moved cursor for cross-session
        // restore. Best-effort, keyed on the path
        // just written (slot.filename updated above).
        self.persist_slot_cursor(idx);
        // Persist the undo tree for cross-session undo/redo
        // Best-effort; the buffer IS the tree's
        // current node at save time, so the persisted `current`
        // matches the file just written.
        self.persist_slot_undofile(idx);
        // Update swap ownership for the saved file.
        self.swap_on_save(idx, p);
        if idx == self.focused_slot_idx() {
            self.refresh_git_signs_force();
        }
        // Tell the language server the file was saved so its
        // on-save flycheck (e.g. rust-analyzer clippy) re-runs.
        self.lsp_notify_save_slot(idx);
    }

    /// `:wa[!]` — write every changed buffer; `force` writes past the guards of
    /// [`Self::save_slot`]. Returns `false` when a changed buffer was not
    /// written, each one reported.
    pub(crate) fn write_all(&mut self, force: bool) -> bool {
        let mut written = 0usize;
        let mut failed = 0usize;
        for i in 0..self.slots.len() {
            if !self.is_dirty(i) || self.slots[i].is_special() {
                continue;
            }
            if self.slots[i].filename.is_none() {
                self.bus
                    .error(format!("E141: No file name for buffer {}", i + 1));
                failed += 1;
            } else if self.save_slot(i, None, force) {
                written += 1;
            } else {
                failed += 1;
            }
        }
        self.bus
            .info(format!("{written} buffer(s) written, {failed} failed"));
        failed == 0
    }

    /// `:q`, `:wq` and `:x`: write first when `save`, then close the focused
    /// window, else the active buffer, else leave the app.
    pub(super) fn quit_command(&mut self, force: bool, save: bool) {
        if save && !self.do_save(None, force) {
            // Save failed (E13 / E32 / E45 / IO error). Status_message
            // already set by do_save; refuse to exit so the user
            // doesn't lose unsaved content.
            return;
        }
        // Vim parity: :q with multiple windows closes the focused
        // window (same as :close). :q! with multiple windows also
        // just closes the focused window (force discards dirty state
        // for that window but doesn't quit the app).
        //
        // Whether there IS another window to fall back on is
        // `close_focused_window_checked`'s call, not this site's: an
        // open dock is a leaf too, so counting leaves here would turn
        // `:q` in the last editor into a window close that leaves the
        // dock as the last window. A refusal means "this really was
        // the last window", and quitting/`:bdelete` continues below.
        //
        // It also subsumes the old explicit dock branch: `:q` in a
        // dock closes that dock (like `:close` / `<C-w>c`, and like
        // vim in a quickfix window) rather than falling through to the
        // `buffer_delete` below and destroying the dock's scratch
        // slot.
        if self.close_focused_window_checked().is_ok() {
            return;
        }
        // E4: multi-slot — close active slot, stay in app. Counts real
        // buffers only: an open explorer or `:copen` dock must not
        // turn `:q` on the last file into a `:bdelete` that leaves the
        // dock's scratch buffer showing in the main window.
        if self.real_slot_count() > 1 {
            // A refused quit is E37; `buffer_delete` would call it E89.
            if !force && self.active_is_dirty() {
                self.refuse_unsaved(self.focused_slot_idx());
                return;
            }
            self.buffer_delete(force);
            return;
        }
        // Last window, last buffer: leaving the app.
        self.quit_all(force);
    }

    /// `:qa[!]` — quit all. Blocks when any slot is dirty unless `force`.
    ///
    /// `pub(crate)` so `key_route.rs`'s bare `<C-c>` handler can reuse the
    /// exact same all-slots dirty check and E37 message instead of exiting
    /// unconditionally (see the doc comment at that call site).
    pub(crate) fn quit_all(&mut self, force: bool) {
        if !force && self.refuse_unsaved_changes() {
            return;
        }
        self.discard_unsaved = force;
        self.exit_requested = true;
    }

    /// Returns `true`, having reported E37 for the first dirty slot, when any
    /// non-special buffer has unsaved changes.
    ///
    /// Special scratch buffers (explorer, quickfix, cmdline) are programmatic
    /// (no file, never user-saved) — they must never block a quit, like
    /// they're skipped by `:bnext`/pickers.
    pub(crate) fn refuse_unsaved_changes(&mut self) -> bool {
        let Some(idx) =
            (0..self.slots.len()).find(|&i| !self.slots[i].is_special() && self.is_dirty(i))
        else {
            return false;
        };
        self.refuse_unsaved(idx);
        true
    }

    /// Say that the unsaved changes of slot `idx` stop the command.
    pub(super) fn refuse_unsaved(&mut self, idx: usize) {
        let name = self.slots[idx]
            .filename
            .as_ref()
            .map_or_else(|| "[No Name]".into(), |p| p.display().to_string());
        self.bus.error(format!(
            "E37: No write since last change for buffer \"{name}\" (add ! to override)"
        ));
    }

    /// `:wqa[!]` / `:xa[!]` — write every changed buffer, then quit unless one
    /// was not written.
    pub(crate) fn write_quit_all(&mut self, force: bool) {
        if self.write_all(force) {
            self.quit_all(false);
        }
    }
}
