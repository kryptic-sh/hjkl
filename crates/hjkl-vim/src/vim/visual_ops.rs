//! Vim FSM: visual ops.
//!
//! Split out of the monolithic `vim.rs` (#267 follow-up).

use hjkl_vim_types::{
    InsertReason,
    LastChange,
    Mode,
    Operator,
    RangeKind,
    VisualExtent,
};

use super::*;
use crate::vim_state::{
    vim,
    vim_mut,
};
use hjkl_engine::buf_helpers::{
    buf_line_chars,
    buf_row_count,
    buf_set_cursor_rc,
};
use hjkl_engine::{
    Editor,
    Move,
};

pub use super::block_ops::{
    apply_block_operator,
    block_bounds,
    block_register_width,
    block_replace,
    block_start_col,
    block_yank,
    delete_block_contents,
    replay_block_insert,
    replay_block_replace,
    replay_block_visual_op,
    replicate_block_text,
    update_block_vcol,
};
#[expect(
    unused_imports,
    reason = "keep all former `visual_ops` public items re-exported at `visual_ops::*`"
)]
pub use super::block_ops::{
    block_cols_at,
    block_replace_bounds,
    transform_block_case,
};
pub use super::replace::{
    replay_visual_replace,
    visual_replace_char,
};

pub fn apply_visual_operator<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    op: Operator,
    count: usize,
) {
    include_closed_folds_in_selection(ed);
    visual_operator_body(ed, op, count);
    remember_operator_column(ed);
}

/// vim's `do_pending_operator` in Visual mode: a selection end inside a
/// closed fold takes the whole fold. The earlier end moves to the fold's first
/// line, column 0, and the later one to its last line, past the last
/// character, so `zfjvd` deletes both folded lines with their line breaks.
fn include_closed_folds_in_selection<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
) {
    let mode = vim(ed).mode;
    let anchor = match mode {
        Mode::Visual => vim(ed).visual_anchor,
        Mode::VisualLine => (vim(ed).visual_line_anchor, 0),
        Mode::VisualBlock => vim(ed).block_anchor,
        _ => return,
    };
    let cursor = ed.cursor();
    let fold_edge = |ed: &Editor<hjkl_buffer::View, H>, pos: (usize, usize), last: bool| {
        let (first, end) = expand_linewise_over_closed_folds(ed.buffer(), pos.0, pos.0);
        if first == end {
            pos
        } else if last {
            (end, buf_line_chars(ed.buffer(), end))
        } else {
            (first, 0)
        }
    };
    let anchor_first = anchor < cursor;
    let new_anchor = fold_edge(ed, anchor, !anchor_first);
    let new_cursor = fold_edge(ed, cursor, anchor_first);
    if (new_anchor, new_cursor) == (anchor, cursor) {
        return;
    }
    match mode {
        Mode::Visual => vim_mut(ed).visual_anchor = new_anchor,
        Mode::VisualLine => {
            vim_mut(ed).visual_anchor = new_anchor;
            vim_mut(ed).visual_line_anchor = new_anchor.0;
        }
        _ => {
            vim_mut(ed).block_anchor = new_anchor;
            vim_mut(ed).block_vcol = new_cursor.1;
        }
    }
    buf_set_cursor_rc(ed.buffer_mut(), new_cursor.0, new_cursor.1);
}

/// vim sets `'curswant'` from the cursor once an operator is done
/// (`w_set_curswant`): a following `j` / `k` aims for the column the
/// operator left the cursor in, not the one it had before. The sticky
/// column is a display column, so a tab before the cursor counts at its
/// width. An operator that entered Insert mode leaves that to the end of the
/// insert.
pub fn remember_operator_column<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
) {
    if vim(ed).mode == Mode::Normal {
        remember_cursor_column(ed);
    }
}

/// Make the cursor's display column the sticky column, as vim does after
/// any command that sets `w_set_curswant`: a tab before the cursor counts
/// at its width, and a cursor on a tab in Normal mode at its last cell.
pub fn remember_cursor_column<H: hjkl_engine::types::Host>(ed: &mut Editor<hjkl_buffer::View, H>) {
    let (row, col) = ed.cursor();
    let want = ed.cursor_want(row, col);
    ed.set_sticky_col(Some(want));
}

/// Where a Visual operator starts: the selection's first character, the
/// Visual-line anchor's column 0 (or the cursor when it is above the
/// anchor), or a block's top-left corner. The undo step saves it, and a
/// refused operator leaves the cursor there.
pub fn visual_op_start<H: hjkl_engine::types::Host>(
    ed: &Editor<hjkl_buffer::View, H>,
) -> (usize, usize) {
    let cursor = ed.cursor();
    match vim(ed).mode {
        Mode::Visual => order(vim(ed).visual_anchor, cursor).0,
        Mode::VisualLine if cursor.0 < vim(ed).visual_line_anchor => cursor,
        Mode::VisualLine => (vim(ed).visual_line_anchor, 0),
        Mode::VisualBlock => {
            let (top, _, left, _) = block_bounds(ed);
            (top, left)
        }
        _ => cursor,
    }
}

fn visual_operator_body<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    op: Operator,
    count: usize,
) {
    // `count` is the number of indent levels for `>` / `<` (vim `2>` = two
    // shiftwidths); other visual operators ignore it.
    let levels = count.max(1);
    // Read the explicit register before an operator consumes it, so the
    // dot-repeat entry can name it (`:h redo-register`).
    let register = vim(ed).pending_register;
    if matches!(op, Operator::Delete | Operator::Yank | Operator::Change)
        && refuse_read_only_register(ed)
    {
        // vim's redo still holds a refused `d`, so `.` refuses it again
        // rather than repeating the change before it.
        if op == Operator::Delete {
            let extent = refused_visual_extent(ed);
            record_visual_last_change(ed, op, extent, register, 1);
        }
        let start = visual_op_start(ed);
        refused_operator(ed, op, start, RangeKind::Exclusive);
        return;
    }
    match vim(ed).mode {
        Mode::VisualLine => {
            let (cursor_row, cursor_col) = ed.cursor();
            let anchor_row = vim(ed).visual_line_anchor;
            let top = cursor_row.min(anchor_row);
            let bot = cursor_row.max(anchor_row);
            ed.set_yank_linewise(true);
            // vim takes the Visual-line anchor at column 0, and the earlier of
            // it and the cursor as the operator's start — the cursor the undo
            // step saves and where a yank leaves it: `V>u` returns to
            // (top, 0), `Vk>u` and `Vky` to the cursor. `gq` / `gw` keep the
            // cursor.
            let start_col = if cursor_row < anchor_row {
                cursor_col
            } else {
                0
            };
            if !matches!(op, Operator::Reflow | Operator::ReflowKeepCursor) {
                buf_set_cursor_rc(ed.buffer_mut(), top, start_col);
            }
            match op {
                Operator::Yank => {
                    let text = read_vim_range(ed, (top, 0), (bot, 0), RangeKind::Linewise);
                    if !text.is_empty() {
                        ed.record_yank_to_host(text.clone());
                        let target = vim_mut(ed).pending_register.take();
                        ed.record_yank(text, true, target);
                    }
                    vim_mut(ed).mode = Mode::Normal;
                }
                Operator::Delete => {
                    ed.push_undo();
                    // Capture `total` (incl. ropey's phantom trailing row)
                    // before the cut so the phantom-row clamp below can decide
                    // where the cursor lands. Same reasoning as the `dd`
                    // (linewise.rs) and `run_operator_over_range` (op_motion.rs)
                    // delete paths — a linewise Visual delete reaching the true
                    // last row must not park the cursor on the phantom empty
                    // final line.
                    let total = buf_row_count(ed.buffer());
                    let deleted_through_last = bot + 1 >= total;
                    cut_vim_range(ed, (top, 0), (bot, 0), RangeKind::Linewise);
                    land_after_linewise_delete(ed, top, deleted_through_last);
                    record_visual_last_change(
                        ed,
                        op,
                        VisualExtent::Line {
                            lines: bot - top + 1,
                        },
                        register,
                        1,
                    );
                    vim_mut(ed).mode = Mode::Normal;
                }
                Operator::Change => {
                    // Vim `Vc` / `Vjc`: same linewise-change semantics as
                    // `cc` — preserve first line's indent, enter insert.
                    // Record BEFORE entering insert: `AfterChange` patches
                    // `inserted` into this entry when the user hits Esc.
                    record_visual_last_change(
                        ed,
                        op,
                        VisualExtent::Line {
                            lines: bot - top + 1,
                        },
                        register,
                        1,
                    );
                    change_linewise_rows(ed, top, bot, ed.cursor().1);
                }
                Operator::Uppercase
                | Operator::Lowercase
                | Operator::ToggleCase
                | Operator::Rot13 => {
                    apply_case_op_to_selection(ed, op, (top, 0), (bot, 0), RangeKind::Linewise);
                    // Back to the operator's start, which also becomes the
                    // `j` / `k` column: `VkU` lands where `Vk` left the
                    // cursor, pulled off Visual's one-past-the-end cell.
                    let last_col = buf_line_chars(ed.buffer(), top).saturating_sub(1);
                    ed.move_cursor(Move::Jump {
                        row: top,
                        col: start_col.min(last_col),
                    });
                    record_visual_last_change(
                        ed,
                        op,
                        VisualExtent::Line {
                            lines: bot - top + 1,
                        },
                        register,
                        1,
                    );
                }
                Operator::Indent | Operator::Outdent => {
                    ed.push_undo();
                    if op == Operator::Indent {
                        indent_rows(ed, top, bot, levels);
                    } else {
                        outdent_rows(ed, top, bot, levels);
                    }
                    record_visual_last_change(
                        ed,
                        op,
                        VisualExtent::Line {
                            lines: bot - top + 1,
                        },
                        register,
                        levels,
                    );
                    vim_mut(ed).mode = Mode::Normal;
                }
                Operator::Reflow => {
                    ed.push_undo();
                    let (cursor_row, _) = ed.cursor();
                    let bot = cursor_row.max(vim(ed).visual_line_anchor);
                    reflow_rows(ed, top, bot);
                    vim_mut(ed).mode = Mode::Normal;
                }
                Operator::ReflowKeepCursor => {
                    let saved = ed.cursor();
                    ed.push_undo();
                    let (cursor_row, _) = ed.cursor();
                    let bot = cursor_row.max(vim(ed).visual_line_anchor);
                    let (before, after, opts) = reflow_rows_keep_cursor(ed, top, bot);
                    let (new_row, new_col) =
                        reflow_keep_cursor(top, saved.0, saved.1, &before, &after, opts);
                    buf_set_cursor_rc(ed.buffer_mut(), new_row, new_col);
                    vim_mut(ed).mode = Mode::Normal;
                }
                Operator::AutoIndent => {
                    ed.push_undo();
                    auto_indent_rows(ed, top, bot);
                    vim_mut(ed).mode = Mode::Normal;
                }
                // Filter is dispatched through Editor::filter_range, not here.
                Operator::Filter => {}
                // Comment is dispatched through the app layer (engine_actions.rs), not here.
                Operator::Comment => {}
                // Visual `zf` is handled inline in `handle_after_z`,
                // never routed through this dispatcher.
                Operator::Fold => unreachable!("Visual zf takes its own path"),
            }
        }
        Mode::Visual => {
            ed.set_yank_linewise(false);
            let anchor = vim(ed).visual_anchor;
            let cursor = ed.cursor();
            let (top, bot) = order(anchor, cursor);
            // As in Visual-line: the selection's start is the operator's
            // start, the cursor the undo step saves (`vll~u` returns to the
            // first selected character). `gq` / `gw` keep the cursor.
            if !matches!(op, Operator::Reflow | Operator::ReflowKeepCursor) {
                buf_set_cursor_rc(ed.buffer_mut(), top.0, top.1);
            }
            match op {
                Operator::Yank => {
                    let (from, to, kind) = charwise_visual_range(ed, top, bot);
                    let text = read_vim_range(ed, from, to, kind);
                    if !text.is_empty() {
                        ed.record_yank_to_host(text.clone());
                        let target = vim_mut(ed).pending_register.take();
                        ed.record_yank(text, false, target);
                    }
                    buf_set_cursor_rc(ed.buffer_mut(), top.0, top.1);
                    vim_mut(ed).mode = Mode::Normal;
                }
                Operator::Delete => {
                    ed.push_undo();
                    let (from, to, kind) = charwise_visual_range(ed, top, bot);
                    cut_vim_range(ed, from, to, kind);
                    // A cut through the end of the line leaves the cursor past
                    // the new end; Normal mode puts it on the last character.
                    clamp_cursor_to_normal_mode(ed);
                    record_visual_last_change(ed, op, charwise_extent(top, bot), register, 1);
                    vim_mut(ed).mode = Mode::Normal;
                }
                Operator::Change => {
                    ed.push_undo();
                    // Record BEFORE entering insert: `AfterChange` patches
                    // `inserted` into this entry when the user hits Esc.
                    record_visual_last_change(ed, op, charwise_extent(top, bot), register, 1);
                    let (from, to, kind) = charwise_visual_range(ed, top, bot);
                    cut_vim_range(ed, from, to, kind);
                    begin_insert_noundo(ed, 1, InsertReason::AfterChange);
                }
                Operator::Uppercase
                | Operator::Lowercase
                | Operator::ToggleCase
                | Operator::Rot13 => {
                    let (from, to, kind) = charwise_visual_range(ed, top, bot);
                    apply_case_op_to_selection(ed, op, from, to, kind);
                    record_visual_last_change(ed, op, charwise_extent(top, bot), register, 1);
                }
                Operator::Indent | Operator::Outdent => {
                    ed.push_undo();
                    if op == Operator::Indent {
                        indent_rows(ed, top.0, bot.0, levels);
                    } else {
                        outdent_rows(ed, top.0, bot.0, levels);
                    }
                    // Indent/outdent always act linewise regardless of the
                    // originating charwise selection (`:h v_>` — columns are
                    // ignored), so the dot-repeat extent is Line, not Char.
                    record_visual_last_change(
                        ed,
                        op,
                        VisualExtent::Line {
                            lines: bot.0 - top.0 + 1,
                        },
                        register,
                        levels,
                    );
                    vim_mut(ed).mode = Mode::Normal;
                }
                Operator::Reflow => {
                    ed.push_undo();
                    let anchor = vim(ed).visual_anchor;
                    let cursor = ed.cursor();
                    let (top, bot) = order(anchor, cursor);
                    reflow_rows(ed, top.0, bot.0);
                    vim_mut(ed).mode = Mode::Normal;
                }
                Operator::ReflowKeepCursor => {
                    let saved = ed.cursor();
                    ed.push_undo();
                    let anchor = vim(ed).visual_anchor;
                    let cursor = ed.cursor();
                    let (top, bot) = order(anchor, cursor);
                    let (before, after, opts) = reflow_rows_keep_cursor(ed, top.0, bot.0);
                    let (new_row, new_col) =
                        reflow_keep_cursor(top.0, saved.0, saved.1, &before, &after, opts);
                    buf_set_cursor_rc(ed.buffer_mut(), new_row, new_col);
                    vim_mut(ed).mode = Mode::Normal;
                }
                Operator::AutoIndent => {
                    ed.push_undo();
                    let anchor = vim(ed).visual_anchor;
                    let cursor = ed.cursor();
                    let (top, bot) = order(anchor, cursor);
                    auto_indent_rows(ed, top.0, bot.0);
                    vim_mut(ed).mode = Mode::Normal;
                }
                // Filter is dispatched through Editor::filter_range, not here.
                Operator::Filter => {}
                // Comment is dispatched through the app layer (engine_actions.rs), not here.
                Operator::Comment => {}
                Operator::Fold => unreachable!("Visual zf takes its own path"),
            }
        }
        Mode::VisualBlock => apply_block_operator(ed, op, levels),
        _ => {}
    }
}
/// B1: record `LastChange::VisualOp` for dot-repeat, unless this call is
/// itself a replay (`.` must not overwrite the entry it's replaying).
/// The size `.` would replay the current Visual selection at.
fn refused_visual_extent<H: hjkl_engine::types::Host>(
    ed: &Editor<hjkl_buffer::View, H>,
) -> VisualExtent {
    let cursor = ed.cursor();
    match vim(ed).mode {
        Mode::VisualLine => {
            let anchor = vim(ed).visual_line_anchor;
            VisualExtent::Line {
                lines: anchor.abs_diff(cursor.0) + 1,
            }
        }
        Mode::VisualBlock => {
            let (top, bot, cols) = block_rect(ed);
            block_extent(top, bot, cols)
        }
        _ => {
            let (top, bot) = order(vim(ed).visual_anchor, cursor);
            charwise_extent(top, bot)
        }
    }
}
pub(super) fn record_visual_last_change<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    op: Operator,
    extent: VisualExtent,
    register: Option<char>,
    levels: usize,
) {
    if !vim(ed).replaying {
        vim_mut(ed).last_change = Some(LastChange::VisualOp {
            op,
            extent,
            inserted: None,
            register,
            levels,
        });
    }
}
/// The range a charwise Visual selection `top..=bot` covers. On an empty
/// line the selection's one cell is the line break, which vim yanks and
/// changes with it (`vy` there yanks "\n"); as an exclusive range ending at
/// the next line's start, reading and cutting agree on that. The buffer's
/// last line has no break: ropey's phantom row after a trailing newline is
/// not a line.
pub fn charwise_visual_range<H: hjkl_engine::types::Host>(
    ed: &Editor<hjkl_buffer::View, H>,
    top: (usize, usize),
    bot: (usize, usize),
) -> ((usize, usize), (usize, usize), RangeKind) {
    let rows = buf_row_count(ed.buffer());
    let next_is_line =
        bot.0 + 1 < rows && !(bot.0 + 2 == rows && buf_line_chars(ed.buffer(), bot.0 + 1) == 0);
    if bot.1 >= buf_line_chars(ed.buffer(), bot.0) && next_is_line {
        (top, (bot.0 + 1, 0), RangeKind::Exclusive)
    } else {
        (top, bot, RangeKind::Inclusive)
    }
}
/// B1: derive the charwise dot-repeat extent from an ordered `(top, bot)`
/// INCLUSIVE range (`:h v_.`). Single-line selections store the raw
/// selected char count as `width` (replay selects that many chars starting
/// at the cursor); multi-line selections store the last line's char count
/// measured from column 0 (replay's last line always starts at column 0 —
/// only the first line tracks the cursor's column).
pub(super) fn charwise_extent(top: (usize, usize), bot: (usize, usize)) -> VisualExtent {
    if top.0 == bot.0 {
        VisualExtent::Char {
            lines: 1,
            width: bot.1 - top.1 + 1,
        }
    } else {
        VisualExtent::Char {
            lines: bot.0 - top.0 + 1,
            width: bot.1 + 1,
        }
    }
}
pub fn visual_selection_for_search<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
) -> ((usize, usize), String) {
    match vim(ed).mode {
        Mode::Visual => {
            let (top, bot) = order(vim(ed).visual_anchor, ed.cursor());
            (top, read_vim_range(ed, top, bot, RangeKind::Inclusive))
        }
        Mode::VisualLine => {
            let top = vim(ed).visual_line_anchor.min(ed.cursor().0);
            let bot = vim(ed).visual_line_anchor.max(ed.cursor().0);
            let text = read_vim_range(ed, (top, 0), (bot, 0), RangeKind::Linewise);
            (
                (top, 0),
                text.strip_suffix('\n').unwrap_or(&text).to_owned(),
            )
        }
        Mode::VisualBlock => {
            let (top, bot, cols) = block_rect(ed);
            (
                (top, block_start_col(ed, top, cols)),
                block_yank(ed, top, bot, cols),
            )
        }
        Mode::Normal | Mode::Insert => (ed.cursor(), String::new()),
    }
}
