//! Vim FSM: paste (`p` / `P` / `gp` / `gP` / `]p` / `[p`).

use hjkl_vim_types::{
    LastChange,
    Mode,
    RangeKind,
};

use super::*;
use crate::vim_state::{
    vim,
    vim_mut,
};
use hjkl_engine::Editor;
use hjkl_engine::buf_helpers::{
    buf_cursor_pos,
    buf_line,
    buf_line_chars,
    buf_row_count,
    buf_set_cursor_rc,
};

/// The rows of a linewise register's text, for pasting: whole lines, each
/// ending in `\n`, so only the last terminator goes. A blank first or last
/// line is content — `yap` over a blank-led paragraph pastes the blank line
/// too, which trimming every leading and trailing `\n` lost.
fn linewise_payload(text: &str) -> &str {
    text.strip_suffix('\n').unwrap_or(text)
}
/// `]p` / `[p` reindent: shift every line of `text` so the FIRST line's indent
/// matches `target_width` columns; later lines keep their relative offset.
pub fn reindent_block(text: &str, target_width: usize, settings: &hjkl_engine::Settings) -> String {
    let ts = settings.tabstop.max(1);
    let lines: Vec<&str> = text.split('\n').collect();
    let first_width = lines.first().map_or(0, |l| indent_width(l, ts));
    let delta = target_width as isize - first_width as isize;
    lines
        .iter()
        .map(|line| {
            let trimmed = line.trim_start_matches([' ', '\t']);
            if trimmed.is_empty() {
                // Preserve blank lines as truly empty (vim does not indent them).
                return String::new();
            }
            let old_w = indent_width(line, ts) as isize;
            let new_w = (old_w + delta).max(0) as usize;
            format!(
                "{}{}",
                build_indent(new_w, settings.expandtab, settings.tabstop),
                trimmed
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}
/// Upper bound on the bytes one `p` / `P` may insert, counting the `count`
/// prefix's multiplication. A count can request terabytes (`yy` then
/// `999999999p`), so a bound has to exist; what it must not do is refuse an
/// ordinary large yank.
///
/// Measured on the batched paste path (release, Linux; glibc and mimalloc
/// within noise of each other): peak RSS is linear in payload at ~3.1x
/// charwise, ~4.1x linewise and ~2.9x blockwise, and independent of document
/// size. At this value a paste costs ~208 MiB peak and ~73 ms charwise, an
/// order of magnitude under the 2 GiB ceiling the weekly cron fuzz job runs
/// with — under that ceiling the batched path only aborts past a 448 MiB
/// payload. It also matches `hjkl_fs::read::BODY`, so pasting is no longer
/// stricter than opening a file of the same size.
///
/// The 1 MiB this replaced was derived from the pre-batching implementation,
/// whose cost tracked iteration count rather than payload bytes.
pub const MAX_PASTE_BYTES: usize = 64 * 1024 * 1024;

/// Queue vim's own out-of-memory message for a paste that would exceed
/// [`MAX_PASTE_BYTES`]. `bytes` is what the user asked for, not the cap.
fn reject_oversized_paste<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    bytes: usize,
) {
    ed.push_error(format!("E342: Out of memory!  (allocating {bytes} bytes)"));
}
/// What a paste reads from `selector` (the unnamed register when none was
/// named): its text, whether it is linewise, whether it is blockwise, and
/// the block's width. A read-only register (`".`, `"/`) pastes its text
/// charwise, as vim does; empty text there means nothing to paste.
fn paste_source<H: hjkl_engine::types::Host>(
    ed: &Editor<hjkl_buffer::View, H>,
    selector: Option<char>,
) -> (String, bool, bool, usize) {
    if let Some(reg) = selector.filter(|&c| is_read_only_register(c)) {
        let text = read_only_register_text(ed, reg).unwrap_or_default();
        return (text, false, false, 0);
    }
    ed.with_registers(|regs| match selector.and_then(|c| regs.read(c)) {
        Some(slot) => (
            slot.text.clone(),
            slot.linewise,
            slot.blockwise,
            slot.block_width,
        ),
        // Read both fields from the unnamed slot rather than mixing the
        // slot's text with `vim.yank_linewise`. The cached vim flag is
        // per-editor, so a register imported from another editor (e.g.
        // cross-buffer yank/paste) carried the wrong linewise without
        // this — pasting a linewise yank inserted at the char cursor.
        None => (
            regs.unnamed.text.clone(),
            regs.unnamed.linewise,
            regs.unnamed.blockwise,
            regs.unnamed.block_width,
        ),
    })
}
/// Type the `".` register at the cursor: its keys when the insert deleted
/// something (backspaces, `<C-w>`, `<C-u>`, `<Del>` act again here, as vim's
/// keys do), its text otherwise.
pub fn type_last_insert<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    text: &str,
) {
    match vim(ed).last_insert_keys.clone() {
        Some(keys) => replay_insert_keys(ed, &keys),
        None => type_text(ed, text),
    }
}
/// `".p` / `".P`: vim pastes the last inserted text by typing it again, as
/// an `a` / `i` would, so the cursor ends on its last character even when
/// the text spans lines, where a charwise paste would leave it at the start,
/// and the text wraps at `'textwidth'` as typing does.
fn paste_as_typed<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    before: bool,
    text: &str,
    count: usize,
) {
    ed.push_undo();
    ed.sync_buffer_content_from_textarea();
    if !before {
        hjkl_engine::motions::move_right_to_end(ed.buffer_mut(), 1);
    }
    for _ in 0..count.max(1) {
        type_last_insert(ed, text);
    }
    if ed.cursor().1 > 0 {
        hjkl_engine::motions::move_left(ed.buffer_mut(), 1);
    }
    remember_cursor_column(ed);
}

fn read_paste_register<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
) -> (Option<char>, PasteRegister) {
    // Resolve the source register: `"reg` prefix (consumed) or the
    // unnamed register otherwise. Read text + linewise from the
    // selected slot rather than the global `vim.yank_linewise` so
    // pasting from `"0` after a delete still uses the yank's layout.
    let selector = vim_mut(ed).pending_register.take();
    // `"+p`/`"*p`: refresh the register slot from the live OS clipboard
    // before reading it below (audit-r2 fix 4) — otherwise this reads
    // whatever the internal slot last had from an in-editor `"+y`.
    sync_clipboard_register_for(ed, selector);
    let (text, linewise, blockwise, block_width) = paste_source(ed, selector);
    (
        selector,
        PasteRegister {
            text,
            linewise,
            blockwise,
            block_width,
        },
    )
}

fn within_paste_byte_budget<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    reg: &PasteRegister,
    count: usize,
) -> bool {
    // Bound requested source bytes before allocating or opening an undo entry.
    // A rejection here used to be indistinguishable from an empty register:
    // `do_paste` returned `false` and nothing downstream could tell the two
    // apart. It reports vim's own code for the case now, through the engine's
    // error queue (`apps/hjkl` drains it after each key). An arithmetic
    // overflow is reported as the budget it would have blown rather than as a
    // separate condition — the user's ask is the same size either way.
    let Some(requested_bytes) = reg.text.len().checked_mul(count) else {
        reject_oversized_paste(ed, reg.text.len().saturating_mul(count));
        return false;
    };
    if requested_bytes > MAX_PASTE_BYTES {
        reject_oversized_paste(ed, requested_bytes);
        return false;
    }
    if reg.blockwise {
        let Some(block_bytes) = reg
            .block_width
            .checked_mul(reg.text.split('\n').count())
            .and_then(|bytes| bytes.checked_mul(count))
        else {
            reject_oversized_paste(ed, usize::MAX);
            return false;
        };
        let Some(total_bytes) = requested_bytes.checked_add(block_bytes) else {
            reject_oversized_paste(ed, usize::MAX);
            return false;
        };
        if total_bytes > MAX_PASTE_BYTES {
            reject_oversized_paste(ed, total_bytes);
            return false;
        }
    }
    true
}

fn paste_linewise<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    before: bool,
    count: usize,
    reindent: bool,
    yank: &str,
) -> ((usize, usize), (usize, usize)) {
    use hjkl_buffer::{
        Edit,
        Position,
    };
    ed.sync_buffer_content_from_textarea();
    let row = buf_cursor_pos(ed.buffer()).row;
    let mut text = linewise_payload(yank).to_string();
    if reindent {
        let cur_line = buf_line(ed.buffer(), row).unwrap_or_default();
        let target_w = indent_width(&cur_line, ed.settings().tabstop.max(1));
        text = reindent_block(&text, target_w, ed.settings());
    }
    let (fold_start, fold_end) = expand_linewise_over_closed_folds(ed.buffer(), row, row);
    let payload = std::iter::repeat_n(text.as_str(), count)
        .collect::<Vec<_>>()
        .join("\n");
    let target_row = if before {
        ed.mutate_edit(Edit::InsertStr {
            at: Position::new(fold_start, 0),
            text: format!("{payload}\n"),
        });
        fold_start
    } else {
        let line_chars = buf_line_chars(ed.buffer(), fold_end);
        ed.mutate_edit(Edit::InsertStr {
            at: Position::new(fold_end, line_chars),
            text: format!("\n{payload}"),
        });
        fold_end + 1
    };
    buf_set_cursor_rc(ed.buffer_mut(), target_row, 0);
    hjkl_engine::motions::move_first_non_blank(ed.buffer_mut());
    // `split`, not `lines`: a payload ending in a blank line still has
    // that row.
    let payload_lines = payload.split('\n').count().max(1);
    let bot_row = target_row + payload_lines - 1;
    let bot_last_col = buf_line_chars(ed.buffer(), bot_row).saturating_sub(1);
    ((target_row, 0), (bot_row, bot_last_col))
}

fn paste_charwise<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    before: bool,
    count: usize,
    cursor_after: bool,
    yank: &str,
) -> ((usize, usize), (usize, usize)) {
    use hjkl_buffer::{
        Edit,
        Position,
    };
    ed.sync_buffer_content_from_textarea();
    // Charwise paste. `P` inserts at cursor (shifting cell
    // right); `p` inserts after cursor (advance one cell first,
    // clamped to the end of the line).
    let cursor = buf_cursor_pos(ed.buffer());
    let at = if before {
        cursor
    } else {
        let line_chars = buf_line_chars(ed.buffer(), cursor.row);
        Position::new(cursor.row, (cursor.col + 1).min(line_chars))
    };
    let repeated = yank.repeat(count);
    ed.mutate_edit(Edit::InsertStr { at, text: repeated });
    // Vim parks the cursor on the last char of the pasted text
    // (do_insert_str leaves it one past the end). `gp` instead
    // leaves the cursor just AFTER the pasted text, so skip the
    // step-back there.
    if !cursor_after && ed.cursor().1 > 0 {
        hjkl_engine::motions::move_left(ed.buffer_mut(), 1);
    }
    // Charwise: `[` = insert start, `]` = last pasted char.
    let lo = (at.row, at.col);
    let hi = if cursor_after {
        let c = ed.cursor();
        (c.0, c.1.saturating_sub(1))
    } else {
        ed.cursor()
    };
    // Text that spans lines leaves the cursor on its first character
    // instead (vim's `do_put`), for `p` / `P` but not `gp` / `gP`.
    if !cursor_after && yank.contains('\n') {
        buf_set_cursor_rc(ed.buffer_mut(), at.row, at.col);
    }
    (lo, hi)
}

fn place_paste_cursor<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    cursor_after: bool,
    linewise: bool,
    bot_row: usize,
    original_row_for_linewise_after: Option<usize>,
) {
    // `gp` / `gP` linewise: cursor lands on the line just AFTER the pasted
    // block (the `]` mark's row + 1), at column 0, clamped to the last row.
    if cursor_after && linewise {
        let last_row = buf_row_count(ed.buffer()).saturating_sub(1);
        let target = (bot_row + 1).min(last_row);
        buf_set_cursor_rc(ed.buffer_mut(), target, 0);
    } else if let Some(orig_row) = original_row_for_linewise_after {
        // Linewise `p` (after) with count: cursor lands on the FIRST pasted
        // line (original_row + 1) — vim parity. The per-iteration loop
        // moves cursor to each paste's target_row, so without this reset
        // `5p` would land at original_row + 5 instead of original_row + 1.
        let first_target = orig_row.saturating_add(1);
        buf_set_cursor_rc(ed.buffer_mut(), first_target, 0);
        hjkl_engine::motions::move_first_non_blank(ed.buffer_mut());
    }
    // Any paste re-anchors the sticky column to the new cursor position.
    remember_cursor_column(ed);
}

pub fn do_paste<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    before: bool,
    count: usize,
    cursor_after: bool,
    reindent: bool,
) -> bool {
    let (selector, reg) = read_paste_register(ed);
    // Vim `:h '[` / `:h ']`: after paste `[` = first inserted char of
    // the final paste, `]` = last inserted char of the final paste.
    // We track (lo, hi) across iterations; the last value wins.
    // Capture the cursor row before any paste iterations. Vim's
    // linewise `[count]p` lands the cursor on the FIRST pasted line
    // (original_row + 1), not on the last iteration's paste row.
    // Without this snapshot the per-iteration cursor advancement leaves
    // the cursor at `original_row + count` instead.
    let original_row_for_linewise_after = if reg.linewise && !before {
        // Fold-aware: `p` on a closed fold pastes after the fold, so the first
        // pasted line is `fold_end + 1`, not `cursor_row + 1`.
        let r = buf_cursor_pos(ed.buffer()).row;
        let (_, fold_end) = expand_linewise_over_closed_folds(ed.buffer(), r, r);
        Some(fold_end)
    } else {
        None
    };
    // `".` is typed again rather than put: its keys when the insert deleted
    // something (its net text can then be empty), its text otherwise.
    if selector == Some('.') && (vim(ed).last_insert_keys.is_some() || !reg.text.is_empty()) {
        paste_as_typed(ed, before, &reg.text, count.min(MAX_COUNT));
        return true;
    }
    // Empty register: nothing to paste on any iteration — bail before the
    // loop instead of `continue`-spinning through a huge count prefix.
    if reg.text.is_empty() {
        return false;
    }
    if !within_paste_byte_budget(ed, &reg, count) {
        return false;
    }
    ed.push_undo();
    // Blockwise register (`<C-v>` yank/delete): re-insert the row segments
    // as columns at the cursor. Handles its own cursor / marks / sticky
    // column, so return before the charwise/linewise loop below.
    if reg.blockwise {
        do_block_paste(ed, before, count, reg.block_width, &reg.text);
        return true;
    }
    // Charwise pastes insert the register text repeated `count` times as a
    // single block. Linewise pastes likewise construct one multi-line edit:
    // applying a separate edit per copy magnifies undo and allocation costs.
    let paste_mark = if reg.linewise {
        paste_linewise(ed, before, count, reindent, &reg.text)
    } else {
        paste_charwise(ed, before, count, cursor_after, &reg.text)
    };
    ed.set_mark('[', paste_mark.0);
    ed.set_mark(']', paste_mark.1);
    place_paste_cursor(
        ed,
        cursor_after,
        reg.linewise,
        paste_mark.1.0,
        original_row_for_linewise_after,
    );
    true
}
/// Blockwise paste (`p`/`P` with a visual-block register). Re-inserts the
/// register's row segments as COLUMNS at the cursor — vim's true
/// block-paste geometry — rather than spilling each segment onto its own
/// new line. `count` repeats each segment horizontally.
///
/// Geometry (verified against nvim v0.12.4):
/// - `p` inserts starting at the column AFTER the cursor, `P` AT the
///   cursor column; segment row `i` lands on buffer row `cursor.row + i`.
/// - Rows past the buffer end are created; a target row shorter than the
///   insert column is padded with spaces up to it.
/// - Each segment is padded with trailing spaces to the register's block
///   `width` and then repeated `count` times — but ONLY when there is text
///   after the insert column on that row; at end-of-line no trailing
///   padding is added (matches nvim).
/// - The cursor lands on the top-left cell of the pasted block.
///
/// The caller (`do_paste`) has already pushed the undo checkpoint.
fn do_block_paste<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    before: bool,
    count: usize,
    width: usize,
    yank: &str,
) {
    use hjkl_buffer::{
        Edit,
        Position,
    };
    ed.sync_buffer_content_from_textarea();
    let cursor = buf_cursor_pos(ed.buffer());
    let start_row = cursor.row;
    // Insert column (char index). `P` inserts at the cursor; `p` after it.
    // On an empty line `p` has no char to sit after, so it inserts at col 0.
    let cur_len = buf_line_chars(ed.buffer(), start_row);
    let insert_col = if before {
        cursor.col
    } else if cur_len == 0 {
        0
    } else {
        cursor.col + 1
    };
    let segments: Vec<&str> = yank.split('\n').collect();
    // `Edit::InsertBlock` splices into rows that already exist and skips any
    // row past the end of the rope, so the rows a block paste extends the
    // buffer by have to be opened first. One `InsertStr` of the bare line
    // breaks does that; both edits sit inside the single undo entry
    // `do_paste` already pushed, so the paste stays one undo step.
    let last_row = start_row + segments.len().saturating_sub(1);
    let raw_rows = buf_row_count(ed.buffer());
    // ropey reports a phantom trailing empty line whenever the buffer ends in
    // a newline. That line is the terminator, not a row a block may be pasted
    // into: splicing a segment there consumes the final newline and the buffer
    // silently stops ending in one. Anchor the new rows on the last row of
    // real content instead, which leaves the terminator past them.
    let trailing_nl = raw_rows > 1 && buf_line_chars(ed.buffer(), raw_rows - 1) == 0;
    let content_rows = if trailing_nl { raw_rows - 1 } else { raw_rows };
    if last_row >= content_rows {
        let anchor = content_rows.saturating_sub(1);
        let at = Position::new(anchor, buf_line_chars(ed.buffer(), anchor));
        ed.mutate_edit(Edit::InsertStr {
            at,
            text: "\n".repeat(last_row + 1 - content_rows),
        });
    }
    // Every row takes the block at the display column it starts at on the
    // first row, which a tab puts at a different character; a row short of
    // it is padded with spaces first.
    let tabstop = ed.settings().tabstop;
    let start_line = buf_line(ed.buffer(), start_row).unwrap_or_default();
    let vcol = hjkl_buffer::char_col_to_visual_col(&start_line, insert_col, tabstop);
    for (i, seg) in segments.iter().enumerate() {
        let row = start_row + i;
        let line = buf_line(ed.buffer(), row).unwrap_or_default();
        let (col, pad) = match crate::vim::char_at_vcol(&line, vcol, tabstop) {
            Ok(c) => (c, 0),
            Err(short) => (line.chars().count(), short),
        };
        // Pad the segment to the block width only when it is followed by
        // text on this row — at EOL vim adds no trailing spaces.
        let seg_width = hjkl_buffer::char_col_to_visual_col(seg, usize::MAX, tabstop);
        let mut chunk = seg.to_string();
        if col < line.chars().count() && seg_width < width {
            chunk.push_str(&" ".repeat(width - seg_width));
        }
        let text = " ".repeat(pad) + &chunk.repeat(count);
        if !text.is_empty() {
            ed.mutate_edit(Edit::InsertStr {
                at: Position::new(row, col),
                text,
            });
        }
    }
    // Cursor lands on the top-left cell of the pasted block, on the row.
    let row_len = buf_line_chars(ed.buffer(), start_row);
    ed.jump_cursor(start_row, insert_col.min(row_len.saturating_sub(1)));
    // `[` / `]` span the pasted block's top-left .. bottom-left column.
    let bot_row = start_row + segments.len().saturating_sub(1);
    ed.set_mark('[', (start_row, insert_col));
    ed.set_mark(']', (bot_row, insert_col));
    remember_cursor_column(ed);
}
struct PasteRegister {
    text: String,
    linewise: bool,
    blockwise: bool,
    block_width: usize,
}

fn read_visual_paste_register<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
) -> PasteRegister {
    // Resolve the source register (selector or unnamed) BEFORE the delete
    // overwrites the unnamed register with the cut selection.
    let selector = vim_mut(ed).pending_register.take();
    // `"+p`/`"*p` in visual mode: same live-clipboard refresh as normal-mode
    // paste (audit-r2 fix 4).
    sync_clipboard_register_for(ed, selector);
    let (text, linewise, blockwise, block_width) = paste_source(ed, selector);
    PasteRegister {
        text,
        linewise,
        blockwise,
        block_width,
    }
}

fn visual_paste_linewise<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    reg_text: &str,
) {
    use hjkl_buffer::{
        Edit,
        Position,
    };
    let cursor_row = buf_cursor_pos(ed.buffer()).row;
    let top = cursor_row.min(vim(ed).visual_line_anchor);
    let bot = cursor_row.max(vim(ed).visual_line_anchor);
    // Measured before the cut, while the rows are still there. A
    // trailing newline shows as an empty row past the last content
    // row.
    let deleted_through_last = bot >= last_content_row(ed);
    let ends_in_newline = buf_row_count(ed.buffer()) > last_content_row(ed) + 1;
    // Delete the selected lines into the unnamed register.
    cut_vim_range(ed, (top, 0), (bot, 0), RangeKind::Linewise);
    // Insert the register as fresh line(s) where the selection was.
    let text = linewise_payload(reg_text).to_string();
    let line_count = buf_row_count(ed.buffer());
    if reg_text.is_empty() {
        // Nothing to put back: vim's `Vp` with an empty register is
        // `Vd`, and lands the cursor the same way.
        land_after_linewise_delete(ed, top, deleted_through_last);
    } else if top == 0 && deleted_through_last {
        // The selection was the whole buffer, which the cut left as one
        // empty row: the register replaces that row instead of going in
        // above it, and the buffer keeps whether it ended in a newline.
        let newline = if ends_in_newline { "\n" } else { "" };
        ed.mutate_edit(Edit::InsertStr {
            at: Position::new(0, 0),
            text: format!("{text}{newline}"),
        });
        buf_set_cursor_rc(ed.buffer_mut(), 0, 0);
    } else if top >= line_count {
        // Selection reached the end of the buffer: append below the
        // (new) last line.
        let last = line_count.saturating_sub(1);
        let lc = buf_line_chars(ed.buffer(), last);
        ed.mutate_edit(Edit::InsertStr {
            at: Position::new(last, lc),
            text: format!("\n{text}"),
        });
        buf_set_cursor_rc(ed.buffer_mut(), last + 1, 0);
    } else {
        ed.mutate_edit(Edit::InsertStr {
            at: Position::new(top, 0),
            text: format!("{text}\n"),
        });
        buf_set_cursor_rc(ed.buffer_mut(), top, 0);
    }
    hjkl_engine::motions::move_first_non_blank(ed.buffer_mut());
}

fn visual_paste_charwise<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    reg_text: &str,
    reg_linewise: bool,
) {
    use hjkl_buffer::{
        Edit,
        Position,
    };
    let anchor = vim(ed).visual_anchor;
    let cursor = ed.cursor();
    let (top, bot) = order(anchor, cursor);
    // Delete the selection into the unnamed register. A selection
    // ending on a line's NUL takes the line break with it.
    let (from, to, kind) = charwise_visual_range(ed, top, bot);
    cut_vim_range(ed, from, to, kind);
    // Insert the register text where the selection started.
    if reg_linewise {
        // Linewise register into a charwise hole: vim splits the line
        // where the selection was and puts the register's lines
        // between the two halves.
        let text = linewise_payload(reg_text).to_string();
        ed.mutate_edit(Edit::InsertStr {
            at: Position::new(top.0, top.1),
            text: format!("\n{text}\n"),
        });
        buf_set_cursor_rc(ed.buffer_mut(), top.0 + 1, 0);
        hjkl_engine::motions::move_first_non_blank(ed.buffer_mut());
    } else {
        ed.mutate_edit(Edit::InsertStr {
            at: Position::new(top.0, top.1),
            text: reg_text.to_owned(),
        });
        // Park the cursor on the last char of the inserted text. An
        // empty register inserts nothing, and a selection cut through
        // the end of the line leaves that column past the new end.
        let inserted_len = reg_text.chars().count();
        let last_col = top.1 + inserted_len.saturating_sub(1);
        buf_set_cursor_rc(ed.buffer_mut(), top.0, last_col);
        clamp_cursor_to_normal_mode(ed);
    }
}

/// Delete the active visual-block selection (swapping it into the unnamed
/// register for `p`) and put `reg` at the vacated rectangle.
fn visual_paste_block<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    before: bool,
    reg: &PasteRegister,
) {
    let (top, bot, cols) = block_rect(ed);
    let left = block_start_col(ed, top, cols);
    // Snapshot the rectangle for the `p` swap register.
    let deleted = block_yank(ed, top, bot, cols);
    let del_width = block_register_width(&deleted, cols);
    delete_block_contents(ed, top, bot, cols);
    // `p` swaps the deleted block into the unnamed register (blockwise);
    // `P` preserves the source register (restored by `visual_paste` via
    // `saved_unnamed`).
    if !before && !deleted.is_empty() {
        ed.record_yank_to_host(deleted.clone());
        ed.record_delete_block(deleted, del_width, None);
    }
    put_register_over_block(ed, top, bot, left, reg);
}

/// Put `reg` into the rectangle just vacated by a visual-block cut
/// (`top..=bot` starting at `left`), choosing placement by register kind.
///
/// Verified against nvim v0.12.4 — each register type places differently:
/// - blockwise reg → re-inserted as columns at the block's top-left,
///   exactly like a normal-mode block paste.
/// - linewise reg  → opened as fresh line(s) BELOW the block's bottom row
///   (not inline).
/// - single-line charwise reg → replicated at the block's LEFT column on
///   EVERY row of the (now-deleted) block.
/// - multi-line charwise reg → a plain inline charwise paste at the
///   block's top-left (cursor parks at the paste start).
fn put_register_over_block<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    top: usize,
    bot: usize,
    left: usize,
    reg: &PasteRegister,
) {
    use hjkl_buffer::{
        Edit,
        Position,
    };
    if reg.blockwise {
        ed.jump_cursor(top, left);
        // `before = true` makes `do_block_paste` insert AT `left`
        // (the block's now-vacated left column) rather than after it.
        do_block_paste(ed, true, 1, reg.block_width, &reg.text);
    } else if reg.linewise {
        let text = linewise_payload(&reg.text).to_string();
        let lc = buf_line_chars(ed.buffer(), bot);
        ed.mutate_edit(Edit::InsertStr {
            at: Position::new(bot, lc),
            text: format!("\n{text}"),
        });
        buf_set_cursor_rc(ed.buffer_mut(), bot + 1, 0);
        hjkl_engine::motions::move_first_non_blank(ed.buffer_mut());
    } else if reg.text.contains('\n') {
        ed.mutate_edit(Edit::InsertStr {
            at: Position::new(top, left),
            text: reg.text.clone(),
        });
        buf_set_cursor_rc(ed.buffer_mut(), top, left);
    } else {
        // Single-line charwise: replicate at the left column on every
        // block row. Rows shorter than `left` are SKIPPED (no
        // padding) — verified against nvim v0.12.4: pasting "d" over
        // a col-3 block whose middle row is only 2 chars leaves that
        // short row untouched.
        for r in top..=bot {
            let line_len = buf_line_chars(ed.buffer(), r);
            if left > line_len {
                continue;
            }
            ed.mutate_edit(Edit::InsertStr {
                at: Position::new(r, left),
                text: reg.text.clone(),
            });
        }
        let last_col = left + reg.text.chars().count().saturating_sub(1);
        buf_set_cursor_rc(ed.buffer_mut(), top, last_col);
    }
}

/// Visual-mode `p` / `P` — replace the active selection with the register.
/// With `p` the deleted selection lands in the unnamed register (vim's swap);
/// with `P` (`before = true`) the source register is preserved so it can be
/// pasted over multiple selections in turn.
pub fn visual_paste<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    before: bool,
) {
    ed.sync_buffer_content_from_textarea();

    let reg = read_visual_paste_register(ed);
    // For `P`, snapshot the unnamed register so we can restore it afterwards.
    let saved_unnamed = before.then(|| ed.with_registers(|regs| regs.unnamed.clone()));

    let mode = vim(ed).mode;
    // The undo step saves the selection's start, as for the Visual
    // operators (`u` returns there); the arms below still read the selection
    // from the cursor, so it goes back afterwards.
    let cursor = ed.cursor();
    let start = visual_op_start(ed);
    buf_set_cursor_rc(ed.buffer_mut(), start.0, start.1);
    ed.push_undo();
    buf_set_cursor_rc(ed.buffer_mut(), cursor.0, cursor.1);

    match mode {
        Mode::VisualLine => visual_paste_linewise(ed, &reg.text),
        Mode::Visual => visual_paste_charwise(ed, &reg.text, reg.linewise),
        Mode::VisualBlock => visual_paste_block(ed, before, &reg),
        Mode::Normal | Mode::Insert => {}
    }

    // `P` preserves the source register; restore the snapshot.
    if let Some(slot) = saved_unnamed {
        ed.with_registers_mut(|regs| regs.unnamed = slot);
    }
    vim_mut(ed).mode = Mode::Normal;
    remember_cursor_column(ed);
}
/// `p` — paste the unnamed register (or `"reg` register) after the cursor.
/// Linewise yanks open a new line below; charwise pastes inline.
/// Records `LastChange::Paste` for dot-repeat.
pub fn paste_after_bridge<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    count: usize,
) {
    paste_bridge(ed, false, count, false, false);
}
/// `P` — paste the unnamed register (or `"reg` register) before the cursor.
/// Linewise yanks open a new line above; charwise pastes inline.
/// Records `LastChange::Paste` for dot-repeat.
pub fn paste_before_bridge<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    count: usize,
) {
    paste_bridge(ed, true, count, false, false);
}
/// Shared paste entry for `p`/`P`, `gp`/`gP` (`cursor_after`), and
/// `]p`/`[p` (`reindent`). Records `LastChange::Paste` for dot-repeat.
pub fn paste_bridge<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    before: bool,
    count: usize,
    cursor_after: bool,
    reindent: bool,
) {
    let count = count.clamp(1, MAX_COUNT);
    // Peeked before `do_paste` consumes it, so `"ap` then `.` pastes register
    // `a` again rather than falling back to the unnamed one.
    let register = vim(ed).pending_register;
    if do_paste(ed, before, count, cursor_after, reindent) && !vim(ed).replaying {
        vim_mut(ed).last_change = Some(LastChange::Paste {
            before,
            count,
            cursor_after,
            reindent,
            register,
        });
    }
}
