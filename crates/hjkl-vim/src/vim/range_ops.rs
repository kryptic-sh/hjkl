//! Vim FSM: range ops.
//!
//! Split out of the monolithic `vim.rs` (#267 follow-up).

use hjkl_vim_types::{
    Mode,
    Motion,
    Operator,
    RangeKind,
};

use super::*;
use crate::vim_state::{
    vim,
    vim_mut,
};
use hjkl_engine::Editor;
use hjkl_engine::buf_helpers::{
    buf_line_chars,
    buf_set_cursor_rc,
};

/// Delete the range `[start, end)` (interpretation determined by `kind`) and
/// stash the deleted text in `register`. `'"'` is the unnamed register.
pub fn delete_range_bridge<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    start: (usize, usize),
    end: (usize, usize),
    kind: RangeKind,
    register: char,
) {
    vim_mut(ed).pending_register = Some(register);
    run_operator_over_range(ed, Operator::Delete, start, end, kind);
}
/// Yank (copy) the range `[start, end)` into `register` without mutating the
/// buffer. `'"'` is the unnamed register.
pub fn yank_range_bridge<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    start: (usize, usize),
    end: (usize, usize),
    kind: RangeKind,
    register: char,
) {
    vim_mut(ed).pending_register = Some(register);
    run_operator_over_range(ed, Operator::Yank, start, end, kind);
}
/// Delete the range `[start, end)` and enter Insert mode (vim `c` operator).
/// The deleted text is stashed in `register`. Mode transitions to Insert on
/// return; the caller must not issue further normal-mode ops until the insert
/// session ends.
pub fn change_range_bridge<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    start: (usize, usize),
    end: (usize, usize),
    kind: RangeKind,
    register: char,
) {
    vim_mut(ed).pending_register = Some(register);
    run_operator_over_range(ed, Operator::Change, start, end, kind);
}
/// Indent (`count > 0`) or outdent (`count < 0`) the row span `[start.0,
/// end.0]`. `shiftwidth` overrides the editor's `settings().shiftwidth` for
/// this call; pass `0` to use the editor setting. The column parts of `start`
/// / `end` are ignored — indent is always linewise.
pub fn indent_range_bridge<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    start: (usize, usize),
    end: (usize, usize),
    count: i32,
    shiftwidth: u32,
) {
    if count == 0 {
        return;
    }
    let (top_row, bot_row) = if start.0 <= end.0 {
        (start.0, end.0)
    } else {
        (end.0, start.0)
    };
    // Temporarily override shiftwidth when the caller provides one.
    let original_sw = ed.settings().shiftwidth;
    if shiftwidth > 0 {
        ed.settings_mut().shiftwidth = shiftwidth as usize;
    }
    ed.push_undo();
    let abs_count = count.unsigned_abs() as usize;
    if count > 0 {
        indent_rows(ed, top_row, bot_row, abs_count);
    } else {
        outdent_rows(ed, top_row, bot_row, abs_count);
    }
    if shiftwidth > 0 {
        ed.settings_mut().shiftwidth = original_sw;
    }
    vim_mut(ed).mode = Mode::Normal;
}
/// Apply a case transformation (`Uppercase` / `Lowercase` / `ToggleCase`) to
/// the range `[start, end)`. Only the three case `Operator` variants are valid;
/// other variants are silently ignored (no-op).
pub fn case_range_bridge<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    start: (usize, usize),
    end: (usize, usize),
    kind: RangeKind,
    op: Operator,
) {
    match op {
        Operator::Uppercase | Operator::Lowercase | Operator::ToggleCase | Operator::Rot13 => {}
        _ => return,
    }
    let (top, bot) = order(start, end);
    apply_case_op_to_selection(ed, op, top, bot, kind);
}
/// Delete a rectangular VisualBlock selection. `top_row`/`bot_row` are
/// inclusive line bounds; `left_col`/`right_col` are inclusive char-column
/// bounds. Short lines that don't reach `right_col` lose only the chars
/// that exist (ragged-edge, matching engine FSM). `register` is honoured;
/// `'"'` selects the unnamed register.
pub fn delete_block_bridge<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    top_row: usize,
    bot_row: usize,
    left_col: usize,
    right_col: usize,
    register: char,
) {
    vim_mut(ed).pending_register = Some(register);
    let saved_anchor = vim(ed).block_anchor;
    let saved_vcol = vim(ed).block_vcol;
    vim_mut(ed).block_anchor = (top_row, left_col);
    vim_mut(ed).block_vcol = right_col;
    // Deliberately do NOT touch `block_to_eol` here: this bridge is the
    // app's live keystroke path for VisualBlock `d` (`AppAction::VisualOp`
    // reads `block_highlight()` then calls this), so the caller is still
    // in VisualBlock mode and `block_to_eol` correctly reflects whether
    // `$` (`:h v_b_$`) is active. `apply_block_operator` resolves its own
    // per-row right edge when ragged, ignoring `right_col` entirely, so
    // passing a stale/snapshotted `right_col` through is harmless either
    // way.
    // Compute clamped col before the mutable borrow for buf_set_cursor_rc.
    let clamped = right_col.min(buf_line_chars(ed.buffer(), bot_row).saturating_sub(1));
    // Place cursor at bot_row / right_col so block_bounds resolves correctly.
    buf_set_cursor_rc(ed.buffer_mut(), bot_row, clamped);
    apply_block_operator(ed, Operator::Delete, 1);
    // Restore — block_anchor/vcol are only meaningful in VisualBlock mode;
    // after the op we're in Normal so restoring is a no-op for the user but
    // keeps state coherent if the caller inspects fields.
    vim_mut(ed).block_anchor = saved_anchor;
    vim_mut(ed).block_vcol = saved_vcol;
}
/// Yank a rectangular VisualBlock selection into `register`.
pub fn yank_block_bridge<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    top_row: usize,
    bot_row: usize,
    left_col: usize,
    right_col: usize,
    register: char,
) {
    vim_mut(ed).pending_register = Some(register);
    let saved_anchor = vim(ed).block_anchor;
    let saved_vcol = vim(ed).block_vcol;
    vim_mut(ed).block_anchor = (top_row, left_col);
    vim_mut(ed).block_vcol = right_col;
    // See `delete_block_bridge` — `block_to_eol` is deliberately preserved.
    let clamped = right_col.min(buf_line_chars(ed.buffer(), bot_row).saturating_sub(1));
    buf_set_cursor_rc(ed.buffer_mut(), bot_row, clamped);
    apply_block_operator(ed, Operator::Yank, 1);
    vim_mut(ed).block_anchor = saved_anchor;
    vim_mut(ed).block_vcol = saved_vcol;
}
/// Delete a rectangular VisualBlock selection and enter Insert mode (`c`).
/// The deleted text is stashed in `register`. Mode is Insert on return.
pub fn change_block_bridge<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    top_row: usize,
    bot_row: usize,
    left_col: usize,
    right_col: usize,
    register: char,
) {
    vim_mut(ed).pending_register = Some(register);
    let saved_anchor = vim(ed).block_anchor;
    let saved_vcol = vim(ed).block_vcol;
    vim_mut(ed).block_anchor = (top_row, left_col);
    vim_mut(ed).block_vcol = right_col;
    // See `delete_block_bridge` — `block_to_eol` is deliberately preserved.
    let clamped = right_col.min(buf_line_chars(ed.buffer(), bot_row).saturating_sub(1));
    buf_set_cursor_rc(ed.buffer_mut(), bot_row, clamped);
    apply_block_operator(ed, Operator::Change, 1);
    vim_mut(ed).block_anchor = saved_anchor;
    vim_mut(ed).block_vcol = saved_vcol;
}
/// Shift a rectangular VisualBlock selection right (`count > 0`) or left
/// (`count < 0`) by `|count|` shiftwidths at the block's left edge, as the
/// FSM's block `>` / `<` do (vim's `shift_block`, not a linewise indent).
/// `count == 0` is a no-op.
pub fn indent_block_bridge<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    top_row: usize,
    bot_row: usize,
    left_col: usize,
    right_col: usize,
    count: i32,
) {
    if count == 0 {
        return;
    }
    let saved_anchor = vim(ed).block_anchor;
    let saved_vcol = vim(ed).block_vcol;
    vim_mut(ed).block_anchor = (top_row, left_col);
    vim_mut(ed).block_vcol = right_col;
    // See `delete_block_bridge` — `block_to_eol` is deliberately preserved.
    let clamped = right_col.min(buf_line_chars(ed.buffer(), bot_row).saturating_sub(1));
    buf_set_cursor_rc(ed.buffer_mut(), bot_row, clamped);
    let op = if count > 0 {
        Operator::Indent
    } else {
        Operator::Outdent
    };
    apply_block_operator(ed, op, count.unsigned_abs() as usize);
    vim_mut(ed).block_anchor = saved_anchor;
    vim_mut(ed).block_vcol = saved_vcol;
}
/// Auto-indent (v1 dumb shiftwidth) the row span `[start.0, end.0]`. Column
/// parts are ignored — auto-indent is always linewise. See
/// `auto_indent_rows` for the algorithm and its v1 limitations.
pub fn auto_indent_range_bridge<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    start: (usize, usize),
    end: (usize, usize),
) {
    let (top_row, bot_row) = if start.0 <= end.0 {
        (start.0, end.0)
    } else {
        (end.0, start.0)
    };
    ed.push_undo();
    auto_indent_rows(ed, top_row, bot_row);
    vim_mut(ed).mode = Mode::Normal;
}
/// Resolve the range of `iw` (inner word) at the current cursor position.
/// Returns `None` if no word exists at the cursor.
pub fn text_object_inner_word_bridge<H: hjkl_engine::types::Host>(
    ed: &Editor<hjkl_buffer::View, H>,
) -> Option<((usize, usize), (usize, usize))> {
    word_text_object(ed, true, false, 1)
}
/// Resolve the range of `aw` (around word) at the current cursor position.
/// Includes trailing whitespace (or leading whitespace if no trailing exists).
pub fn text_object_around_word_bridge<H: hjkl_engine::types::Host>(
    ed: &Editor<hjkl_buffer::View, H>,
) -> Option<((usize, usize), (usize, usize))> {
    word_text_object(ed, false, false, 1)
}
/// Resolve the range of `iW` (inner WORD) at the current cursor position.
/// A WORD is any run of non-whitespace characters (no punctuation splitting).
pub fn text_object_inner_big_word_bridge<H: hjkl_engine::types::Host>(
    ed: &Editor<hjkl_buffer::View, H>,
) -> Option<((usize, usize), (usize, usize))> {
    word_text_object(ed, true, true, 1)
}
/// Resolve the range of `aW` (around WORD) at the current cursor position.
/// Includes trailing whitespace (or leading whitespace if no trailing exists).
pub fn text_object_around_big_word_bridge<H: hjkl_engine::types::Host>(
    ed: &Editor<hjkl_buffer::View, H>,
) -> Option<((usize, usize), (usize, usize))> {
    word_text_object(ed, false, true, 1)
}
pub fn range_for_op_motion_bridge<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    motion_key: char,
    total_count: usize,
) -> Option<(usize, usize)> {
    let start = ed.cursor();
    // Reuse the same logic as apply_op_motion_key but only read the
    // target row — we parse the motion, apply it to move the cursor,
    // then immediately restore.
    let input = hjkl_engine::input::Input {
        key: hjkl_engine::input::Key::Char(motion_key),
        ctrl: false,
        alt: false,
        shift: false,
    };
    let motion = parse_motion(&input)?;
    // Resolve FindRepeat and cw/cW quirks just like apply_op_motion_key.
    let motion = match motion {
        Motion::FindRepeat { reverse } => match vim(ed).last_find {
            Some((ch, forward, till)) => Motion::Find {
                ch,
                forward: if reverse { !forward } else { forward },
                till,
            },
            None => return None,
        },
        m => m,
    };
    apply_motion_cursor_ctx(ed, &motion, total_count, true);
    let end = ed.cursor();
    // Restore cursor.
    buf_set_cursor_rc(ed.buffer_mut(), start.0, start.1);
    let (r0, r1) = (start.0.min(end.0), start.0.max(end.0));
    Some((r0, r1))
}
pub fn range_for_op_g_bridge<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    ch: char,
    total_count: usize,
) -> Option<(usize, usize)> {
    let start = ed.cursor();
    let motion = op_g_motion(ch)?;
    apply_motion_cursor_ctx(ed, &motion, total_count, true);
    let end = ed.cursor();
    buf_set_cursor_rc(ed.buffer_mut(), start.0, start.1);
    let (r0, r1) = (start.0.min(end.0), start.0.max(end.0));
    Some((r0, r1))
}
pub fn range_for_op_text_obj_bridge<H: hjkl_engine::types::Host>(
    ed: &Editor<hjkl_buffer::View, H>,
    ch: char,
    inner: bool,
    total_count: usize,
) -> Option<(usize, usize)> {
    let obj = text_object_from_char(ch)?;
    let (start, end, _kind) = text_object_range(ed, obj, inner, total_count.max(1))?;
    let (r0, r1) = (start.0.min(end.0), start.0.max(end.0));
    Some((r0, r1))
}
