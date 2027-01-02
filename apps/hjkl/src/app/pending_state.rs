//! The route steps for a chord held in [`App::pending_state`].

use super::App;
use super::Origin;
use hjkl_vim::{
    Key as VimKey,
    Outcome,
    VimEditorExt,
};
use ttyr::event::KeyCode;

impl App {
    /// Take the `:`, `/` or `?` of `q:`, `q/` and `q?`, which open the
    /// command-line window.
    pub(super) fn take_macro_target_key(
        &mut self,
        key: &ttyr::event::KeyEvent,
        origin: Origin,
    ) -> bool {
        if matches!(
            self.pending_state,
            Some(hjkl_vim::PendingState::RecordMacroTarget)
        ) && key.modifiers == ttyr::event::KeyModifiers::NONE
        {
            let kind = match key.key {
                KeyCode::Char(':') => Some(crate::app::CmdLineKind::Ex),
                KeyCode::Char('/') => Some(crate::app::CmdLineKind::SearchForward),
                KeyCode::Char('?') => Some(crate::app::CmdLineKind::SearchBackward),
                _ => None,
            };
            if let Some(ck) = kind {
                self.finish_pending_state();
                self.open_cmdline_window(ck, None, self.key_prompt_origin(origin));
                return true;
            }
        }
        false
    }

    /// Step the pending chord with `key`. Returns `false` with no chord
    /// pending, and for a key with no `VimKey` (arrows, function keys), which
    /// never reaches the reducer and leaves the chord pending. That is the only
    /// such case: `hjkl_vim::step` never returns `Forward`.
    pub(super) fn take_pending_state_key(
        &mut self,
        key: &ttyr::event::KeyEvent,
        origin: Origin,
    ) -> bool {
        if let Some(state) = self.pending_state {
            let vim_key = match key.key {
                KeyCode::Char(c) => Some(VimKey::Char(c)),
                KeyCode::Esc => Some(VimKey::Esc),
                KeyCode::Enter => Some(VimKey::Enter),
                KeyCode::Backspace => Some(VimKey::Backspace),
                KeyCode::Tab => Some(VimKey::Tab),
                _ => None,
            };
            if let Some(vk) = vim_key {
                match hjkl_vim::step(state, vk) {
                    Outcome::Wait(new_state) => {
                        self.pending_state = Some(new_state);
                        return true;
                    }
                    Outcome::Commit(cmd) => {
                        self.commit_pending_cmd(cmd, origin);
                        return true;
                    }
                    Outcome::Cancel => {
                        self.finish_pending_state();
                        return true;
                    }
                    Outcome::Forward => {
                        // State stays alive; fall through to step (2) in the caller.
                    }
                }
            }
        }
        false
    }

    /// Run the command a completed chord committed.
    fn commit_pending_cmd(&mut self, cmd: hjkl_vim::EngineCmd, origin: Origin) {
        match cmd {
            hjkl_vim::EngineCmd::ReplaceChar { ch, count } => {
                self.finish_pending_state();
                self.active_editor_mut().replace_char_at(ch, count);
                self.sync_after_engine_mutation();
            }
            hjkl_vim::EngineCmd::FindChar {
                ch,
                forward,
                till,
                count,
            } => {
                self.finish_pending_state();
                self.active_editor_mut().find_char(ch, forward, till, count);
                self.sync_after_engine_mutation();
            }
            hjkl_vim::EngineCmd::AfterGChord { ch, count } => {
                self.commit_g_chord(ch, count, origin);
            }
            hjkl_vim::EngineCmd::AfterZChord { ch, count } => {
                self.finish_pending_state();
                // All z-chords delegate directly to the engine.
                self.active_editor_mut().after_z(ch, count);
                self.sync_after_engine_mutation();
            }
            hjkl_vim::EngineCmd::ApplyOpMotion {
                op,
                motion_key,
                total_count,
            } => {
                self.commit_op_motion(op, motion_key, total_count, origin);
            }
            hjkl_vim::EngineCmd::ApplyOpDouble { op, total_count } => {
                self.commit_op_double(op, total_count, origin);
            }
            hjkl_vim::EngineCmd::ApplyOpTextObj {
                op,
                ch,
                inner,
                total_count,
            } => {
                self.commit_op_text_obj(op, ch, inner, total_count);
            }
            hjkl_vim::EngineCmd::ApplyOpG {
                op,
                ch,
                total_count,
            } => {
                self.commit_op_g(op, ch, total_count);
            }
            hjkl_vim::EngineCmd::ApplyOpFind {
                op,
                ch,
                forward,
                till,
                total_count,
            } => {
                self.commit_op_find(op, ch, forward, till, total_count);
            }
            hjkl_vim::EngineCmd::ApplyOpMark { op, ch, linewise } => {
                self.commit_op_mark(op, ch, linewise);
            }
            hjkl_vim::EngineCmd::SetPendingRegister { reg } => {
                self.finish_pending_state();
                self.active_editor_mut().set_pending_register(reg);
            }
            hjkl_vim::EngineCmd::SetMark { ch } => {
                self.finish_pending_state();
                self.active_editor_mut().set_mark_at_cursor(ch);
                // No sync needed — set_mark_at_cursor does not move cursor.
            }
            hjkl_vim::EngineCmd::GotoMarkLine { ch } => {
                self.finish_pending_state();
                let jump = self.active_editor_mut().try_goto_mark_line(ch);
                self.apply_mark_jump(jump, true);
            }
            hjkl_vim::EngineCmd::GotoMarkChar { ch } => {
                self.finish_pending_state();
                let jump = self.active_editor_mut().try_goto_mark_char(ch);
                self.apply_mark_jump(jump, false);
            }
            hjkl_vim::EngineCmd::StartMacroRecord { reg } => {
                // `q{reg}` chord completed — begin recording. The
                // bookkeeping key (`q` itself) was already excluded from
                // the recording by QChord's pending-count reset path;
                // this register-char is also a bookkeeping key (it names
                // the register, not a replay action), so the recorder hook
                // in `route_chord_key` must skip it. We clear pending_state before
                // returning so the hook sees None and skips naturally.
                self.finish_pending_state();
                self.active_editor_mut().start_macro_record(reg);
                // Do NOT call the recorder hook here — the register char is
                // bookkeeping, not a recorded keystroke. Return immediately.
            }
            hjkl_vim::EngineCmd::PlayMacro { reg, count } => {
                self.finish_pending_state();
                if reg == ':' {
                    // `@:` — repeat last ex command. App-side storage,
                    // NOT routed through engine.play_macro (which would
                    // look in a register). count > 1 → repeat N times
                    // (vim semantics). Phase 5d of kryptic-sh/hjkl#71.
                    for _ in 0..count.max(1) {
                        if self.replay_last_ex().exit {
                            break;
                        }
                    }
                    return;
                }
                // `@{reg}` chord completed — run (or splice into) the
                // iterative replay work queue. NEVER recurses: a
                // nested `@{reg}` inside a playing macro splices its
                // keys into the front of the active queue instead of
                // re-entering this arm's drain loop (audit R2).
                self.play_macro_chord(reg, count);
            }
        }
    }
}
