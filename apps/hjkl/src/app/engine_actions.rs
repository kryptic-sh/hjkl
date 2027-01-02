//! Engine-action sub-dispatcher for `App::dispatch_action`.
//!
//! Handles variants that mutate the active editor engine directly:
//!   - DotRepeat
//!   - Motion
//!   - VisualOp (charwise / linewise / block visual operators; in
//!     `visual_actions`)
//!   - EnterInsertI / EnterInsertShiftI / EnterInsertA / EnterInsertShiftA
//!   - EnterInsertO / EnterInsertShiftO / EnterReplace
//!   - DeleteCharForward / DeleteCharBackward
//!   - SubstituteChar / SubstituteLine
//!   - DeleteToEol / ChangeToEol / YankToEol
//!   - JoinLine / ToggleCase / PasteAfter / PasteBefore
//!   - Undo / Redo
//!   - JumpBack / JumpForward
//!   - ScrollLine
//!   - SearchRepeat / WordSearch
//!   - EnterVisualChar / EnterVisualLine / EnterVisualBlock (in
//!     `visual_actions`)
//!   - ReenterLastVisual / VisualToggleAnchor (in `visual_actions`)
//!   - Replay (in `mapping_replay`)

use crate::keymap_actions::AppAction;
use hjkl_vim::VimEditorExt;

use super::{
    App,
    Origin,
};

impl App {
    /// Leave visual mode by feeding `Esc` to the active editor. The engine's
    /// visual-exit hook records the `<` / `>` marks, so a following `:'<,'>`
    /// resolves and an operator sees the selection ended.
    pub(crate) fn exit_visual_mode(&mut self) {
        use ttyr::event::{
            KeyCode,
            KeyEvent as CtKeyEvent,
            KeyModifiers,
        };
        hjkl_vim_tui::handle_key(
            self.active_editor_mut(),
            &CtKeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        );
    }

    /// Dispatch an engine-mutating [`AppAction`] with the given (already-clamped)
    /// count. Called by the top-level `dispatch_action` for all variants that
    /// directly call into `Editor` or the vim-FSM replay path.
    pub(crate) fn dispatch_engine_action(
        &mut self,
        action: AppAction,
        _count: usize,
        origin: Origin,
    ) {
        match action {
            AppAction::DotRepeat { .. }
            | AppAction::DeleteCharForward { .. }
            | AppAction::DeleteCharBackward { .. }
            | AppAction::SubstituteChar { .. }
            | AppAction::SubstituteLine { .. }
            | AppAction::DeleteToEol
            | AppAction::ChangeToEol
            | AppAction::YankToEol { .. }
            | AppAction::JoinLine { .. }
            | AppAction::ToggleCase { .. }
            | AppAction::PasteAfter { .. }
            | AppAction::PasteBefore { .. }
            | AppAction::Undo
            | AppAction::Redo => self.dispatch_edit_action(action),
            AppAction::Motion { .. }
            | AppAction::JumpBack { .. }
            | AppAction::JumpForward { .. }
            | AppAction::ScrollLine { .. }
            | AppAction::SearchRepeat { .. }
            | AppAction::WordSearch { .. } => self.dispatch_motion_action(action),
            AppAction::VisualOp {
                op,
                count: action_count,
            } => self.apply_visual_op(op, action_count, origin),
            AppAction::EnterInsertI { .. }
            | AppAction::EnterInsertShiftI { .. }
            | AppAction::EnterInsertA { .. }
            | AppAction::EnterInsertShiftA { .. }
            | AppAction::EnterInsertO { .. }
            | AppAction::EnterInsertShiftO { .. }
            | AppAction::EnterReplace { .. } => self.dispatch_insert_entry_action(action),
            AppAction::EnterVisualChar
            | AppAction::EnterVisualLine
            | AppAction::EnterVisualBlock
            | AppAction::ReenterLastVisual
            | AppAction::VisualToggleAnchor => self.dispatch_visual_mode_action(action),

            AppAction::Replay { keys, recursive } => self.replay_mapping(keys, recursive),

            // Any non-engine action routed here is a logic error — ignore silently.
            _ => {}
        }
    }

    /// Enter Insert or Replace mode.
    fn dispatch_insert_entry_action(&mut self, action: AppAction) {
        match action {
            // ── Phase 6.4: insert-mode entry ──────────────────────────────
            AppAction::EnterInsertI {
                count: action_count,
            } => {
                let n = self.take_action_count(action_count);
                self.active_editor_mut().enter_insert_i(n.max(1));
                self.sync_after_engine_mutation();
            }
            AppAction::EnterInsertShiftI {
                count: action_count,
            } => {
                let n = self.take_action_count(action_count);
                self.active_editor_mut().enter_insert_shift_i(n.max(1));
                self.sync_after_engine_mutation();
            }
            AppAction::EnterInsertA {
                count: action_count,
            } => {
                let n = self.take_action_count(action_count);
                self.active_editor_mut().enter_insert_a(n.max(1));
                self.sync_after_engine_mutation();
            }
            AppAction::EnterInsertShiftA {
                count: action_count,
            } => {
                let n = self.take_action_count(action_count);
                self.active_editor_mut().enter_insert_shift_a(n.max(1));
                self.sync_after_engine_mutation();
            }
            AppAction::EnterInsertO {
                count: action_count,
            } => {
                let n = self.take_action_count(action_count);
                self.active_editor_mut().open_line_below(n.max(1));
                self.sync_after_engine_mutation();
            }
            AppAction::EnterInsertShiftO {
                count: action_count,
            } => {
                let n = self.take_action_count(action_count);
                self.active_editor_mut().open_line_above(n.max(1));
                self.sync_after_engine_mutation();
            }
            AppAction::EnterReplace {
                count: action_count,
            } => {
                let n = self.take_action_count(action_count);
                self.active_editor_mut().enter_replace_mode(n.max(1));
                self.sync_after_engine_mutation();
            }

            // Any non-insert-entry action routed here is a logic error — ignore silently.
            _ => {}
        }
    }

    /// Change, yank, paste, repeat and undo.
    fn dispatch_edit_action(&mut self, action: AppAction) {
        match action {
            AppAction::DotRepeat {
                count: action_count,
            } => {
                // `.` dot-repeat. vim `[count].` *replaces* the change's stored
                // count (`:h .`); a plain `.` reuses it. The `.` keybinding
                // always carries `action_count == 1`, so an explicit count only
                // arrives via the typed count prefix — pass 0 when there is none
                // so the engine keeps the original count.
                let (n, had_count) = self.take_action_count_explicit(action_count);
                self.active_editor_mut()
                    .replay_last_change(if had_count { n.max(1) } else { 0 });
                self.sync_after_engine_mutation();
            }

            // ── Phase 6.4: char / line mutation ops ───────────────────────
            AppAction::DeleteCharForward {
                count: action_count,
            } => {
                let n = self.take_action_count(action_count);
                self.active_editor_mut().delete_char_forward(n.max(1));
                self.sync_after_engine_mutation();
            }
            AppAction::DeleteCharBackward {
                count: action_count,
            } => {
                let n = self.take_action_count(action_count);
                self.active_editor_mut().delete_char_backward(n.max(1));
                self.sync_after_engine_mutation();
            }
            AppAction::SubstituteChar {
                count: action_count,
            } => {
                let n = self.take_action_count(action_count);
                self.active_editor_mut().substitute_char(n.max(1));
                self.sync_after_engine_mutation();
            }
            AppAction::SubstituteLine {
                count: action_count,
            } => {
                let n = self.take_action_count(action_count);
                self.active_editor_mut().substitute_line(n.max(1));
                self.sync_after_engine_mutation();
            }
            AppAction::DeleteToEol => {
                // These two action variants carry no count of their own (and
                // drop any pending one), so they are always the bare `D` / `C`.
                // The counted forms go through the vim normal-mode dispatch.
                self.pending_count.reset();
                self.active_editor_mut().delete_to_eol(1);
                self.sync_after_engine_mutation();
            }
            AppAction::ChangeToEol => {
                self.pending_count.reset();
                self.active_editor_mut().change_to_eol(1);
                self.sync_after_engine_mutation();
            }
            AppAction::YankToEol {
                count: action_count,
            } => {
                let n = self.take_action_count(action_count);
                self.active_editor_mut().yank_to_eol(n.max(1));
                self.sync_after_engine_mutation();
            }
            AppAction::JoinLine {
                count: action_count,
            } => {
                let n = self.take_action_count(action_count);
                // Vim join default is 2 (join current + 1 following line).
                self.active_editor_mut().join_line(n.max(1));
                self.sync_after_engine_mutation();
            }
            AppAction::ToggleCase {
                count: action_count,
            } => {
                let n = self.take_action_count(action_count);
                self.active_editor_mut().toggle_case_at_cursor(n.max(1));
                self.sync_after_engine_mutation();
            }
            AppAction::PasteAfter {
                count: action_count,
            } => {
                let n = self.take_action_count(action_count);
                self.active_editor_mut().paste_after(n.max(1));
                self.sync_after_engine_mutation();
            }
            AppAction::PasteBefore {
                count: action_count,
            } => {
                let n = self.take_action_count(action_count);
                self.active_editor_mut().paste_before(n.max(1));
                self.sync_after_engine_mutation();
            }

            // ── Phase 6.4: undo / redo ────────────────────────────────────
            AppAction::Undo => {
                self.pending_count.reset();
                self.active_editor_mut().undo();
                self.sync_after_engine_mutation();
            }
            AppAction::Redo => {
                self.pending_count.reset();
                self.active_editor_mut().redo();
                self.sync_after_engine_mutation();
            }

            // Any non-edit action routed here is a logic error — ignore silently.
            _ => {}
        }
    }

    /// Move the cursor or scroll the view.
    fn dispatch_motion_action(&mut self, action: AppAction) {
        match action {
            AppAction::Motion {
                kind,
                count: action_count,
            } => {
                // Use buffered count-prefix if present, otherwise the action count.
                let n = self.take_action_count(action_count);
                self.active_editor_mut().apply_motion(kind, n);
            }

            // ── Phase 6.4: jumplist ───────────────────────────────────────
            AppAction::JumpBack {
                count: action_count,
            } => {
                let n = self.take_action_count(action_count);
                self.active_editor_mut().jump_back(n.max(1));
                self.sync_after_engine_mutation();
            }
            AppAction::JumpForward {
                count: action_count,
            } => {
                let n = self.take_action_count(action_count);
                self.active_editor_mut().jump_forward(n.max(1));
                self.sync_after_engine_mutation();
            }

            // ── Phase 6.4: scroll ops ──────────────────────────────────────
            AppAction::ScrollLine {
                dir,
                count: action_count,
            } => {
                let n = self.take_action_count(action_count);
                self.active_editor_mut().scroll_line(dir, n.max(1));
                self.sync_after_engine_mutation();
            }

            // ── Phase 6.4: search repeat ───────────────────────────────────
            AppAction::SearchRepeat {
                forward,
                count: action_count,
            } => {
                let n = self.take_action_count(action_count);
                self.active_editor_mut().search_repeat(forward, n.max(1));
                self.sync_after_engine_mutation();
            }
            AppAction::WordSearch {
                forward,
                whole_word,
                count: action_count,
            } => {
                let n = self.take_action_count(action_count);
                self.active_editor_mut()
                    .word_search(forward, whole_word, n.max(1));
                self.sync_after_engine_mutation();
            }

            // Any non-motion action routed here is a logic error — ignore silently.
            _ => {}
        }
    }
}
