//! Applying the effect an ex command returned.

use hjkl_ex::ExEffect;
use hjkl_info_popup::InfoPopup;
use std::path::PathBuf;

use super::super::App;
use super::super::Origin;
use super::ex_error_text;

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
            ExEffect::Quit { force, save } => self.quit_command(force, save),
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
                self.start_confirm_substitute(matches, origin);
            }
        }
    }
}
