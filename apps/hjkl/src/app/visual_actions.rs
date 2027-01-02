//! Visual-mode key actions.

use crate::keymap_actions::AppAction;
use hjkl_vim::VimEditorExt;

use super::{
    App,
    Origin,
};

impl App {
    /// Run `op` over the visual selection of the active editor.
    pub(super) fn apply_visual_op(
        &mut self,
        op: hjkl_vim::OperatorKind,
        action_count: u32,
        origin: Origin,
    ) {
        // Use buffered count-prefix if present, otherwise the action default.
        let n = self.take_action_count(action_count);
        // Resolve the active visual range from the engine. The RangeKind
        // must match the visual mode so the range-mutation primitives apply
        // the correct inclusion semantics.
        //
        // Phase 4e follow-ups: all three visual modes now route through the
        // public range-mutation primitives rather than falling back to the
        // engine FSM:
        //   - Visual: pending_register now read from engine getter (gap fixed)
        //   - VisualLine: guard fix in run_operator_over_range allows single-
        //     row linewise, so FSM fallback for d/y/c is removed
        //   - VisualBlock: delete_block / yank_block / change_block / indent_block
        //     now exposed (gap fixed), FSM fallback removed
        use hjkl_engine::VimMode;
        let vim_mode = self.active_editor().vim_mode();
        // Read the user's pending register selection BEFORE the match so all
        // three mode arms can use it. pending_register() does not clear the
        // selection — the engine clears it when the next operator fires.
        let register = self.active_editor().pending_register().unwrap_or('"');
        match vim_mode {
            VimMode::VisualBlock => self.visual_block_op(op, n, register, origin),
            VimMode::Visual => self.visual_char_op(op, n, register, origin),
            VimMode::VisualLine => self.visual_line_op(op, n, register, origin),
            _ => {
                // Not in a visual mode — keymap bound VisualOp but
                // engine is in Normal/Insert/etc. Shouldn't happen;
                // bail silently.
            }
        }
    }

    /// [`Self::apply_visual_op`] over a blockwise selection.
    fn visual_block_op(
        &mut self,
        op: hjkl_vim::OperatorKind,
        n: usize,
        register: char,
        origin: Origin,
    ) {
        // Rectangular selection — use block-shape primitives.
        let Some((top_row, bot_row, left_col, right_col)) = self.active_editor().block_highlight()
        else {
            return;
        };
        match op {
            hjkl_vim::OperatorKind::Delete => {
                self.active_editor_mut()
                    .delete_block(top_row, bot_row, left_col, right_col, register);
            }
            hjkl_vim::OperatorKind::Yank => {
                self.active_editor_mut()
                    .yank_block(top_row, bot_row, left_col, right_col, register);
            }
            hjkl_vim::OperatorKind::Change => {
                self.active_editor_mut()
                    .change_block(top_row, bot_row, left_col, right_col, register);
                // change_block enters Insert (BlockChange reason);
                // no Esc needed.
                return;
            }
            hjkl_vim::OperatorKind::Indent => {
                self.active_editor_mut()
                    .indent_block(top_row, bot_row, left_col, right_col, n as i32);
            }
            hjkl_vim::OperatorKind::Outdent => {
                self.active_editor_mut().indent_block(
                    top_row,
                    bot_row,
                    left_col,
                    right_col,
                    -(n as i32),
                );
            }
            hjkl_vim::OperatorKind::AutoIndent => {
                // Visual-block =: submit async formatter with the
                // visual selection row range; fall back to dumb algo.
                let range = hjkl_mangler::RangeSpec {
                    start_row: top_row,
                    end_row: bot_row,
                };
                self.format_or_auto_indent(Some(range), |app| {
                    app.active_editor_mut()
                        .auto_indent_range((top_row, 0), (bot_row, 0));
                });
            }
            hjkl_vim::OperatorKind::Filter => {
                // Visual-block !: filter the row range through a shell command.
                // Exit visual mode first, then open the filter prompt — unless
                // the origin cannot answer the prompt, which changes nothing.
                if self.open_filter_prompt(top_row, bot_row, self.key_prompt_origin(origin)) {
                    self.exit_visual_mode();
                }
                return;
            }
            hjkl_vim::OperatorKind::Comment => {
                // Visual-block gc: toggle comments on the row range.
                self.active_editor_mut()
                    .toggle_comment_range(top_row, bot_row);
            }
            _ => return,
        }
        // Exit visual mode after the op (except Change above).
        self.exit_visual_mode();
    }

    /// [`Self::apply_visual_op`] over a charwise selection.
    fn visual_char_op(
        &mut self,
        op: hjkl_vim::OperatorKind,
        n: usize,
        register: char,
        origin: Origin,
    ) {
        // Charwise visual selection — inclusive on both ends.
        let Some((start, end)) = self.active_editor().char_highlight() else {
            return;
        };
        // The text operators take the line break of a selection
        // ending on a line's NUL (`vi{d`); the row operators
        // below keep the raw selection.
        let (from, to, kind) = hjkl_vim::charwise_visual_range(self.active_editor(), start, end);
        match op {
            hjkl_vim::OperatorKind::Delete => {
                self.active_editor_mut()
                    .delete_range(from, to, kind, register);
            }
            hjkl_vim::OperatorKind::Yank => {
                self.active_editor_mut()
                    .yank_range(from, to, kind, register);
            }
            hjkl_vim::OperatorKind::Change => {
                self.active_editor_mut()
                    .change_range(from, to, kind, register);
                // change_range transitions to Insert via
                // begin_insert_noundo — no explicit mode-set needed.
                return;
            }
            hjkl_vim::OperatorKind::Indent => {
                self.active_editor_mut()
                    .indent_range(start, end, n as i32, 0);
            }
            hjkl_vim::OperatorKind::Outdent => {
                self.active_editor_mut()
                    .indent_range(start, end, -(n as i32), 0);
            }
            hjkl_vim::OperatorKind::AutoIndent => {
                // Visual-charwise =: submit async formatter with the
                // visual selection row range; fall back to dumb algo.
                let (min_r, max_r) = (start.0.min(end.0), start.0.max(end.0));
                let range = hjkl_mangler::RangeSpec {
                    start_row: min_r,
                    end_row: max_r,
                };
                self.format_or_auto_indent(Some(range), |app| {
                    app.active_editor_mut().auto_indent_range(start, end);
                });
            }
            hjkl_vim::OperatorKind::Filter => {
                // Visual-charwise !: filter the row range through a shell command.
                let (min_r, max_r) = (start.0.min(end.0), start.0.max(end.0));
                // Exit visual mode first, then open the filter prompt — unless
                // the origin cannot answer the prompt, which changes nothing.
                if self.open_filter_prompt(min_r, max_r, self.key_prompt_origin(origin)) {
                    self.exit_visual_mode();
                }
                return;
            }
            hjkl_vim::OperatorKind::Comment => {
                // Visual-charwise gc: toggle comments on the row range.
                let (min_r, max_r) = (start.0.min(end.0), start.0.max(end.0));
                self.active_editor_mut().toggle_comment_range(min_r, max_r);
            }
            _ => return,
        }
        // Exit visual mode after the op (except Change, which already
        // transitioned to Insert above).
        self.exit_visual_mode();
    }

    /// [`Self::apply_visual_op`] over a linewise selection.
    fn visual_line_op(
        &mut self,
        op: hjkl_vim::OperatorKind,
        n: usize,
        register: char,
        origin: Origin,
    ) {
        use hjkl_engine::RangeKind;
        // Linewise visual selection — full rows.
        // Option (a): pass (top_row, 0) and (bot_row, usize::MAX)
        // with RangeKind::Linewise. The engine's run_operator_over_range
        // handles Linewise semantics; read_vim_range / cut_vim_range
        // snap to full line boundaries regardless of the col values.
        // The Phase 4e guard fix allows single-row (top==bot) Linewise
        // ranges, so this path works for both single and multi-line.
        let Some((top_row, bot_row)) = self.active_editor().line_highlight() else {
            return;
        };
        let kind = RangeKind::Linewise;
        match op {
            hjkl_vim::OperatorKind::Delete => {
                self.active_editor_mut().delete_range(
                    (top_row, 0),
                    (bot_row, usize::MAX),
                    kind,
                    register,
                );
            }
            hjkl_vim::OperatorKind::Yank => {
                self.active_editor_mut().yank_range(
                    (top_row, 0),
                    (bot_row, usize::MAX),
                    kind,
                    register,
                );
            }
            hjkl_vim::OperatorKind::Change => {
                self.active_editor_mut().change_range(
                    (top_row, 0),
                    (bot_row, usize::MAX),
                    kind,
                    register,
                );
                // change_range enters Insert mode.
                return;
            }
            hjkl_vim::OperatorKind::Indent => {
                self.active_editor_mut()
                    .indent_range((top_row, 0), (bot_row, 0), n as i32, 0);
            }
            hjkl_vim::OperatorKind::Outdent => {
                self.active_editor_mut()
                    .indent_range((top_row, 0), (bot_row, 0), -(n as i32), 0);
            }
            hjkl_vim::OperatorKind::AutoIndent => {
                // Visual-line =: submit async formatter with the
                // visual selection row range; fall back to dumb algo.
                let range = hjkl_mangler::RangeSpec {
                    start_row: top_row,
                    end_row: bot_row,
                };
                self.format_or_auto_indent(Some(range), |app| {
                    app.active_editor_mut()
                        .auto_indent_range((top_row, 0), (bot_row, 0));
                });
            }
            hjkl_vim::OperatorKind::Filter => {
                // Visual-line !: filter the row range through a shell command.
                // Exit visual mode first, then open the filter prompt — unless
                // the origin cannot answer the prompt, which changes nothing.
                if self.open_filter_prompt(top_row, bot_row, self.key_prompt_origin(origin)) {
                    self.exit_visual_mode();
                }
                return;
            }
            hjkl_vim::OperatorKind::Comment => {
                // Visual-line gc: toggle comments on the row range.
                self.active_editor_mut()
                    .toggle_comment_range(top_row, bot_row);
            }
            _ => return,
        }
        // Exit visual mode after the op (except Change above).
        self.exit_visual_mode();
    }

    /// Enter, restore or flip a visual selection.
    pub(super) fn dispatch_visual_mode_action(&mut self, action: AppAction) {
        match action {
            // ── Phase 6.4: visual entry / toggle ──────────────────────────
            AppAction::EnterVisualChar => {
                self.pending_count.reset();
                self.active_editor_mut().enter_visual_char();
            }
            AppAction::EnterVisualLine => {
                self.pending_count.reset();
                self.active_editor_mut().enter_visual_line();
            }
            AppAction::EnterVisualBlock => {
                self.pending_count.reset();
                self.active_editor_mut().enter_visual_block();
            }
            AppAction::ReenterLastVisual => {
                self.pending_count.reset();
                self.active_editor_mut().reenter_last_visual();
                self.sync_viewport_from_editor();
            }
            AppAction::VisualToggleAnchor => {
                self.pending_count.reset();
                self.active_editor_mut().visual_o_toggle();
                self.sync_viewport_from_editor();
            }

            // Any non-visual-mode action routed here is a logic error — ignore silently.
            _ => {}
        }
    }
}
