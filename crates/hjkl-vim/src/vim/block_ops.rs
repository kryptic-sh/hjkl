//! Vim FSM: Visual-block operators and block replay.

use hjkl_vim_types::{
    InsertReason,
    LastChange,
    Mode,
    Motion,
    Operator,
    RangeKind,
    VisualExtent,
};

use hjkl_engine::rope_util::rope_line_to_str;

use super::*;
use crate::vim_state::{
    vim,
    vim_mut,
};
use hjkl_engine::Editor;
use hjkl_engine::buf_helpers::{
    buf_line,
    buf_line_chars,
    buf_row_count,
    buf_set_cursor_rc,
};

/// B-block: derive the blockwise dot-repeat extent (`:h v_.` for blocks)
/// from an ordered inclusive rectangle. `rows`/`cols` are the height/width;
/// `to_eol` carries the `$`-ragged flag so replay re-runs to each row's own
/// EOL (`:h v_b_$`).
/// What `.` needs to rebuild a block: its rows and its width in display
/// columns (vim's `v_.` replays the same screen size from the cursor).
pub(super) fn block_extent(top: usize, bot: usize, cols: BlockCols) -> VisualExtent {
    let to_eol = cols.right == usize::MAX;
    VisualExtent::Block {
        rows: bot - top + 1,
        cols: if to_eol {
            1
        } else {
            cols.right + 1 - cols.left
        },
        to_eol,
    }
}
/// Compute `(top_row, bot_row, left_col, right_col)` for the current
/// VisualBlock selection. Columns are inclusive on both ends. Uses the
/// tracked virtual column (see [`update_block_vcol`] for when it moves)
/// rather than reading the cursor directly.
pub fn block_bounds<H: hjkl_engine::types::Host>(
    ed: &Editor<hjkl_buffer::View, H>,
) -> (usize, usize, usize, usize) {
    let (ar, ac) = vim(ed).block_anchor;
    let (cr, _) = ed.cursor();
    let cc = vim(ed).block_vcol;
    let top = ar.min(cr);
    let bot = ar.max(cr);
    let left = ac.min(cc);
    let right = ac.max(cc);
    (top, bot, left, right)
}
/// Update the virtual column after a motion in VisualBlock mode.
/// Horizontal motions and `j` / `k` sync `block_vcol` to the new cursor
/// column; search and the other motions leave it alone.
///
/// `$` (`Motion::LineEnd`) additionally marks the block "ragged" (`:h
/// v_b_$`, [`crate::vim_state::VimState::block_to_eol`]) — every row then
/// resolves its own right edge to its own EOL until a DIFFERENT
/// horizontal motion re-establishes a fixed column, at which point the
/// flag clears. `j` / `k` preserve it, matching vim.
pub fn update_block_vcol<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    motion: &Motion,
) {
    match motion {
        Motion::LineEnd => {
            vim_mut(ed).block_vcol = ed.cursor().1;
            vim_mut(ed).block_to_eol = true;
        }
        Motion::Left
        | Motion::Right
        | Motion::SpaceFwd
        | Motion::BackspaceBack
        | Motion::WordFwd
        | Motion::BigWordFwd
        | Motion::WordBack
        | Motion::BigWordBack
        | Motion::WordEnd
        | Motion::BigWordEnd
        | Motion::WordEndBack
        | Motion::BigWordEndBack
        | Motion::LineStart
        | Motion::Home
        | Motion::FirstNonBlank
        | Motion::LastNonBlank
        | Motion::LineMiddle
        | Motion::ScreenLineMiddle
        | Motion::ScreenLineStart
        | Motion::ScreenLineFirstNonBlank
        | Motion::ScreenLineEnd
        | Motion::WordAtCursor { .. }
        | Motion::Find { .. }
        | Motion::FindRepeat { .. }
        | Motion::MatchBracket
        // `gg` / `G` / `H` / `M` / `L` reset vim's curswant to where they
        // land (under 'startofline', which hjkl follows), so the block's
        // column follows them: `<C-v>Gd` takes columns 0 to the anchor's.
        | Motion::FileTop
        | Motion::FileBottom
        | Motion::ViewportTop
        | Motion::ViewportMiddle
        | Motion::ViewportBottom
        // So do the other jumps that set curswant: `{` `}` `(` `)`, the
        // section and unmatched-bracket motions, `+` `-` `_`, `|`, `n` `N`.
        | Motion::ParagraphPrev
        | Motion::ParagraphNext
        | Motion::SentencePrev
        | Motion::SentenceNext
        | Motion::SectionBackward
        | Motion::SectionForward
        | Motion::SectionEndBackward
        | Motion::SectionEndForward
        | Motion::UnmatchedBracket { .. }
        | Motion::FirstNonBlankNextLine
        | Motion::FirstNonBlankPrevLine
        | Motion::FirstNonBlankLine
        | Motion::GotoColumn
        | Motion::SearchNext { .. } => {
            vim_mut(ed).block_vcol = ed.cursor().1;
            vim_mut(ed).block_to_eol = false;
        }
        // `j` / `k` — vim's `block_prep` reads the cursor's own column, which
        // the curswant puts back once the cursor reaches a long enough line,
        // so on a shorter line the block narrows to where the cursor landed
        // (the NUL, in Visual). The ragged flag survives.
        Motion::Up | Motion::Down => {
            vim_mut(ed).block_vcol = ed.cursor().1;
        }
        // `gj` / `gk` and `H` / `M` / `L` — preserve vcol AND the ragged flag.
        _ => {}
    }
}
/// Yank / delete / change / replace a rectangular selection. Yanked text
/// is stored as one string per row joined with `\n`, but the register is
/// flagged BLOCKWISE (with the block's column width) so `p`/`P` re-insert
/// it as columns at the cursor — vim's true block-paste geometry — rather
/// than spilling each row onto its own new line (see the `blockwise` slot
/// flag and `do_block_paste`). The joined-`\n` string is also what the RPC
/// / charwise-fallback paths read.
pub fn apply_block_operator<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    op: Operator,
    count: usize,
) {
    // Same capture as `apply_visual_operator` — this is also reached
    // directly from `range_ops`, so it cannot rely on that one.
    let register = vim(ed).pending_register;
    // The block in display columns; a `$` block (`:h v_b_$`) has
    // `cols.right == usize::MAX`, so every row runs to its own end.
    let (top, bot, cols) = block_rect(ed);
    let left_col =
        block_start_col(ed, top, cols).min(buf_line_chars(ed.buffer(), top).saturating_sub(1));
    if matches!(op, Operator::Delete | Operator::Yank | Operator::Change)
        && refuse_read_only_register(ed)
    {
        refused_operator(ed, op, (top, left_col), RangeKind::Exclusive);
        return;
    }
    // Snapshot the block text for yank / clipboard.
    let yank = block_yank(ed, top, bot, cols);
    let block_width = block_register_width(&yank, cols);
    // vim's `do_pending_operator` puts the cursor on the operator's start
    // before the operator saves its undo step, so `u` returns to the block's
    // top-left corner, not to where the selection ended.
    ed.jump_cursor(top, left_col);

    match op {
        Operator::Yank => {
            if !yank.is_empty() {
                ed.record_yank_to_host(yank.clone());
                let target = vim_mut(ed).pending_register.take();
                ed.record_yank_block(yank, block_width, target);
            }
            vim_mut(ed).mode = Mode::Normal;
            ed.jump_cursor(top, left_col);
        }
        Operator::Delete => {
            // vim's `op_delete` leaves the cursor at the top row's `textcol +
            // startspaces`: past the spaces a split tab leaves before the block.
            let top_line = buf_line(ed.buffer(), top).unwrap_or_default();
            let top_span = block_row(&top_line, cols, ed.settings().tabstop, true);
            let land_col = top_span.start + top_span.startspaces;
            ed.push_undo();
            delete_block_contents(ed, top, bot, cols);
            if !yank.is_empty() {
                ed.record_yank_to_host(yank.clone());
                let target = vim_mut(ed).pending_register.take();
                ed.record_delete_block(yank, block_width, target);
            }
            vim_mut(ed).mode = Mode::Normal;
            // Cursor lands on the block's left column, clamped to the row's
            // new last valid column — a ragged (`D` / `$`) delete can leave
            // the top row shorter than `left`, and nvim parks on its EOL
            // rather than past it (`<C-v>jjD` on "abcd…" → (0,0), not (0,1)).
            let line_len = buf_line_chars(ed.buffer(), top);
            ed.jump_cursor(top, land_col.min(line_len.saturating_sub(1)));
            record_visual_last_change(ed, op, block_extent(top, bot, cols), register, 1);
        }
        Operator::Change => {
            ed.push_undo();
            // Record BEFORE entering insert: the `BlockChange` finish site
            // (insert_session.rs) patches `inserted` into this entry on Esc, exactly
            // as `AfterChange` does for charwise/linewise `c`.
            record_visual_last_change(ed, op, block_extent(top, bot, cols), register, 1);
            // `c`'s replicated typed text always lands at the LEFT column
            // on every row (`:h v_b_c`) — unaffected by a ragged right
            // edge, so only the delete side needs `to_eol`.
            // The typed text goes where the block's left edge now falls on
            // the top row, past any spaces a cut tab left behind.
            let top_line = buf_line(ed.buffer(), top).unwrap_or_default();
            let top_span = block_row(&top_line, cols, ed.settings().tabstop, true);
            let insert_col = top_span.start + top_span.startspaces;
            delete_block_contents(ed, top, bot, cols);
            if !yank.is_empty() {
                ed.record_yank_to_host(yank.clone());
                let target = vim_mut(ed).pending_register.take();
                ed.record_delete_block(yank, block_width, target);
            }
            ed.jump_cursor(top, insert_col);
            begin_insert_noundo(
                ed,
                1,
                InsertReason::BlockChange {
                    top,
                    bot,
                    col: insert_col,
                },
            );
        }
        Operator::Uppercase | Operator::Lowercase | Operator::ToggleCase | Operator::Rot13 => {
            ed.push_undo();
            transform_block_case(ed, op, top, bot, cols);
            vim_mut(ed).mode = Mode::Normal;
            ed.jump_cursor(top, left_col);
            record_visual_last_change(ed, op, block_extent(top, bot, cols), register, 1);
        }
        Operator::Indent | Operator::Outdent => {
            // VisualBlock `>` / `<` shifts at the BLOCK's left column, not at
            // the start of the line. This used to fall through to the
            // linewise `indent_rows` / `outdent_rows` under a comment
            // claiming vim did the same; it does not — `<C-v>jl>` with the
            // block starting at column 2 turns "abcdef" into "ab    cdef",
            // where the linewise fallback produced "    abcdef".
            ed.push_undo();
            if op == Operator::Indent {
                indent_block(ed, top, bot, cols, count.max(1));
            } else {
                outdent_block(ed, top, bot, cols, count.max(1));
            }
            vim_mut(ed).mode = Mode::Normal;
            record_visual_last_change(ed, op, block_extent(top, bot, cols), register, count.max(1));
        }
        Operator::Fold => unreachable!("Visual zf takes its own path"),
        Operator::Reflow => {
            // Reflow over the block falls back to linewise reflow over
            // the row range — column slicing for `gq` doesn't make
            // sense.
            ed.push_undo();
            reflow_rows(ed, top, bot);
            vim_mut(ed).mode = Mode::Normal;
        }
        Operator::ReflowKeepCursor => {
            // `gw` over a block: same fallback as `gq` but restore cursor.
            let saved = ed.cursor();
            ed.push_undo();
            let (before, after, opts) = reflow_rows_keep_cursor(ed, top, bot);
            let (new_row, new_col) =
                reflow_keep_cursor(top, saved.0, saved.1, &before, &after, opts);
            buf_set_cursor_rc(ed.buffer_mut(), new_row, new_col);
            vim_mut(ed).mode = Mode::Normal;
        }
        Operator::AutoIndent => {
            // AutoIndent over the block falls back to linewise
            // auto-indent over the row range.
            ed.push_undo();
            auto_indent_rows(ed, top, bot);
            vim_mut(ed).mode = Mode::Normal;
        }
        // Filter is dispatched through Editor::filter_range, not here.
        Operator::Filter => {}
        // Comment is dispatched through the app layer (engine_actions.rs), not here.
        Operator::Comment => {}
    }
}
/// In-place case transform over the block's rows, each over the characters
/// wholly inside the block's display columns (vim's `op_tilde` over
/// `block_prep`). Rows that end before the block are left alone.
pub fn transform_block_case<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    op: Operator,
    top: usize,
    bot: usize,
    cols: BlockCols,
) {
    use hjkl_buffer::{
        Edit,
        Position,
    };
    let tabstop = ed.settings().tabstop;
    let rope = hjkl_engine::types::Query::rope(ed.buffer());
    for r in top..=bot.min(rope.len_lines().saturating_sub(1)) {
        let line = rope_line_to_str(&rope, r);
        let span = block_row(&line, cols, tabstop, false);
        if span.start >= span.end {
            continue;
        }
        let mid: String = line
            .chars()
            .skip(span.start)
            .take(span.end - span.start)
            .collect();
        let transformed = match op {
            Operator::Uppercase => mid.to_uppercase(),
            Operator::Lowercase => mid.to_lowercase(),
            Operator::ToggleCase => toggle_case_str(&mid),
            Operator::Rot13 => rot13_str(&mid),
            _ => mid,
        };
        ed.mutate_edit(Edit::Replace {
            start: Position::new(r, span.start),
            end: Position::new(r, span.end),
            with: transformed,
        });
    }
    let saved_yank = ed.yank();
    let saved_linewise = ed.yank_linewise();
    let start =
        block_start_col(ed, top, cols).min(buf_line_chars(ed.buffer(), top).saturating_sub(1));
    buf_set_cursor_rc(ed.buffer_mut(), top, start);
    ed.set_yank(saved_yank);
    ed.set_yank_linewise(saved_linewise);
}
/// The character the block starts at on `row`: the one holding its left
/// display column, or the row's end when the row stops short of it. Where
/// vim's `do_pending_operator` puts the cursor before a block operator.
pub fn block_start_col<H: hjkl_engine::types::Host>(
    ed: &Editor<hjkl_buffer::View, H>,
    row: usize,
    cols: BlockCols,
) -> usize {
    let line = buf_line(ed.buffer(), row).unwrap_or_default();
    block_row(&line, cols, ed.settings().tabstop, true).start
}
/// The display columns of a block `width` cells wide whose left edge is the
/// character at `col` on `row`, as dot-repeat rebuilds one at the cursor
/// (vim's `v_.` keeps the block's screen size).
pub fn block_cols_at<H: hjkl_engine::types::Host>(
    ed: &Editor<hjkl_buffer::View, H>,
    row: usize,
    col: usize,
    width: usize,
    to_eol: bool,
) -> BlockCols {
    let line = buf_line(ed.buffer(), row).unwrap_or_default();
    let left = hjkl_buffer::char_col_to_visual_col(&line, col, ed.settings().tabstop);
    BlockCols {
        left,
        right: if to_eol {
            usize::MAX
        } else {
            left + width.max(1) - 1
        },
    }
}
/// Yank the block: on each row the characters wholly inside its display
/// columns, with spaces for the cells of a character straddling an edge, and
/// a row that ends before the block padded to its width (vim's `op_yank` over
/// `block_prep`). A `$` block takes each row to its own end.
pub fn block_yank<H: hjkl_engine::types::Host>(
    ed: &Editor<hjkl_buffer::View, H>,
    top: usize,
    bot: usize,
    cols: BlockCols,
) -> String {
    let tabstop = ed.settings().tabstop;
    let rope = hjkl_engine::types::Query::rope(ed.buffer());
    let n = rope.len_lines();
    let mut rows: Vec<String> = Vec::new();
    for r in top..=bot {
        if r >= n {
            break;
        }
        let line = rope_line_to_str(&rope, r);
        let span = block_row(&line, cols, tabstop, false);
        let mut text = " ".repeat(span.startspaces);
        text.extend(line.chars().skip(span.start).take(span.end - span.start));
        text.push_str(&" ".repeat(span.endspaces));
        rows.push(text);
    }
    rows.join("\n")
}
/// The width a block register pads each row to on paste: the block's
/// display width, or the widest row of a `$` block.
pub fn block_register_width(yank: &str, cols: BlockCols) -> usize {
    if cols.right == usize::MAX {
        yank.split('\n')
            .map(|s| s.chars().count())
            .max()
            .unwrap_or(0)
    } else {
        cols.right + 1 - cols.left
    }
}
/// Delete the block from each row: the characters it covers, a character
/// straddling an edge taken whole with the cells of it outside the block put
/// back as spaces (vim's `op_delete` over `block_prep`). Each row is its own
/// edit in the caller's undo group (no `push_undo` here).
pub fn delete_block_contents<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    top: usize,
    bot: usize,
    cols: BlockCols,
) {
    use hjkl_buffer::{
        Edit,
        Position,
    };
    ed.sync_buffer_content_from_textarea();
    let tabstop = ed.settings().tabstop;
    let last_row = bot.min(buf_row_count(ed.buffer()).saturating_sub(1));
    for row in top..=last_row {
        let line = buf_line(ed.buffer(), row).unwrap_or_default();
        let span = block_row(&line, cols, tabstop, true);
        let spaces = span.startspaces + span.endspaces;
        if span.start == span.end && spaces == 0 {
            continue;
        }
        ed.mutate_edit(Edit::Replace {
            start: Position::new(row, span.start),
            end: Position::new(row, span.end),
            with: " ".repeat(spaces),
        });
    }
}
/// Replace each character cell in the block with `ch`. Ragged (`:h
/// v_b_$`) per row when `vim(ed).block_to_eol` is set.
pub fn block_replace<H: hjkl_engine::types::Host>(ed: &mut Editor<hjkl_buffer::View, H>, ch: char) {
    let (top, bot, cols) = block_rect(ed);
    let to_eol = vim(ed).block_to_eol;
    // `r` isn't an `Operator`, so record via its own dot-repeat variant.
    if !vim(ed).replaying {
        vim_mut(ed).last_change = Some(LastChange::VisualBlockReplace {
            ch,
            rows: bot - top + 1,
            cols: if to_eol {
                1
            } else {
                cols.right + 1 - cols.left
            },
            to_eol,
        });
    }
    block_replace_bounds(ed, ch, top, bot, cols);
}
/// Core of block `r`, vim's `op_replace` over `block_prep`: every display
/// cell of the block on each row becomes `ch`, so a tab inside it turns into
/// one `ch` per cell, and a tab cut by an edge keeps its outside cells as
/// spaces. A row that ends inside the block is replaced up to its end; one
/// that ends before it is left alone. Split out so dot-repeat can drive it
/// with a rectangle reconstructed at the cursor.
pub fn block_replace_bounds<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    ch: char,
    top: usize,
    bot: usize,
    cols: BlockCols,
) {
    ed.push_undo();
    ed.sync_buffer_content_from_textarea();
    use hjkl_buffer::{
        Edit,
        Position,
    };
    let tabstop = ed.settings().tabstop;
    let rope = hjkl_engine::types::Query::rope(ed.buffer());
    for r in top..=bot.min(rope.len_lines().saturating_sub(1)) {
        let line = rope_line_to_str(&rope, r);
        let span = block_row(&line, cols, tabstop, true);
        let end_vcol = hjkl_buffer::char_col_to_visual_col(&line, span.end, tabstop);
        let short = cols.right == usize::MAX || end_vcol <= cols.right;
        let cells = if short {
            end_vcol.saturating_sub(cols.left)
        } else {
            cols.right + 1 - cols.left
        };
        if span.start == span.end || cells == 0 {
            continue;
        }
        let mut with = " ".repeat(span.startspaces);
        with.extend(std::iter::repeat_n(ch, cells));
        if !short {
            with.push_str(&" ".repeat(span.endspaces));
        }
        ed.mutate_edit(Edit::Replace {
            start: Position::new(r, span.start),
            end: Position::new(r, span.end),
            with,
        });
    }
    vim_mut(ed).mode = Mode::Normal;
    let start =
        block_start_col(ed, top, cols).min(buf_line_chars(ed.buffer(), top).saturating_sub(1));
    ed.jump_cursor(top, start);
}
/// Replicate `inserted` text across block rows `(top + 1)..=bot` at `col`.
/// `pad` distinguishes vim's two block-edge behaviours (`:h v_b_I` vs `:h
/// v_b_A`): when `pad` is true, rows shorter than `col` are padded with
/// spaces first so the text still lands at `col` (`A`); when false, rows
/// shorter than `col` are skipped entirely — no padding, no insert on that
/// row (`I`). `to_eol` (`:h v_b_$`, `A` only) overrides `col` per row with
/// that row's own current EOL — always exactly reachable, so it never pads
/// or skips. Leaves the cursor untouched — callers position it afterward.
///
/// Shared by the live `I`/`A`/`c` finish path (`finish_insert_session`) and
/// their dot-repeat replays.
pub fn replicate_block_text<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    inserted: &str,
    top: usize,
    bot: usize,
    col: usize,
    pad: bool,
    to_eol: bool,
) {
    use hjkl_buffer::{
        Edit,
        Position,
    };
    // `col` is a character column on the top row; the other rows take the
    // same display column, which a tab before it puts at a different
    // character.
    let tabstop = ed.settings().tabstop;
    let top_line = buf_line(ed.buffer(), top).unwrap_or_default();
    let vcol = hjkl_buffer::char_col_to_visual_col(&top_line, col, tabstop);
    for r in (top + 1)..=bot {
        if !to_eol {
            let line = buf_line(ed.buffer(), r).unwrap_or_default();
            if let Some((tab, start, width)) = tab_cut_at(&line, vcol, tabstop) {
                ed.mutate_edit(Edit::Replace {
                    start: Position::new(r, tab),
                    end: Position::new(r, tab + 1),
                    with: " ".repeat(width),
                });
                ed.mutate_edit(Edit::InsertStr {
                    at: Position::new(r, tab + vcol - start),
                    text: inserted.to_string(),
                });
                continue;
            }
        }
        let line_len = buf_line_chars(ed.buffer(), r);
        let line = buf_line(ed.buffer(), r).unwrap_or_default();
        let row_col = if to_eol {
            line_len
        } else {
            match char_at_vcol(&line, vcol, tabstop) {
                Ok(c) => c,
                Err(short) => {
                    if !pad {
                        // vim `v_b_I`: row doesn't reach the block's left
                        // column — skip it, no padding, no insert.
                        continue;
                    }
                    ed.mutate_edit(Edit::InsertStr {
                        at: Position::new(r, line_len),
                        text: " ".repeat(short),
                    });
                    line_len + short
                }
            }
        };
        ed.mutate_edit(Edit::InsertStr {
            at: Position::new(r, row_col),
            text: inserted.to_string(),
        });
    }
}
/// Dot-repeat replay of a block `d` / case op / `c` (`:h v_.` for blocks).
/// Reconstructs a `rows` × `cols` rectangle with its TOP-LEFT corner at the
/// current cursor (restoring the `$`-ragged `to_eol` flag) and re-runs `op`.
/// `inserted` carries the retyped `c` text (`None` for `d` / case ops).
pub fn replay_block_visual_op<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    op: Operator,
    rows: usize,
    cols: usize,
    to_eol: bool,
    inserted: Option<String>,
    levels: usize,
) {
    let (top, left) = ed.cursor();
    let bot = replayed_block_bottom(ed, top, rows);
    if matches!(op, Operator::Delete | Operator::Change) && refuse_read_only_register(ed) {
        refused_operator(ed, op, (top, left), RangeKind::Exclusive);
        return;
    }
    // `d` / `c` yank the deleted rectangle into the unnamed register just
    // like the live block delete (`:h v_.` re-does the whole change,
    // register included) — verified against nvim (`.` after a block `d`
    // leaves the SECOND rectangle in `"`, not the first).
    let cols = block_cols_at(ed, top, left, cols, to_eol);
    let record_delete = |ed: &mut Editor<hjkl_buffer::View, H>| {
        let yank = block_yank(ed, top, bot, cols);
        if !yank.is_empty() {
            let block_width = block_register_width(&yank, cols);
            ed.record_yank_to_host(yank.clone());
            // The replay's register comes from the change being repeated —
            // `replay_last_change` puts it back in `pending_register` before
            // calling here, so this consumes it exactly like the live path.
            let target = vim_mut(ed).pending_register.take();
            ed.record_delete_block(yank, block_width, target);
        }
    };
    match op {
        Operator::Delete => {
            ed.push_undo();
            record_delete(ed);
            delete_block_contents(ed, top, bot, cols);
            let line_len = buf_line_chars(ed.buffer(), top);
            ed.jump_cursor(top, left.min(line_len.saturating_sub(1)));
        }
        Operator::Uppercase | Operator::Lowercase | Operator::ToggleCase | Operator::Rot13 => {
            ed.push_undo();
            transform_block_case(ed, op, top, bot, cols);
            ed.jump_cursor(top, left);
        }
        Operator::Indent => {
            ed.push_undo();
            indent_block(ed, top, bot, cols, levels);
        }
        Operator::Outdent => {
            ed.push_undo();
            outdent_block(ed, top, bot, cols, levels);
        }
        Operator::Change => {
            ed.push_undo();
            record_delete(ed);
            // As the live block `c`: the text goes where the block's left
            // edge falls on the top row, past any spaces a cut tab left.
            let top_line = buf_line(ed.buffer(), top).unwrap_or_default();
            let top_span = block_row(&top_line, cols, ed.settings().tabstop, true);
            let left = top_span.start + top_span.startspaces;
            delete_block_contents(ed, top, bot, cols);
            let text = inserted.unwrap_or_default();
            if text.is_empty() {
                ed.jump_cursor(top, left);
            } else {
                use hjkl_buffer::{
                    Edit,
                    Position,
                };
                // Top row directly, remaining rows via `replicate_block_text`
                // (skips rows too short to reach `left`, `:h v_b_c`).
                ed.mutate_edit(Edit::InsertStr {
                    at: Position::new(top, left),
                    text: text.clone(),
                });
                replicate_block_text(ed, &text, top, bot, left, false, false);
                let ins_chars = text.chars().count();
                let line_len = buf_line_chars(ed.buffer(), top);
                ed.jump_cursor(
                    top,
                    (left + ins_chars)
                        .saturating_sub(1)
                        .min(line_len.saturating_sub(1)),
                );
            }
        }
        _ => {}
    }
    vim_mut(ed).mode = Mode::Normal;
}
/// The last row of a block `.` rebuilds `rows` tall from `top`, clamped to
/// the buffer's last line as vim's redo clamps it: the empty row after a
/// trailing newline is not a line.
fn replayed_block_bottom<H: hjkl_engine::types::Host>(
    ed: &Editor<hjkl_buffer::View, H>,
    top: usize,
    rows: usize,
) -> usize {
    (top + rows.saturating_sub(1)).min(last_content_row(ed).max(top))
}
/// Dot-repeat replay of block `r{ch}` — reconstruct the rectangle at the
/// cursor and re-replace.
pub fn replay_block_replace<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    ch: char,
    rows: usize,
    cols: usize,
    to_eol: bool,
) {
    let (top, left) = ed.cursor();
    let bot = replayed_block_bottom(ed, top, rows);
    let cols = block_cols_at(ed, top, left, cols, to_eol);
    block_replace_bounds(ed, ch, top, bot, cols);
}
/// Dot-repeat replay of block `I` / `A` — re-insert `text` at the block's
/// left (`append == false`) or right (`append == true`) edge over a
/// rectangle reconstructed at the cursor. Ragged `A` (`to_eol`) appends at
/// each row's own EOL. Cursor lands on the block's LEFT edge, matching the
/// live finish path.
pub fn replay_block_insert<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    text: &str,
    rows: usize,
    cols: usize,
    to_eol: bool,
    append: bool,
) {
    use hjkl_buffer::{
        Edit,
        Position,
    };
    let (top, left) = ed.cursor();
    let bot = replayed_block_bottom(ed, top, rows);
    ed.push_undo();
    ed.sync_buffer_content_from_textarea();
    // `A` appends `cols` columns past the left edge (or each row's own EOL
    // when ragged); `I` inserts at the left edge.
    // `cols` is the block's display width: `A` appends at the display column
    // just past it, padding a short top row to reach it.
    let line_len = buf_line_chars(ed.buffer(), top);
    let top_col = if append {
        if to_eol {
            line_len
        } else {
            let line = buf_line(ed.buffer(), top).unwrap_or_default();
            let tabstop = ed.settings().tabstop;
            let target = hjkl_buffer::char_col_to_visual_col(&line, left, tabstop) + cols;
            match char_at_vcol(&line, target, tabstop) {
                Ok(c) => c,
                Err(short) => {
                    ed.mutate_edit(Edit::InsertStr {
                        at: Position::new(top, line_len),
                        text: " ".repeat(short),
                    });
                    line_len + short
                }
            }
        }
    } else {
        left
    };
    // Top row (cursor row) always reaches `top_col` — `left` for `I`, or a
    // just-padded column for `A`.
    ed.mutate_edit(Edit::InsertStr {
        at: Position::new(top, top_col),
        text: text.to_string(),
    });
    replicate_block_text(ed, text, top, bot, top_col, append, to_eol);
    ed.jump_cursor(top, left);
    vim_mut(ed).mode = Mode::Normal;
}
