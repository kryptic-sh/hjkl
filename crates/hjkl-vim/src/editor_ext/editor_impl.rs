//! [`VimEditorExt`] implementation for [`Editor`].

use super::{
    VimEditorExt,
    after_insert_motion,
    after_insert_mutation,
    dec_pos_one_char,
};
use crate::vim::{
    AbbrevTrigger,
    InsertDir,
    InsertReason,
    LastVisual,
    Motion,
    Operator,
    RangeKind,
    TextObject,
};
use hjkl_engine::input::Input;
use hjkl_engine::types::{
    Highlight,
    HighlightKind,
    Host,
    Pos,
};
use hjkl_engine::{
    Editor,
    FsmMode,
    MarkJump,
    MotionKind,
    VimMode,
};

impl<H: Host> VimEditorExt for Editor<hjkl_buffer::View, H> {
    fn visual_block_bounds(&self) -> (usize, usize, usize, usize) {
        let (ar, ac) = crate::vim_state::vim(self).block_anchor;
        let (cr, _) = self.cursor();
        let cc = crate::vim_state::vim(self).block_vcol;
        (ar.min(cr), ar.max(cr), ac.min(cc), ac.max(cc))
    }

    fn block_highlight(&self) -> Option<(usize, usize, usize, usize)> {
        if self.vim_mode() != VimMode::VisualBlock {
            return None;
        }
        let (ar, ac) = crate::vim_state::vim(self).block_anchor;
        let cr = self.cursor().0;
        let cc = crate::vim_state::vim(self).block_vcol;
        Some((ar.min(cr), ar.max(cr), ac.min(cc), ac.max(cc)))
    }

    fn char_highlight(&self) -> Option<((usize, usize), (usize, usize))> {
        if self.vim_mode() != VimMode::Visual {
            return None;
        }
        let anchor = crate::vim_state::vim(self).visual_anchor;
        let cursor = self.cursor();
        let (start, end) = if anchor <= cursor {
            (anchor, cursor)
        } else {
            (cursor, anchor)
        };
        if self.settings().selection_exclusive {
            // Half-open: start..end (end excluded). Empty when start == end.
            if start == end {
                return None;
            }
            Some((start, end))
        } else {
            // Inclusive (vim default): both endpoints are selected.
            Some((start, end))
        }
    }

    fn visual_char_range_exclusive(&self) -> Option<((usize, usize), (usize, usize))> {
        if self.vim_mode() != VimMode::Visual {
            return None;
        }
        let anchor = crate::vim_state::vim(self).visual_anchor;
        let cursor = self.cursor();
        if anchor == cursor {
            return None;
        }
        let (start, end) = if anchor <= cursor {
            (anchor, cursor)
        } else {
            (cursor, anchor)
        };
        Some((start, end))
    }

    fn line_highlight(&self) -> Option<(usize, usize)> {
        if self.vim_mode() != VimMode::VisualLine {
            return None;
        }
        let anchor = crate::vim_state::vim(self).visual_line_anchor;
        let cursor = self.cursor().0;
        Some((anchor.min(cursor), anchor.max(cursor)))
    }

    fn buffer_selection(&self) -> Option<hjkl_buffer::Selection> {
        use hjkl_buffer::{
            Position,
            Selection,
        };
        let (cr, cc) = self.cursor();
        match self.vim_mode() {
            VimMode::Visual => {
                let (ar, ac) = crate::vim_state::vim(self).visual_anchor;
                let head = Position::new(cr, cc);
                if self.settings().selection_exclusive {
                    // Exclusive (VSCode bar-caret): render the half-open char set
                    // [start, end) so the cell under the caret is NOT highlighted.
                    // The buffer-tui renderer paints `row_span` inclusively, so
                    // drop one char off the max end. Empty selection → no
                    // highlight (caller is effectively in Insert).
                    let anchor_pos = Position::new(ar, ac);
                    if anchor_pos == head {
                        return None;
                    }
                    let (start, end) = if (ar, ac) <= (head.row, head.col) {
                        (anchor_pos, head)
                    } else {
                        (head, anchor_pos)
                    };
                    return Some(Selection::Char {
                        anchor: start,
                        head: dec_pos_one_char(self, end),
                    });
                }
                Some(Selection::Char {
                    anchor: Position::new(ar, ac),
                    head,
                })
            }
            VimMode::VisualLine => Some(Selection::Line {
                anchor_row: crate::vim_state::vim(self).visual_line_anchor,
                head_row: cr,
            }),
            VimMode::VisualBlock => {
                // The corners are display columns, which the renderer turns
                // into each row's characters (`Selection::row_span_on`). Ragged
                // (`$` — `:h v_b_$`) puts `usize::MAX` on the right corner, the
                // same "cap at the row's actual length" convention
                // `Selection::Line` uses (see `hjkl_buffer::selection::RowSpan`),
                // so every row extends to its own EOL.
                let ((ar, ac), (cr, cc)) = crate::vim::block_corners(self);
                Some(Selection::Block {
                    anchor: Position::new(ar, ac),
                    head: Position::new(cr, cc),
                })
            }
            _ => None,
        }
    }

    fn selection_highlight(&self) -> Option<Highlight> {
        let sel = self.buffer_selection()?;
        let (start, end) = match sel {
            hjkl_buffer::Selection::Char { anchor, head } => {
                let a = (anchor.row, anchor.col);
                let h = (head.row, head.col);
                if a <= h { (a, h) } else { (h, a) }
            }
            hjkl_buffer::Selection::Line {
                anchor_row,
                head_row,
            } => {
                let (top, bot) = if anchor_row <= head_row {
                    (anchor_row, head_row)
                } else {
                    (head_row, anchor_row)
                };
                let last_col = self.line(bot).map_or(0, |l| l.len());
                ((top, 0), (bot, last_col))
            }
            hjkl_buffer::Selection::Block { anchor, head } => {
                let (top, bot) = if anchor.row <= head.row {
                    (anchor.row, head.row)
                } else {
                    (head.row, anchor.row)
                };
                // The corners are display columns: the range runs from the
                // block's first character on the top row to its last on the
                // bottom row.
                let tab_width = self.settings().tabstop;
                let span = |row: usize| {
                    let line = self.line(row).unwrap_or_default();
                    sel.row_span_on(row, &line, tab_width).unwrap_or((0, 0))
                };
                ((top, span(top).0), (bot, span(bot).1))
            }
        };
        Some(Highlight {
            range: Pos {
                line: start.0 as u32,
                col: start.1 as u32,
            }..Pos {
                line: end.0 as u32,
                col: end.1 as u32,
            },
            kind: HighlightKind::Selection,
        })
    }

    // ─── Text-object resolution ────────────────────────────────────────────

    fn text_object_inner_word(&self) -> Option<((usize, usize), (usize, usize))> {
        crate::vim::text_object_inner_word_bridge(self)
    }

    fn text_object_around_word(&self) -> Option<((usize, usize), (usize, usize))> {
        crate::vim::text_object_around_word_bridge(self)
    }

    fn text_object_inner_big_word(&self) -> Option<((usize, usize), (usize, usize))> {
        crate::vim::text_object_inner_big_word_bridge(self)
    }

    fn text_object_around_big_word(&self) -> Option<((usize, usize), (usize, usize))> {
        crate::vim::text_object_around_big_word_bridge(self)
    }

    fn text_object_inner_quote(&self, quote: char) -> Option<((usize, usize), (usize, usize))> {
        crate::vim::text_object_inner_quote_bridge(self, quote)
    }

    fn text_object_around_quote(&self, quote: char) -> Option<((usize, usize), (usize, usize))> {
        crate::vim::text_object_around_quote_bridge(self, quote)
    }

    fn text_object_inner_bracket(&self, open: char) -> Option<((usize, usize), (usize, usize))> {
        crate::vim::text_object_inner_bracket_bridge(self, open)
    }

    fn text_object_around_bracket(&self, open: char) -> Option<((usize, usize), (usize, usize))> {
        crate::vim::text_object_around_bracket_bridge(self, open)
    }

    fn text_object_inner_sentence(&self) -> Option<((usize, usize), (usize, usize))> {
        crate::vim::text_object_inner_sentence_bridge(self)
    }

    fn text_object_around_sentence(&self) -> Option<((usize, usize), (usize, usize))> {
        crate::vim::text_object_around_sentence_bridge(self)
    }

    fn text_object_inner_paragraph(&self) -> Option<((usize, usize), (usize, usize))> {
        crate::vim::text_object_inner_paragraph_bridge(self)
    }

    fn text_object_around_paragraph(&self) -> Option<((usize, usize), (usize, usize))> {
        crate::vim::text_object_around_paragraph_bridge(self)
    }

    fn text_object_inner_tag(&self) -> Option<((usize, usize), (usize, usize))> {
        crate::vim::text_object_inner_tag_bridge(self)
    }

    fn text_object_around_tag(&self) -> Option<((usize, usize), (usize, usize))> {
        crate::vim::text_object_around_tag_bridge(self)
    }

    // ─── Range-mutation primitives ─────────────────────────────────────────

    fn delete_range(
        &mut self,
        start: (usize, usize),
        end: (usize, usize),
        kind: RangeKind,
        register: char,
    ) {
        crate::vim::delete_range_bridge(self, start, end, kind, register);
    }

    fn yank_range(
        &mut self,
        start: (usize, usize),
        end: (usize, usize),
        kind: RangeKind,
        register: char,
    ) {
        crate::vim::yank_range_bridge(self, start, end, kind, register);
    }

    fn change_range(
        &mut self,
        start: (usize, usize),
        end: (usize, usize),
        kind: RangeKind,
        register: char,
    ) {
        crate::vim::change_range_bridge(self, start, end, kind, register);
    }

    fn indent_range(
        &mut self,
        start: (usize, usize),
        end: (usize, usize),
        count: i32,
        shiftwidth: u32,
    ) {
        crate::vim::indent_range_bridge(self, start, end, count, shiftwidth);
    }

    fn case_range(
        &mut self,
        start: (usize, usize),
        end: (usize, usize),
        kind: RangeKind,
        op: Operator,
    ) {
        crate::vim::case_range_bridge(self, start, end, kind, op);
    }

    // ─── Block-shape range-mutation primitives ─────────────────────────────

    fn delete_block(
        &mut self,
        top_row: usize,
        bot_row: usize,
        left_col: usize,
        right_col: usize,
        register: char,
    ) {
        crate::vim::delete_block_bridge(self, top_row, bot_row, left_col, right_col, register);
    }

    fn yank_block(
        &mut self,
        top_row: usize,
        bot_row: usize,
        left_col: usize,
        right_col: usize,
        register: char,
    ) {
        crate::vim::yank_block_bridge(self, top_row, bot_row, left_col, right_col, register);
    }

    fn change_block(
        &mut self,
        top_row: usize,
        bot_row: usize,
        left_col: usize,
        right_col: usize,
        register: char,
    ) {
        crate::vim::change_block_bridge(self, top_row, bot_row, left_col, right_col, register);
    }

    fn indent_block(
        &mut self,
        top_row: usize,
        bot_row: usize,
        left_col: usize,
        right_col: usize,
        count: i32,
    ) {
        crate::vim::indent_block_bridge(self, top_row, bot_row, left_col, right_col, count);
    }

    fn auto_indent_range(&mut self, start: (usize, usize), end: (usize, usize)) {
        crate::vim::auto_indent_range_bridge(self, start, end);
    }

    // ─── Paste ─────────────────────────────────────────────────────────────

    fn paste_after(&mut self, count: usize) {
        crate::vim::paste_after_bridge(self, count);
    }

    fn paste_before(&mut self, count: usize) {
        crate::vim::paste_before_bridge(self, count);
    }

    fn paste_cursor_after(&mut self, before: bool, count: usize) {
        crate::vim::paste_bridge(self, before, count, true, false);
    }

    fn paste_reindent(&mut self, before: bool, count: usize) {
        crate::vim::paste_bridge(self, before, count, false, true);
    }

    fn visual_paste(&mut self, before: bool) {
        crate::vim::visual_paste(self, before);
    }

    // ─── Visual-mode operators ─────────────────────────────────────────────

    fn adjust_number_visual(&mut self, delta: i64, sequential: bool) {
        crate::vim::adjust_number_visual(self, delta, sequential);
    }

    fn ampersand_repeat(&mut self) {
        crate::vim::ampersand_repeat(self);
    }

    fn visual_join(&mut self, with_space: bool) {
        crate::vim::visual_join(self, with_space);
    }

    fn goto_percent(&mut self, count: usize) {
        crate::vim::goto_percent(self, count);
    }

    // ─── Jumplist motion ───────────────────────────────────────────────────

    fn jump_back(&mut self, count: usize) {
        crate::vim::jump_back_bridge(self, count);
    }

    fn jump_forward(&mut self, count: usize) {
        crate::vim::jump_forward_bridge(self, count);
    }

    // ─── Search ────────────────────────────────────────────────────────────

    fn search_repeat(&mut self, forward: bool, count: usize) {
        crate::vim::search_repeat_bridge(self, forward, count);
    }

    fn word_search(&mut self, forward: bool, whole_word: bool, count: usize) {
        crate::vim::word_search_bridge(self, forward, whole_word, count);
    }

    // ─── Chord appliers ────────────────────────────────────────────────────

    fn replace_char_at(&mut self, ch: char, count: usize) {
        crate::vim::replace_char(self, ch, count);
    }

    fn find_char(&mut self, ch: char, forward: bool, till: bool, count: usize) {
        crate::vim::apply_find_char(self, ch, forward, till, count.max(1));
    }

    fn after_g(&mut self, ch: char, count: usize) {
        crate::vim::apply_after_g(self, ch, count);
    }

    fn after_z(&mut self, ch: char, count: usize) {
        crate::vim::apply_after_z(self, ch, count);
    }

    // ─── Operator dispatch ─────────────────────────────────────────────────

    fn apply_op_motion(&mut self, op: Operator, motion_key: char, total_count: usize) {
        crate::vim::apply_op_motion_key(self, op, motion_key, total_count);
    }

    fn apply_op_double(&mut self, op: Operator, total_count: usize) {
        crate::vim::apply_op_double(self, op, total_count);
    }

    fn apply_op_find(&mut self, op: Operator, ch: char, forward: bool, till: bool, count: usize) {
        crate::vim::apply_op_find_motion(self, op, ch, forward, till, count);
    }

    fn apply_op_mark(&mut self, op: Operator, ch: char, linewise: bool) {
        crate::vim::apply_op_mark(self, op, ch, linewise);
    }

    fn apply_op_text_obj(&mut self, op: Operator, ch: char, inner: bool, total_count: usize) {
        crate::vim::apply_op_text_obj_inner(self, op, ch, inner, total_count);
    }

    fn apply_op_g(&mut self, op: Operator, ch: char, total_count: usize) {
        crate::vim::apply_op_g_inner(self, op, ch, total_count);
    }

    // ─── Mode transitions ──────────────────────────────────────────────────

    fn vim_mode(&self) -> VimMode {
        crate::vim_state::vim(self).current_mode
    }

    fn enter_visual_char(&mut self) {
        crate::vim::enter_visual_char_bridge(self);
    }

    fn enter_visual_line(&mut self) {
        crate::vim::enter_visual_line_bridge(self);
    }

    fn enter_visual_block(&mut self) {
        crate::vim::enter_visual_block_bridge(self);
    }

    fn exit_visual_to_normal(&mut self) {
        crate::vim::exit_visual_to_normal_bridge(self);
    }

    fn visual_o_toggle(&mut self) {
        crate::vim::visual_o_toggle_bridge(self);
    }

    fn reenter_last_visual(&mut self) {
        crate::vim::reenter_last_visual_bridge(self);
    }

    fn set_mode(&mut self, mode: VimMode) {
        crate::vim::set_mode_bridge(self, mode);
    }

    // ─── Visual anchors ────────────────────────────────────────────────────

    fn visual_anchor(&self) -> (usize, usize) {
        crate::vim_state::vim(self).visual_anchor
    }
    fn set_visual_anchor(&mut self, anchor: (usize, usize)) {
        crate::vim_state::vim_mut(self).visual_anchor = anchor;
    }
    fn visual_line_anchor(&self) -> usize {
        crate::vim_state::vim(self).visual_line_anchor
    }
    fn set_visual_line_anchor(&mut self, row: usize) {
        let state = crate::vim_state::vim_mut(self);
        state.visual_line_anchor = row;
        // `visual_anchor` holds the full position in every Visual mode; a
        // row it is not on starts at that row's first column.
        if state.visual_anchor.0 != row {
            state.visual_anchor = (row, 0);
        }
    }
    fn block_anchor(&self) -> (usize, usize) {
        crate::vim_state::vim(self).block_anchor
    }
    fn set_block_anchor(&mut self, anchor: (usize, usize)) {
        crate::vim_state::vim_mut(self).block_anchor = anchor;
    }
    fn block_vcol(&self) -> usize {
        crate::vim_state::vim(self).block_vcol
    }
    fn set_block_vcol(&mut self, vcol: usize) {
        crate::vim_state::vim_mut(self).block_vcol = vcol;
    }
    fn block_to_eol(&self) -> bool {
        crate::vim_state::vim(self).block_to_eol
    }
    fn set_block_to_eol(&mut self, to_eol: bool) {
        crate::vim_state::vim_mut(self).block_to_eol = to_eol;
    }

    // ─── Yank / register staging ───────────────────────────────────────────

    fn set_pending_register_raw(&mut self, reg: Option<char>) {
        crate::vim_state::vim_mut(self).pending_register = reg;
    }
    fn take_pending_register_raw(&mut self) -> Option<char> {
        crate::vim_state::vim_mut(self).pending_register.take()
    }

    // ─── Macro recording / replay ──────────────────────────────────────────

    fn recording_macro(&self) -> Option<char> {
        crate::vim_state::vim(self).recording_macro
    }
    fn set_recording_macro(&mut self, reg: Option<char>) {
        crate::vim_state::vim_mut(self).recording_macro = reg;
    }
    fn push_recording_key(&mut self, input: Input) {
        crate::vim_state::vim_mut(self).recording_keys.push(input);
    }
    fn take_recording_keys(&mut self) -> Vec<Input> {
        std::mem::take(&mut crate::vim_state::vim_mut(self).recording_keys)
    }
    fn set_recording_keys(&mut self, keys: Vec<Input>) {
        crate::vim_state::vim_mut(self).recording_keys = keys;
    }
    fn recording_keys_len(&self) -> usize {
        crate::vim_state::vim(self).recording_keys.len()
    }
    fn is_replaying_macro_raw(&self) -> bool {
        crate::vim_state::vim(self).replaying_macro
    }
    fn set_replaying_macro_raw(&mut self, v: bool) {
        crate::vim_state::vim_mut(self).replaying_macro = v;
    }
    fn last_macro(&self) -> Option<char> {
        crate::vim_state::vim(self).last_macro
    }
    fn set_last_macro(&mut self, reg: Option<char>) {
        crate::vim_state::vim_mut(self).last_macro = reg;
    }

    // ─── Last insert / visual / viewport ───────────────────────────────────

    fn last_insert_pos(&self) -> Option<(usize, usize)> {
        crate::vim_state::vim(self).last_insert_pos
    }
    fn set_last_insert_pos(&mut self, pos: Option<(usize, usize)>) {
        crate::vim_state::vim_mut(self).last_insert_pos = pos;
    }
    fn last_visual(&self) -> Option<LastVisual> {
        crate::vim_state::vim(self).last_visual
    }
    fn set_last_visual(&mut self, snap: Option<LastVisual>) {
        crate::vim_state::vim_mut(self).last_visual = snap;
    }
    fn insert_pending_register(&self) -> bool {
        crate::vim_state::vim(self).insert_pending_register
    }
    fn set_insert_pending_register(&mut self, v: bool) {
        crate::vim_state::vim_mut(self).insert_pending_register = v;
    }

    // ─── Change-mark start ─────────────────────────────────────────────────

    fn change_mark_start(&self) -> Option<(usize, usize)> {
        crate::vim_state::vim(self).change_mark_start
    }
    fn take_change_mark_start(&mut self) -> Option<(usize, usize)> {
        crate::vim_state::vim_mut(self).change_mark_start.take()
    }
    fn set_change_mark_start(&mut self, pos: Option<(usize, usize)>) {
        crate::vim_state::vim_mut(self).change_mark_start = pos;
    }

    // ─── Visual / motion / search primitives ───────────────────────────────

    fn is_visual(&self) -> bool {
        matches!(
            crate::vim_state::vim(self).mode,
            FsmMode::Visual | FsmMode::VisualLine | FsmMode::VisualBlock
        )
    }

    fn apply_op_with_motion_direct(&mut self, op: Operator, motion: &Motion, count: usize) {
        crate::vim::apply_op_with_motion(self, op, motion, count);
    }

    fn adjust_number(&mut self, delta: i64) {
        crate::vim::adjust_number(self, delta);
    }

    fn enter_search(&mut self, forward: bool) {
        crate::vim::enter_search(self, forward);
    }

    fn enter_search_op(&mut self, forward: bool, op: Operator, count: usize) {
        crate::vim::enter_search_op(self, forward, op, count);
    }

    fn apply_op_search_range(&mut self, op: Operator, origin: (usize, usize)) {
        crate::vim::apply_op_search_range(self, op, origin);
    }

    fn visual_block_insert_at_left(&mut self, top: usize, bot: usize, col: usize, count: usize) {
        self.jump_cursor(top, col);
        crate::vim_state::vim_mut(self).mode = FsmMode::Normal;
        let undo_depth_before = self.undo_stack_len();
        crate::vim::begin_insert(
            self,
            count,
            InsertReason::BlockEdge {
                top,
                bot,
                col,
                pad: false,
                // `I`'s insertion point already IS the block's left edge —
                // but `leave_insert_to_normal_bridge` unconditionally steps
                // the cursor back one column after Esc (vim's generic
                // leave-insert adjustment), so store one PAST the target
                // and let that step-back land exactly on `col`. Verified
                // against real nvim at a non-zero left edge (the only
                // existing case started at col 0, where the step-back's
                // `col > 0` guard happened to no-op and masked this).
                cursor_col: col + 1,
                // `I` never pads (`pad: false`), so both fields are dead
                // here; record the honest values anyway.
                pre_pad_len: hjkl_engine::buf_helpers::buf_line_chars(self.buffer(), top),
                undo_depth_before,
            },
        );
    }

    fn visual_block_append_at_right(
        &mut self,
        top: usize,
        bot: usize,
        col: usize,
        left: usize,
        count: usize,
    ) {
        // vim `v_b_A`: pad the top row to `col` with spaces before the
        // cursor lands there, same as `replicate_block_text` does for
        // every other row on Esc. Without this, `jump_cursor` clamps
        // `col` down to the row's current length and the typed text
        // lands inside the block instead of past its right edge.
        //
        // The pad must land in the SAME undo group as the insert session
        // (vim's block `A` is one `u` step — pad, typed text, and the
        // replicated rows all revert together). So push the undo
        // checkpoint ourselves before padding, then use
        // `begin_insert_noundo` — mirrors the `Operator::Change` block
        // path (push_undo, mutate, begin_insert_noundo) in `visual_ops`.
        // Record the undo depth just before the push: an EMPTY block-`A`
        // leaves that checkpoint as a no-op boundary, and
        // `finish_insert_session` consumes it on Esc (when it is still the
        // most recent one) so a no-op command leaves the undo tree
        // untouched.
        let undo_depth_before = self.undo_stack_len();
        self.push_undo();
        let line_len = hjkl_engine::buf_helpers::buf_line_chars(self.buffer(), top);
        if col > line_len {
            let pad: String = std::iter::repeat_n(' ', col - line_len).collect();
            self.mutate_edit(hjkl_buffer::Edit::InsertStr {
                at: hjkl_buffer::Position::new(top, line_len),
                text: pad,
            });
        }
        self.jump_cursor(top, col);
        crate::vim_state::vim_mut(self).mode = FsmMode::Normal;
        crate::vim::begin_insert_noundo(
            self,
            count,
            InsertReason::BlockEdge {
                top,
                bot,
                col,
                pad: true,
                // Same "one past the target, let the generic Esc step-back
                // land exactly there" convention as `visual_block_insert_
                // at_left` — see its comment.
                cursor_col: left + 1,
                // The top row's length before padding — the pad occupies
                // `pre_pad_len..col` of the row, which is exactly the range
                // to remove on an empty Esc.
                pre_pad_len: line_len,
                undo_depth_before,
            },
        );
    }

    fn execute_motion(&mut self, motion: Motion, count: usize) {
        crate::vim::execute_motion(self, motion, count);
    }

    fn update_block_vcol(&mut self, motion: &Motion) {
        crate::vim::update_block_vcol(self, motion);
    }

    fn apply_visual_operator(&mut self, op: Operator, count: usize) {
        crate::vim::apply_visual_operator(self, op, count);
    }

    fn replace_block_char(&mut self, ch: char) {
        crate::vim::block_replace(self, ch);
    }

    fn visual_replace_char(&mut self, ch: char) {
        crate::vim::visual_replace_char(self, ch);
    }

    fn visual_text_obj_extend(&mut self, ch: char, inner: bool) {
        self.visual_text_obj_extend_counted(ch, inner, 1);
    }

    fn visual_text_obj_extend_counted(&mut self, ch: char, inner: bool, count: usize) {
        let count = count.max(1);
        let Some(obj) = crate::vim::text_object_from_char(ch) else {
            return;
        };
        // Bracket objects on a charwise or block selection bigger than one
        // cell follow vim's `current_block` with Visual active: select the
        // block charwise, or do nothing when none encloses the selection.
        let bracket_anchor = match crate::vim_state::vim(self).mode {
            FsmMode::Visual => Some(crate::vim_state::vim(self).visual_anchor),
            FsmMode::VisualBlock => Some(crate::vim_state::vim(self).block_anchor),
            _ => None,
        };
        if let TextObject::Bracket(open) = obj
            && let Some(anchor) = bracket_anchor
            && anchor != self.cursor()
        {
            if let Some((start, (row, col))) =
                crate::vim::bracket_visual(self, anchor, open, inner, count)
            {
                crate::vim_state::vim_mut(self).mode = FsmMode::Visual;
                crate::vim_state::vim_mut(self).current_mode = VimMode::Visual;
                crate::vim_state::vim_mut(self).visual_anchor = start;
                self.jump_cursor(row, col);
            }
            return;
        }
        // A one-cell `it` whose inner text is that very cell selects the
        // whole pair instead, charwise: vim's `current_tagblock` retries with
        // `do_include` when the inner range equals the selection.
        let one_cell = match crate::vim_state::vim(self).mode {
            FsmMode::Visual | FsmMode::VisualLine => {
                crate::vim_state::vim(self).visual_anchor == self.cursor()
            }
            FsmMode::VisualBlock => crate::vim_state::vim(self).block_anchor == self.cursor(),
            _ => false,
        };
        if obj == TextObject::XmlTag && inner && count == 1 && one_cell {
            let (row, col) = self.cursor();
            // With no text between the tags vim takes the one cell where it
            // would start, the close tag's `<`.
            let inner_range = crate::vim::tag_text_object(self, true).map(|(start, end)| {
                if start == end {
                    (start, (start.0, start.1 + 1))
                } else {
                    (start, end)
                }
            });
            if let Some((start, end)) = inner_range
                && end == (start.0, start.1 + 1)
                && start != (row, col)
            {
                crate::vim_state::vim_mut(self).mode = FsmMode::Visual;
                crate::vim_state::vim_mut(self).current_mode = VimMode::Visual;
                crate::vim_state::vim_mut(self).visual_anchor = start;
                self.jump_cursor(start.0, start.1);
                return;
            }
            if inner_range == Some(((row, col), (row, col + 1)))
                && let Some((start, end)) = crate::vim::tag_text_object(self, false)
            {
                crate::vim_state::vim_mut(self).mode = FsmMode::Visual;
                crate::vim_state::vim_mut(self).current_mode = VimMode::Visual;
                crate::vim_state::vim_mut(self).visual_anchor = start;
                let (er, ec) = crate::vim::retreat_one(self, end);
                self.jump_cursor(er, ec);
                return;
            }
        }
        // Tag objects likewise follow vim's `current_tagblock`: the pair
        // around the selection, charwise, or nothing when none fits. A
        // one-cell selection takes this path only with a count; without one
        // it is `it` / `at` on the tag under the cursor.
        if obj == TextObject::XmlTag
            && let Some(anchor) = bracket_anchor
            && (anchor != self.cursor() || count > 1)
        {
            if let Some((start, (row, col))) = crate::vim::tag_visual(self, anchor, inner, count) {
                crate::vim_state::vim_mut(self).mode = FsmMode::Visual;
                crate::vim_state::vim_mut(self).current_mode = VimMode::Visual;
                crate::vim_state::vim_mut(self).visual_anchor = start;
                self.jump_cursor(row, col);
            }
            return;
        }
        // Sentences and words follow vim's `current_sent` / `current_word`
        // with Visual active: select the object charwise, or extend the
        // selection keeping anchor and mode (a word object makes a
        // Visual-line selection charwise, as vim's `current_word` does).
        let ported_anchor = match crate::vim_state::vim(self).mode {
            FsmMode::Visual | FsmMode::VisualLine => {
                Some(crate::vim_state::vim(self).visual_anchor)
            }
            _ => None,
        };
        // A one-row Visual block takes `current_sent`'s Visual path too: it
        // extends the block, or selects the sentence afresh as a charwise
        // selection, as vim's `current_sent` sets `VIsual_mode = 'v'`.
        let block_row_anchor = (crate::vim_state::vim(self).mode == FsmMode::VisualBlock
            && crate::vim_state::vim(self).block_anchor.0 == self.cursor().0)
            .then(|| crate::vim_state::vim(self).block_anchor);
        let ported = match obj {
            TextObject::Sentence => ported_anchor
                .or(block_row_anchor)
                .map(|anchor| crate::vim::sentence_visual(self, anchor, inner, count)),
            TextObject::Word { big } => {
                ported_anchor.map(|anchor| crate::vim::word_visual(self, anchor, inner, big, count))
            }
            _ => None,
        };
        if let Some(picked) = ported {
            match picked {
                Some(crate::vim::VisualTextObject::Extend((row, col))) => {
                    if matches!(obj, TextObject::Word { .. })
                        && crate::vim_state::vim(self).mode == FsmMode::VisualLine
                    {
                        crate::vim_state::vim_mut(self).mode = FsmMode::Visual;
                        crate::vim_state::vim_mut(self).current_mode = VimMode::Visual;
                    }
                    self.jump_cursor(row, col);
                    if crate::vim_state::vim(self).mode == FsmMode::VisualBlock {
                        crate::vim_state::vim_mut(self).block_vcol = col;
                        crate::vim_state::vim_mut(self).block_to_eol = false;
                    }
                }
                Some(crate::vim::VisualTextObject::Select(start, (row, col))) => {
                    crate::vim_state::vim_mut(self).mode = FsmMode::Visual;
                    crate::vim_state::vim_mut(self).current_mode = VimMode::Visual;
                    crate::vim_state::vim_mut(self).visual_anchor = start;
                    self.jump_cursor(row, col);
                }
                None => {}
            }
            return;
        }
        // vim's `current_par` in Visual-line mode extends the selection
        // instead of selecting afresh when it is taller than one line, or
        // when the fresh object starts on the cursor's own line ("when doing
        // `Vipipip` nothing happens in a single white line, we get the same
        // area. So extend it instead."). A Visual block taller than one row
        // extends the same way, keeping its mode and anchor, with
        // `block_vcol` moved to the landing column so `block_bounds` sees the
        // new geometry.
        let paragraph_anchor = match crate::vim_state::vim(self).mode {
            FsmMode::VisualLine => Some(crate::vim_state::vim(self).visual_line_anchor),
            FsmMode::VisualBlock => Some(crate::vim_state::vim(self).block_anchor.0),
            _ => None,
        };
        if obj == TextObject::Paragraph
            && let Some(anchor_row) = paragraph_anchor
        {
            let cur_row = self.cursor().0;
            let block = crate::vim_state::vim(self).mode == FsmMode::VisualBlock;
            let extend = cur_row != anchor_row
                || (!block
                    && crate::vim::text_object_range(self, obj, inner, count)
                        .is_some_and(|(start, _, _)| start.0 == cur_row));
            if extend {
                if let Some(row) =
                    crate::vim::paragraph_extend_landing(self, cur_row, anchor_row, inner, count)
                {
                    self.jump_cursor(row, 0);
                    if block {
                        crate::vim_state::vim_mut(self).block_vcol = 0;
                        crate::vim_state::vim_mut(self).block_to_eol = false;
                    }
                }
                return;
            }
        }
        // vim's `current_sent` extends a block taller than one row by the
        // same Visual walk as a charwise selection: mode and anchor stay, and
        // the cursor lands where the walk from the cursor ends, in either
        // direction. The block's logical column can sit right of the cursor
        // (a `j` / `k` onto a shorter row clamps only the cursor), so the
        // walk starts from that column.
        if obj == TextObject::Sentence
            && crate::vim_state::vim(self).mode == FsmMode::VisualBlock
            && self.cursor().0 != crate::vim_state::vim(self).block_anchor.0
        {
            let (cur_row, cur_col) = self.cursor();
            let block_vcol = crate::vim_state::vim(self).block_vcol;
            let probe_col = self.line(cur_row).map_or(0, |line| {
                block_vcol.min(line.chars().count().saturating_sub(1))
            });
            self.jump_cursor(cur_row, probe_col);
            let anchor = crate::vim_state::vim(self).block_anchor;
            match crate::vim::sentence_visual(self, anchor, inner, count) {
                Some(crate::vim::VisualTextObject::Extend((row, col))) => {
                    self.jump_cursor(row, col);
                    crate::vim_state::vim_mut(self).block_vcol = col;
                    crate::vim_state::vim_mut(self).block_to_eol = false;
                }
                _ => self.jump_cursor(cur_row, cur_col),
            }
            return;
        }
        let range = crate::vim::text_object_range(self, obj, inner, count);
        let Some((start, end, kind)) = range else {
            return;
        };
        // B6: `:h v_ip` — when the selection ALREADY exactly equals this
        // text object's natural bounds (the user is re-applying `iw` / `i(`
        // etc. to a selection it already produced, e.g. `viwiw`), the
        // object GROWS instead of re-selecting the identical (so
        // no-op-looking) range. Growth is implemented generically here by
        // probing the SAME text object past the current end and unioning
        // the two ranges. The paragraph objects, the linewise ones, extend
        // through vim's own walk before the fresh range above.
        // Compare the SELECTION'S END (which the cursor always tracks, by
        // this function's own construction below) against the freshly
        // computed object's end — NOT the anchor. After a grow, the anchor
        // stays pinned at the FIRST application's start while the end keeps
        // moving, so an anchor-based check would only ever match once
        // (verified against real nvim: `vipipipd`, three applications,
        // grows a second time too — the anchor-based check breaks that).
        //
        // vim extends a charwise selection only once it is bigger than one
        // character: a one-character object on a fresh `v` (`viw` on a
        // one-letter word, `vis` on an empty line) is selected again, not
        // grown.
        let already_matches = kind != RangeKind::Linewise
            && crate::vim_state::vim(self).mode == FsmMode::Visual
            && crate::vim_state::vim(self).visual_anchor != self.cursor()
            && self.cursor() == crate::vim::retreat_one(self, end);
        // When growing, keep the EXISTING anchor (the first application's
        // start) — `start` above is the freshly computed single-object's
        // start, which is NOT where the accumulated selection began.
        //
        // The probe is `end` itself: `end` for an Exclusive object already
        // points ONE PAST the last selected char, i.e. exactly where the
        // next same-line unit begins (verified against real nvim: `viwiw`
        // on "foo bar baz" grows "foo" to "foo " — the following WHITESPACE
        // run on the SAME row, not a jump to the next line).
        let (start, end) = if already_matches {
            let existing_start = crate::vim_state::vim(self).visual_anchor;
            let probe = end;
            let saved_cursor = self.cursor();
            self.jump_cursor(probe.0, probe.1);
            let grown = crate::vim::text_object_range(self, obj, inner, 1)
                .filter(|&(_, _, grown_kind)| grown_kind == kind)
                .map(|(_, grown_end, _)| grown_end);
            self.jump_cursor(saved_cursor.0, saved_cursor.1);
            match grown {
                Some(grown_end) if grown_end > end => (existing_start, grown_end),
                _ => (existing_start, end),
            }
        } else {
            (start, end)
        };
        // NOTE: only the WORD objects stay blockwise and EXTEND the block
        // (handled above — the block keeps its rows and the cursor extends
        // its columns to the object end); TAG objects are selection no-ops,
        // and paragraph / sentence also stay blockwise, landing the cursor at
        // the object-extend position. Measured on neovim 0.12.4 from a
        // `<C-v>j` block:
        //
        //   - `iw` / `aw` / `iW` / `aW` / `ip` / `is` stay BLOCKWISE and just
        //     extend the cursor (so the block keeps its rows and takes the
        //     object's columns);
        //   - `it` leaves the block exactly as the block motion made it;
        //   - `i"` does nothing at all (the object is not found from a block
        //     at the measured position).
        //
        // Bracket objects on a block bigger than one cell take
        // `bracket_visual` before this; from a one-cell block they select
        // the object charwise like `v` does.
        //
        // Sentence objects on a block taller than one row extend it through
        // vim's own walk, before the fresh range above. Quotes already no-op in hjkl too. The word objects additionally
        // write `block_vcol` so `block_bounds` sees the new column.
        if crate::vim_state::vim(self).mode == FsmMode::VisualBlock {
            // Word objects keep the selection blockwise: the block spans
            // anchor-column..object-end-column, matching nvim.
            if let TextObject::Word { .. } = obj {
                // From a one-cell block vim selects the object afresh, so
                // the anchor moves to its start too.
                if crate::vim_state::vim(self).block_anchor == self.cursor() {
                    crate::vim_state::vim_mut(self).block_anchor = start;
                }
                let (er, ec) = crate::vim::retreat_one(self, end);
                self.jump_cursor(er, ec);
                crate::vim_state::vim_mut(self).block_vcol = ec;
                crate::vim_state::vim_mut(self).block_to_eol = false;
                return;
            }
            // Tag objects are selection no-ops in blockwise visual
            // (nvim-measured): return without touching mode or cursor. `end`
            // was computed above but is deliberately unused — the block
            // keeps the post-motion geometry.
            if obj == TextObject::XmlTag {
                return;
            }
            match kind {
                RangeKind::Linewise => {
                    crate::vim_state::vim_mut(self).visual_anchor = start;
                    crate::vim_state::vim_mut(self).visual_line_anchor = start.0;
                    crate::vim_state::vim_mut(self).mode = FsmMode::VisualLine;
                    crate::vim_state::vim_mut(self).current_mode = VimMode::VisualLine;
                    self.jump_cursor(end.0, 0);
                }
                _ => {
                    crate::vim_state::vim_mut(self).mode = FsmMode::Visual;
                    crate::vim_state::vim_mut(self).current_mode = VimMode::Visual;
                    crate::vim_state::vim_mut(self).visual_anchor = (start.0, start.1);
                    let (er, ec) = crate::vim::retreat_one(self, end);
                    self.jump_cursor(er, ec);
                }
            }
            return;
        }
        match kind {
            RangeKind::Linewise => {
                crate::vim_state::vim_mut(self).visual_anchor = start;
                crate::vim_state::vim_mut(self).visual_line_anchor = start.0;
                crate::vim_state::vim_mut(self).mode = FsmMode::VisualLine;
                crate::vim_state::vim_mut(self).current_mode = VimMode::VisualLine;
                self.jump_cursor(end.0, 0);
            }
            _ => {
                crate::vim_state::vim_mut(self).mode = FsmMode::Visual;
                crate::vim_state::vim_mut(self).current_mode = VimMode::Visual;
                crate::vim_state::vim_mut(self).visual_anchor = (start.0, start.1);
                let (er, ec) = crate::vim::retreat_one(self, end);
                self.jump_cursor(er, ec);
            }
        }
    }

    // ─── Insert-mode primitives ────────────────────────────────────────────

    fn insert_char(&mut self, ch: char) {
        crate::vim::record_insert_key(self, Some(hjkl_vim_types::InsertKey::Char(ch)));
        if crate::vim::insert_char_bridge(self, ch) {
            after_insert_mutation(self);
        }
    }

    fn insert_newline(&mut self) {
        crate::vim::record_insert_key(self, Some(hjkl_vim_types::InsertKey::Newline));
        if crate::vim::insert_newline_bridge(self) {
            after_insert_mutation(self);
        }
    }

    fn insert_tab(&mut self) {
        crate::vim::record_insert_key(self, Some(hjkl_vim_types::InsertKey::Tab));
        if crate::vim::insert_tab_bridge(self) {
            after_insert_mutation(self);
        }
    }

    fn insert_backspace(&mut self) {
        crate::vim::record_insert_key(self, Some(hjkl_vim_types::InsertKey::Backspace));
        if crate::vim::insert_backspace_bridge(self) {
            after_insert_mutation(self);
        }
    }

    fn insert_delete(&mut self) {
        crate::vim::record_insert_key(self, Some(hjkl_vim_types::InsertKey::Delete));
        if crate::vim::insert_delete_bridge(self) {
            after_insert_mutation(self);
        }
    }

    fn insert_arrow(&mut self, dir: InsertDir) {
        let before = self.cursor();
        crate::vim::insert_arrow_bridge(self, dir);
        // An arrow that cannot move only beeps in vim: no `start_arrow`.
        if self.cursor() != before {
            after_insert_motion(self);
        }
    }

    fn insert_home(&mut self) {
        crate::vim::insert_home_bridge(self);
        after_insert_motion(self);
    }

    fn insert_end(&mut self) {
        crate::vim::insert_end_bridge(self);
        after_insert_motion(self);
    }

    fn insert_pageup(&mut self, viewport_h: u16) {
        crate::vim::insert_pageup_bridge(self, viewport_h);
        after_insert_motion(self);
    }

    fn insert_pagedown(&mut self, viewport_h: u16) {
        crate::vim::insert_pagedown_bridge(self, viewport_h);
        after_insert_motion(self);
    }

    fn insert_ctrl_w(&mut self) {
        crate::vim::record_insert_key(self, Some(hjkl_vim_types::InsertKey::CtrlW));
        if crate::vim::insert_ctrl_w_bridge(self) {
            after_insert_mutation(self);
        }
    }

    fn insert_ctrl_u(&mut self) {
        crate::vim::record_insert_key(self, Some(hjkl_vim_types::InsertKey::CtrlU));
        if crate::vim::insert_ctrl_u_bridge(self) {
            after_insert_mutation(self);
        }
    }

    fn insert_ctrl_h(&mut self) {
        crate::vim::record_insert_key(self, Some(hjkl_vim_types::InsertKey::Backspace));
        if crate::vim::insert_ctrl_h_bridge(self) {
            after_insert_mutation(self);
        }
    }

    fn insert_ctrl_o_arm(&mut self) {
        crate::vim::drop_unused_auto_indent(self);
        crate::vim::record_insert_key(self, None);
        crate::vim::insert_ctrl_o_bridge(self);
    }

    fn insert_ctrl_r_arm(&mut self) {
        crate::vim::record_insert_key(self, None);
        crate::vim::insert_ctrl_r_bridge(self);
    }

    fn insert_ctrl_t(&mut self) {
        crate::vim::record_insert_key(self, None);
        // Indent-only: no scrolloff re-check (the cursor row does not move).
        let mutated = crate::vim::insert_ctrl_t_bridge(self);
        if mutated {
            self.mark_content_dirty();
            let (row, _) = self.cursor();
            crate::vim_state::vim_mut(self).widen_insert_row(row);
        }
    }

    fn insert_ctrl_d(&mut self) {
        crate::vim::record_insert_key(self, None);
        let mutated = crate::vim::insert_ctrl_d_bridge(self);
        if mutated {
            self.mark_content_dirty();
            let (row, _) = self.cursor();
            crate::vim_state::vim_mut(self).widen_insert_row(row);
        }
    }

    fn insert_ctrl_a(&mut self) {
        crate::vim::record_insert_key(self, None);
        if crate::vim::insert_ctrl_a_bridge(self) {
            after_insert_mutation(self);
        }
    }

    fn insert_ctrl_e(&mut self) {
        crate::vim::record_insert_key(self, None);
        if crate::vim::insert_ctrl_e_bridge(self) {
            after_insert_mutation(self);
        }
    }

    fn insert_ctrl_y(&mut self) {
        crate::vim::record_insert_key(self, None);
        if crate::vim::insert_ctrl_y_bridge(self) {
            after_insert_mutation(self);
        }
    }

    fn insert_paste_register(&mut self, reg: char) {
        crate::vim::record_insert_key(self, None);
        crate::vim::insert_paste_register_bridge(self, reg);
        let (row, _) = self.cursor();
        crate::vim_state::vim_mut(self).widen_insert_row(row);
    }

    fn insert_ctrl_bracket(&mut self) {
        crate::vim::record_insert_key(self, None);
        if crate::vim::check_and_apply_abbrev(self, AbbrevTrigger::CtrlBracket) {
            after_insert_mutation(self);
        }
    }

    fn leave_insert_to_normal(&mut self) {
        crate::vim::leave_insert_to_normal_bridge(self);
    }

    // ─── Insert-mode entry ─────────────────────────────────────────────────

    fn enter_insert_i(&mut self, count: usize) {
        crate::vim::enter_insert_i_bridge(self, count);
    }

    fn enter_insert_shift_i(&mut self, count: usize) {
        crate::vim::enter_insert_shift_i_bridge(self, count);
    }

    fn enter_insert_a(&mut self, count: usize) {
        crate::vim::enter_insert_a_bridge(self, count);
    }

    fn enter_insert_shift_a(&mut self, count: usize) {
        crate::vim::enter_insert_shift_a_bridge(self, count);
    }

    fn open_line_below(&mut self, count: usize) {
        crate::vim::open_line_below_bridge(self, count);
    }

    fn open_line_above(&mut self, count: usize) {
        crate::vim::open_line_above_bridge(self, count);
    }

    fn enter_replace_mode(&mut self, count: usize) {
        crate::vim::enter_replace_mode_bridge(self, count);
    }

    // ─── Normal-mode edit primitives ───────────────────────────────────────

    fn delete_char_forward(&mut self, count: usize) {
        crate::vim::delete_char_forward_bridge(self, count);
    }

    fn delete_char_backward(&mut self, count: usize) {
        crate::vim::delete_char_backward_bridge(self, count);
    }

    fn substitute_char(&mut self, count: usize) {
        crate::vim::substitute_char_bridge(self, count);
    }

    fn substitute_line(&mut self, count: usize) {
        crate::vim::substitute_line_bridge(self, count);
    }

    fn delete_to_eol(&mut self, count: usize) {
        crate::vim::delete_to_eol_bridge(self, count);
    }

    fn change_to_eol(&mut self, count: usize) {
        crate::vim::change_to_eol_bridge(self, count);
    }

    fn yank_to_eol(&mut self, count: usize) {
        crate::vim::yank_to_eol_bridge(self, count);
    }

    fn join_line(&mut self, count: usize) {
        crate::vim::join_line_bridge(self, count);
    }

    fn toggle_case_at_cursor(&mut self, count: usize) {
        crate::vim::toggle_case_at_cursor_bridge(self, count);
    }

    // ─── Vim mark commands ─────────────────────────────────────────────────

    fn replay_last_change(&mut self, count: usize) {
        crate::vim::replay_last_change(self, count);
    }

    fn set_mark_at_cursor(&mut self, ch: char) {
        crate::vim::set_mark_at_cursor(self, ch);
    }

    fn goto_mark_line(&mut self, ch: char) {
        crate::vim::goto_mark(self, ch, true);
    }

    fn goto_mark_char(&mut self, ch: char) {
        crate::vim::goto_mark(self, ch, false);
    }

    fn try_goto_mark_line(&mut self, ch: char) -> MarkJump {
        crate::vim::try_goto_mark(self, ch, true)
    }

    fn try_goto_mark_char(&mut self, ch: char) -> MarkJump {
        crate::vim::try_goto_mark(self, ch, false)
    }

    // ─── Vim FSM state accessors ───────────────────────────────────────────

    fn pending(&self) -> crate::vim::Pending {
        crate::vim_state::vim(self).pending.clone()
    }

    fn set_pending(&mut self, p: crate::vim::Pending) {
        crate::vim_state::vim_mut(self).pending = p;
    }

    fn take_pending(&mut self) -> crate::vim::Pending {
        std::mem::take(&mut crate::vim_state::vim_mut(self).pending)
    }

    fn count(&self) -> usize {
        crate::vim_state::vim(self).count
    }

    fn set_count(&mut self, c: usize) {
        let v = crate::vim_state::vim_mut(self);
        v.reset_count();
        v.count = c.min(crate::vim::MAX_COUNT);
    }

    fn accumulate_count_digit(&mut self, digit: usize) {
        // Saturate the add too: once the multiply has saturated at
        // `usize::MAX`, a plain `+ digit` overflows (panic in debug builds)
        // after ~20 typed digits. Then clamp at vim's documented count
        // ceiling (`:h count`) so no apply loop can iterate more than
        // 999,999,999 times regardless of how many digits were typed.
        let v = crate::vim_state::vim_mut(self);
        let next = |n: usize| {
            n.saturating_mul(10)
                .saturating_add(digit)
                .min(crate::vim::MAX_COUNT)
        };
        if v.register_count > 0 {
            v.count_after_register = next(v.count_after_register);
            v.count = v
                .register_count
                .saturating_mul(v.count_after_register)
                .min(crate::vim::MAX_COUNT);
        } else {
            v.count = next(v.count);
        }
    }

    fn reset_count(&mut self) {
        crate::vim_state::vim_mut(self).reset_count();
    }

    fn take_count(&mut self) -> usize {
        if crate::vim_state::vim(self).count > 0 {
            let n = crate::vim_state::vim(self).count;
            crate::vim_state::vim_mut(self).reset_count();
            n
        } else {
            1
        }
    }

    fn fsm_mode(&self) -> crate::vim::Mode {
        crate::vim_state::vim(self).mode
    }

    fn set_fsm_mode(&mut self, m: crate::vim::Mode) {
        crate::vim_state::vim_mut(self).mode = m;
        crate::vim_state::vim_mut(self).current_mode =
            crate::vim_state::vim_mut(self).public_mode();
    }

    fn is_replaying(&self) -> bool {
        crate::vim_state::vim(self).replaying
    }

    fn set_replaying(&mut self, v: bool) {
        crate::vim_state::vim_mut(self).replaying = v;
    }

    fn is_one_shot_normal(&self) -> bool {
        crate::vim_state::vim(self).one_shot_normal
    }

    fn set_one_shot_normal(&mut self, v: bool) {
        crate::vim_state::vim_mut(self).one_shot_normal = v;
    }

    fn last_find(&self) -> Option<(char, bool, bool)> {
        crate::vim_state::vim(self).last_find
    }

    fn set_last_find(&mut self, target: Option<(char, bool, bool)>) {
        crate::vim_state::vim_mut(self).last_find = target;
    }

    fn sneak(&mut self, c1: char, c2: char, forward: bool, count: usize) {
        crate::vim::apply_sneak(self, c1, c2, forward, count.max(1));
    }

    fn apply_op_sneak(
        &mut self,
        op: crate::vim::Operator,
        c1: char,
        c2: char,
        forward: bool,
        total_count: usize,
    ) {
        crate::vim::apply_op_sneak(self, op, c1, c2, forward, total_count);
    }

    fn last_sneak(&self) -> Option<((char, char), bool)> {
        crate::vim_state::vim(self).last_sneak
    }

    fn last_change(&self) -> Option<crate::vim::LastChange> {
        crate::vim_state::vim(self).last_change.clone()
    }

    fn set_last_change(&mut self, lc: Option<crate::vim::LastChange>) {
        crate::vim_state::vim_mut(self).last_change = lc;
    }

    fn last_change_mut(&mut self) -> Option<&mut crate::vim::LastChange> {
        crate::vim_state::vim_mut(self).last_change.as_mut()
    }

    fn insert_session(&self) -> Option<&crate::vim::InsertSession> {
        crate::vim_state::vim(self).insert_session.as_ref()
    }

    fn insert_session_mut(&mut self) -> Option<&mut crate::vim::InsertSession> {
        crate::vim_state::vim_mut(self).insert_session.as_mut()
    }

    fn take_insert_session(&mut self) -> Option<crate::vim::InsertSession> {
        crate::vim_state::vim_mut(self).insert_session.take()
    }

    fn set_insert_session(&mut self, s: Option<crate::vim::InsertSession>) {
        crate::vim_state::vim_mut(self).insert_session = s;
    }

    // ─── Register selection / chord status / macro controller ──────────────

    fn pending_register(&self) -> Option<char> {
        crate::vim_state::vim(self).pending_register
    }

    fn pending_register_is_clipboard(&self) -> bool {
        matches!(
            crate::vim_state::vim(self).pending_register,
            Some('+') | Some('*')
        )
    }

    fn recording_register(&self) -> Option<char> {
        crate::vim_state::vim(self).recording_macro
    }

    fn pending_count(&self) -> Option<u32> {
        crate::vim_state::vim(self).pending_count_val()
    }

    fn pending_op(&self) -> Option<char> {
        crate::vim_state::vim(self).pending_op_char()
    }

    fn is_chord_pending(&self) -> bool {
        crate::vim_state::vim(self).is_chord_pending()
    }

    fn is_insert_register_pending(&self) -> bool {
        crate::vim_state::vim(self).insert_pending_register
    }

    fn clear_insert_register_pending(&mut self) {
        crate::vim_state::vim_mut(self).insert_pending_register = false;
    }

    fn set_pending_register(&mut self, reg: char) {
        // `-` is the small-delete register (readable/pasteable, e.g. `"-p`);
        // `.`, `/`, `%` and `:` paste but refuse a write
        // (`refuse_read_only_register`).
        if reg.is_ascii_alphanumeric()
            || matches!(reg, '"' | '+' | '*' | '_' | '-')
            || crate::vim::is_read_only_register(reg)
        {
            crate::vim_state::vim_mut(self).pending_register = Some(reg);
        }
        // Invalid chars silently no-op (matches engine FSM behavior).
    }

    fn start_macro_record(&mut self, reg: char) {
        if !(reg.is_ascii_alphabetic() || reg.is_ascii_digit()) {
            return;
        }
        crate::vim_state::vim_mut(self).recording_macro = Some(reg);
        if reg.is_ascii_uppercase() {
            // Seed recording_keys with the existing lowercase register's text
            // decoded back to inputs so capital-register append continues from
            // where the previous recording left off.
            let lower = reg.to_ascii_lowercase();
            let text = self
                .with_registers(|r| r.read(lower).map(|s| s.text.clone()))
                .unwrap_or_default();
            crate::vim_state::vim_mut(self).recording_keys =
                hjkl_engine::input::decode_macro(&text);
        } else {
            crate::vim_state::vim_mut(self).recording_keys.clear();
        }
    }

    fn stop_macro_record(&mut self) {
        let Some(reg) = crate::vim_state::vim_mut(self).recording_macro.take() else {
            return;
        };
        let keys = std::mem::take(&mut crate::vim_state::vim_mut(self).recording_keys);
        let text = hjkl_engine::input::encode_macro(&keys);
        self.set_named_register_text(reg.to_ascii_lowercase(), text);
    }

    fn is_recording_macro(&self) -> bool {
        crate::vim_state::vim(self).recording_macro.is_some()
    }

    fn is_replaying_macro(&self) -> bool {
        crate::vim_state::vim(self).replaying_macro
    }

    fn play_macro(&mut self, reg: char) -> Vec<hjkl_engine::input::Input> {
        let resolved = if reg == '@' {
            match crate::vim_state::vim(self).last_macro {
                Some(r) => r,
                None => return vec![],
            }
        } else {
            reg.to_ascii_lowercase()
        };
        let text = match self.with_registers(|regs| regs.read(resolved).cloned()) {
            Some(slot) if !slot.text.is_empty() => slot.text,
            _ => return vec![],
        };
        let keys = hjkl_engine::input::decode_macro(&text);
        crate::vim_state::vim_mut(self).last_macro = Some(resolved);
        crate::vim_state::vim_mut(self).replaying_macro = true;
        // ONE iteration only — the host loops the count (audit R2). The old
        // `keys.repeat(count)` materialized count × keys.len() Inputs up
        // front, so `999999999@a` allocated multi-GB before playing a key.
        keys
    }

    fn end_macro_replay(&mut self) {
        crate::vim_state::vim_mut(self).replaying_macro = false;
    }

    fn record_input(&mut self, input: hjkl_engine::input::Input) {
        if crate::vim_state::vim(self).recording_macro.is_some()
            && !crate::vim_state::vim(self).replaying_macro
        {
            crate::vim_state::vim_mut(self).recording_keys.push(input);
        }
    }

    // ─── Mode reset / mouse-driven selection / operator range probe ────────

    fn force_normal(&mut self) {
        crate::vim::force_normal_bridge(self);
    }

    fn mouse_click_doc(&mut self, row: usize, col: usize) {
        crate::vim::mouse_click_doc_bridge(self, row, col);
    }

    fn mouse_begin_drag(&mut self) {
        crate::vim::mouse_begin_drag_bridge(self);
    }

    fn range_for_op_motion(
        &mut self,
        motion_key: char,
        total_count: usize,
    ) -> Option<(usize, usize)> {
        crate::vim::range_for_op_motion_bridge(self, motion_key, total_count)
    }

    // ─── Motion dispatch / operator range probes ───────────────────────────

    fn apply_motion(&mut self, kind: MotionKind, count: usize) {
        crate::vim::apply_motion_kind(self, kind, count);
    }

    fn range_for_op_g(&mut self, ch: char, total_count: usize) -> Option<(usize, usize)> {
        crate::vim::range_for_op_g_bridge(self, ch, total_count)
    }

    fn range_for_op_text_obj(
        &self,
        ch: char,
        inner: bool,
        total_count: usize,
    ) -> Option<(usize, usize)> {
        crate::vim::range_for_op_text_obj_bridge(self, ch, inner, total_count)
    }
}
