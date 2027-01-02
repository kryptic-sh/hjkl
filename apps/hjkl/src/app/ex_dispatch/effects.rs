//! Applying the effect an ex command returned.

use hjkl_ex::ExEffect;
use hjkl_info_popup::InfoPopup;
use std::path::PathBuf;

// Used when handling SubstituteConfirm to compute char-column from byte offset.
use hjkl_buffer::rope_line_str;

use super::super::App;
use super::super::Origin;
use super::ex_error_text;

/// The refusal for a `:s///c` whose origin cannot show a prompt
/// ([`Origin::can_prompt`]): an unanswerable prompt would hang the session, so
/// the command reports this and leaves the buffer unchanged.
const SUBSTITUTE_CONFIRM_NEEDS_PROMPT: &str =
    ":s///c needs a prompt, which this caller cannot show";

impl App {
    /// Apply the side-effects encoded in an [`ExEffect`] value.
    ///
    /// Extracted from `dispatch_ex` so every table/default handler and the
    /// editor-registry path can share identical effect handling without
    /// duplicating the match arms. `origin` is the caller's origin, which
    /// decides whether a prompt may be shown ([`Origin::can_prompt`]).
    pub(crate) fn handle_ex_effect(&mut self, effect: ExEffect, origin: Origin) {
        match effect {
            ExEffect::None => {}
            ExEffect::Ok => {}
            ExEffect::Save { force } => {
                self.do_save(None, force);
            }
            ExEffect::SaveAs { path, force } => {
                self.do_save(Some(PathBuf::from(path)), force);
            }
            ExEffect::Quit { force, save } => {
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
            ExEffect::Substituted {
                count,
                lines_changed,
            } => {
                if count == 0 {
                    self.bus.warn("Pattern not found");
                } else {
                    self.bus
                        .info(format!("{count} substitutions on {lines_changed} lines"));
                }
            }
            ExEffect::InfoTitled { title, content } => {
                self.info_popup = Some(InfoPopup::new(title, content));
            }
            ExEffect::Info(msg) => {
                if msg.contains('\n') {
                    self.info_popup = Some(InfoPopup::new("info", msg));
                } else {
                    self.bus.info(msg);
                }
            }
            ExEffect::Error(msg) => {
                self.bus.error(ex_error_text(&msg));
            }
            ExEffect::Unknown(c) => {
                self.bus.error(format!("E492: Not an editor command: :{c}"));
            }
            ExEffect::EditFile { path, force } => {
                self.do_edit(&path, force);
            }
            ExEffect::BufferDelete { force, wipe } => {
                if wipe {
                    self.buffer_wipe(force);
                } else {
                    self.buffer_delete(force);
                }
            }
            ExEffect::PutRegister {
                reg,
                above,
                target_line,
            } => {
                self.do_put_register(reg, above, target_line);
            }
            ExEffect::SaveAndRename { path, force } => {
                // `:saveas[!] {path}`: write to path AND update the buffer's identity.
                // save_slot already updates slot.filename when saving to a new path.
                // `{path}` can be the buffer's own file, which the checks of
                // `save_slot` then guard.
                let p = PathBuf::from(&path);
                let idx = self.focused_slot_idx();
                self.save_slot(idx, Some(p), force);
            }
            ExEffect::RenameBuffer { name } => {
                // `:file {name}`: rename buffer in-memory without writing.
                let idx = self.focused_slot_idx();
                let p = PathBuf::from(&name);
                self.slots[idx].filename = Some(p.clone());
                self.slots[idx].git_repo_present = None; // re-probe for new path
                self.registers.lock().unwrap().set_filename(Some(name));
                self.swap_on_rename(idx, &p);
                self.bus.info(format!("\"{}\" [Not edited]", p.display()));
            }
            ExEffect::Cwd(new_cwd) => {
                // `:cd` already applied std::env::set_current_dir; relative slot
                // filenames now resolve differently, so refresh their watches.
                self.fs_watch_sync();
                self.bus.info(new_cwd);
            }
            ExEffect::Redraw { clear } => {
                if clear {
                    // `:redraw!` — clear the terminal before the next draw.
                    self.force_clear_screen = true;
                }
                // `:redraw` (no `!`) — ratatui's diff-based renderer will
                // repaint on the next event-loop tick without a full clear.
            }
            ExEffect::Preserve => {
                // Force-write the swap for the active slot immediately.
                let idx = self.focused_slot_idx();
                self.write_swap_for_slot(idx);
            }
            ExEffect::Recover(path) => {
                self.do_recover(&path);
            }
            ExEffect::Quickfix(cmd) => {
                self.handle_quickfix_command(cmd);
            }
            ExEffect::Location(cmd) => {
                self.handle_loclist_command(cmd);
            }
            ExEffect::SubstituteConfirm { matches } => {
                if matches.is_empty() {
                    self.bus.warn("Pattern not found");
                    return;
                }
                // A caller that cannot answer a prompt gets an error instead
                // of a prompt nobody can show, and the buffer stays untouched.
                if !origin.can_prompt() {
                    self.bus
                        .error(ex_error_text(SUBSTITUTE_CONFIRM_NEEDS_PROMPT));
                    return;
                }
                let len = matches.len();
                // Jump cursor to the first match so it is visible.
                //
                // `row` / `byte_start` were recorded when the match set was
                // collected, and nothing structurally prevents the buffer from
                // having changed since. A stale row would panic in
                // `rope.line()` and a stale (or non-boundary) byte offset would
                // panic slicing the line, so both are treated as untrusted:
                // clamp the row, and fall back to the line's char count when
                // the offset does not name a real prefix. Landing the cursor in
                // the wrong place is recoverable; taking down the editor over a
                // `:s///c` prompt is not.
                let (first_row, first_col) = {
                    let rope = hjkl_engine::Query::rope(self.active_editor().buffer());
                    let row = (matches[0].row as usize).min(rope.len_lines().saturating_sub(1));
                    let line = rope_line_str(&rope, row);
                    let col = line
                        .get(..matches[0].byte_start as usize)
                        .map_or_else(|| line.chars().count(), |p| p.chars().count());
                    (row, col)
                };
                self.active_editor_mut().jump_cursor(first_row, first_col);
                self.sync_after_engine_mutation();

                self.confirming_substitute = Some(crate::app::ConfirmingSubstitute {
                    buffer_id: self.active().buffer_id,
                    matches,
                    accepted: vec![false; len],
                    idx: 0,
                });
                // Status line renders the prompt by reading confirming_substitute directly.
            }
        }
    }
}
