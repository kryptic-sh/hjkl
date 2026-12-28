//! Vertical and screen-line cursor motions.

use hjkl_buffer::{
    Position,
    Wrap,
    cursor_visual_col,
    visual_col_to_char_col,
    wrap,
};

use crate::types::{
    Cursor,
    FoldProvider,
    Query,
};

use super::horizontal::move_first_non_blank;
use super::{
    closed_fold_at,
    content_row_count,
    last_col,
    read_cursor,
    read_line,
    write_cursor,
};

/// Pick a target column inside the screen segment `[start, end)` for
/// a `gj` / `gk` step that wants `visual_col` cells from the segment
/// start. Clamps to the segment's last position and to the line's
/// last char so the cursor never lands past the line end.
fn clamp_to_segment(start: usize, end: usize, visual_col: usize, line: &str) -> usize {
    let line_max = last_col(line);
    let seg_max = if end > start { end - 1 } else { start };
    let want = start.saturating_add(visual_col);
    want.min(seg_max).min(line_max).max(start.min(line_max))
}

/// `+` / `<CR>` — first non-blank of the next line (`count` lines down).
/// Linewise motion. As vim's `cursor_down`, it fails only on the last line:
/// a count past the end stops on the last line.
pub fn move_first_non_blank_next_line<B: Cursor + Query>(buf: &mut B, count: usize) {
    let cursor = read_cursor(buf);
    let last = content_row_count(buf).saturating_sub(1);
    if cursor.row >= last {
        return;
    }
    let desired = cursor.row.saturating_add(count.max(1)).min(last);
    write_cursor(buf, Position::new(desired, 0));
    move_first_non_blank(buf);
}

/// `-` — first non-blank of the previous line (`count` lines up).
/// Linewise motion. As vim's `cursor_up`, it fails only on the first line:
/// a count past the top stops on the first line.
pub fn move_first_non_blank_prev_line<B: Cursor + Query>(buf: &mut B, count: usize) {
    let cursor = read_cursor(buf);
    if cursor.row == 0 {
        return;
    }
    let desired = cursor.row.saturating_sub(count.max(1));
    write_cursor(buf, Position::new(desired, 0));
    move_first_non_blank(buf);
}

/// `_` — first non-blank of the current line, or `count-1` lines down.
/// Vim's `_` jumps to first-non-blank of `count-1` lines below (count=1 = current).
/// Linewise motion.
pub fn move_first_non_blank_line<B: Cursor + Query>(buf: &mut B, count: usize) {
    let cursor = read_cursor(buf);
    let last = content_row_count(buf).saturating_sub(1);
    let offset = count.max(1).saturating_sub(1);
    // vim's `nv_lineop` moves with `cursor_down`, which fails only on the
    // last line; short of it, a count past the end stops on the last line.
    if offset > 0 && cursor.row >= last {
        return;
    }
    let desired = (cursor.row + offset).min(last);
    write_cursor(buf, Position::new(desired, 0));
    move_first_non_blank(buf);
}

/// `k` — `count` rows up. `sticky_col` is read + written by the
/// caller (`Editor::sticky_col` per 0.0.28); pass `&mut None` if
/// the row's current column should bootstrap the sticky value.
/// `folds` drives fold-aware row stepping so closed folds count as
/// one visual line. `tabstop` drives display-column ↔ char-index
/// conversion so `j`/`k` preserve the virtual column across tabs.
pub fn move_up<B: Cursor + Query>(
    buf: &mut B,
    folds: &dyn FoldProvider,
    count: usize,
    sticky_col: &mut Option<usize>,
    tabstop: usize,
) {
    move_vertical(buf, folds, -(count.max(1) as isize), sticky_col, tabstop);
}

/// `j` — `count` rows down. See [`move_up`] for sticky / fold ownership.
pub fn move_down<B: Cursor + Query>(
    buf: &mut B,
    folds: &dyn FoldProvider,
    count: usize,
    sticky_col: &mut Option<usize>,
    tabstop: usize,
) {
    move_vertical(buf, folds, count.max(1) as isize, sticky_col, tabstop);
}

/// `gk` — `count` visual rows up. With `Wrap::None` (or before
/// the host has published `text_width`), falls back to `move_up`
/// so existing tests + non-wrap callers behave unchanged. Under
/// wrap, walks one screen segment at a time, crossing into the
/// previous doc row only after exhausting the current row's
/// segments. `sticky_col` ownership matches [`move_up`].
///
/// 0.0.34 (Patch C-δ.1): viewport now lives on the engine `Host`;
/// callers pass `host.viewport()`.
pub fn move_screen_up<B: Cursor + Query>(
    buf: &mut B,
    folds: &dyn FoldProvider,
    viewport: &hjkl_buffer::Viewport,
    count: usize,
    sticky_col: &mut Option<usize>,
    tabstop: usize,
) {
    move_screen_vertical(
        buf,
        folds,
        viewport,
        -(count.max(1) as isize),
        sticky_col,
        tabstop,
    );
}

/// `gj` — `count` visual rows down. See [`move_screen_up`].
pub fn move_screen_down<B: Cursor + Query>(
    buf: &mut B,
    folds: &dyn FoldProvider,
    viewport: &hjkl_buffer::Viewport,
    count: usize,
    sticky_col: &mut Option<usize>,
    tabstop: usize,
) {
    move_screen_vertical(
        buf,
        folds,
        viewport,
        count.max(1) as isize,
        sticky_col,
        tabstop,
    );
}

/// `gg` — first row, first non-blank.
pub fn move_top<B: Cursor + Query>(buf: &mut B) {
    write_cursor(buf, Position::new(0, 0));
    move_first_non_blank(buf);
}

/// `G` — last row (or `count - 1` when `count > 0`), first non-blank.
/// `count = 0` (the unprefixed form) jumps to the buffer's bottom.
///
/// Vim treats a trailing `\n` as a line terminator rather than a
/// separator, so `"foo\nbar\nbaz\n"` is a 3-line file. The engine
/// stores it as `["foo", "bar", "baz", ""]` (4 rows). For bare `G` we
/// skip the trailing empty row so the cursor lands on the last
/// content-bearing line, matching vim's behaviour.
pub fn move_bottom<B: Cursor + Query>(buf: &mut B, count: usize) {
    // Compute the last *content* row: skip a single trailing empty row
    // produced by a trailing `\n`. Applies to both the bare-G case
    // (count == 0) and the counted case (`100G`) so they stay in sync.
    // Pre-0.5.8, counted `G` used `(count-1).min(raw_last)` without the
    // clamp, landing on the phantom row after a trailing newline.
    let last_content = content_row_count(buf).saturating_sub(1);
    let target = if count == 0 {
        last_content
    } else {
        (count - 1).min(last_content)
    };
    write_cursor(buf, Position::new(target, 0));
    move_first_non_blank(buf);
}

fn move_screen_vertical<B: Cursor + Query>(
    buf: &mut B,
    folds: &dyn FoldProvider,
    viewport: &hjkl_buffer::Viewport,
    delta: isize,
    sticky_col: &mut Option<usize>,
    tabstop: usize,
) {
    if matches!(viewport.wrap, Wrap::None) || viewport.text_width == 0 {
        move_vertical(buf, folds, delta, sticky_col, tabstop);
        return;
    }
    // Preserve curswant across visual vertical motions through shorter
    // or empty segments — matching move_vertical / vim semantics.
    let cursor = read_cursor(buf);
    // sticky_col stores a display column; bootstrap from the cursor's CHAR
    // column converted to display columns (mirrors `move_vertical` below) so
    // the first wrap-aware vertical step from a never-moved cursor stores the
    // visual column, not the raw char column.
    let want = if let Some(col) = *sticky_col {
        col
    } else {
        let cursor_line = read_line(buf, cursor.row);
        cursor_visual_col(&cursor_line, cursor.col, tabstop)
    };
    *sticky_col = Some(want);
    // vim's `nv_screengo` takes a step down from the last line of a closed
    // fold and a step up from its first, so `gj` on a fold that ends the
    // buffer still moves onto its last line, and `gk` from a hidden row
    // lands above the fold rather than on it.
    let down = delta > 0;
    let mut cursor = cursor;
    if let Some((first, last)) = closed_fold_at(folds, content_row_count(buf), cursor.row) {
        let row = if down { last } else { first };
        if row != cursor.row {
            let col = cursor.col.min(last_col(&read_line(buf, row)));
            cursor = Position::new(row, col);
            write_cursor(buf, cursor);
        }
    }
    // The current row's wrap layout is computed ONCE here and threaded
    // through `step_screen`; it is only recomputed when a step crosses
    // into a different document row (the cross-row branches below). The
    // old code re-read and re-wrapped the current line on EVERY step, so
    // walking down a 10-segment wrapped line recomputed the same layout
    // ten times per keystroke.
    let mut line = read_line(buf, cursor.row);
    let mut segs = wrap::wrap_segments(&line, viewport.text_width, viewport.wrap);
    let seg_idx = wrap::segment_for_col(&segs, cursor.col);
    let visual_col = cursor.col.saturating_sub(segs[seg_idx].0);
    for _ in 0..delta.unsigned_abs() {
        if !step_screen(buf, folds, viewport, down, visual_col, &mut line, &mut segs) {
            break;
        }
    }
    // sticky_col preserved as Some(want) — no overwrite here
}

/// One visual-row step under wrap. Returns false when stepping
/// would leave the buffer (top of buffer for `down=false`,
/// bottom for `down=true`).
///
/// `line`/`segs` are the CURRENT row's content and wrap layout,
/// threaded from the caller (or from a previous cross-row step) so the
/// wrap is not recomputed per step. The cross-row branches replace them
/// with the next/prev row's layout exactly once.
fn step_screen<B: Cursor + Query>(
    buf: &mut B,
    folds: &dyn FoldProvider,
    viewport: &hjkl_buffer::Viewport,
    down: bool,
    visual_col: usize,
    line: &mut String,
    segs: &mut Vec<(usize, usize)>,
) -> bool {
    let cursor = read_cursor(buf);
    let seg_idx = wrap::segment_for_col(segs, cursor.col);
    let row_count = content_row_count(buf);
    if down {
        if seg_idx + 1 < segs.len() {
            let (s, e) = segs[seg_idx + 1];
            let target = clamp_to_segment(s, e, visual_col, line);
            write_cursor(buf, Position::new(cursor.row, target));
            return true;
        }
        let Some(next_row) = folds.next_visible_row(cursor.row, row_count) else {
            return false;
        };
        *line = read_line(buf, next_row);
        *segs = wrap::wrap_segments(line, viewport.text_width, viewport.wrap);
        let (s, e) = segs[0];
        let target = clamp_to_segment(s, e, visual_col, line);
        write_cursor(buf, Position::new(next_row, target));
        true
    } else {
        if seg_idx > 0 {
            let (s, e) = segs[seg_idx - 1];
            let target = clamp_to_segment(s, e, visual_col, line);
            write_cursor(buf, Position::new(cursor.row, target));
            return true;
        }
        let Some(prev_row) = folds.prev_visible_row(cursor.row) else {
            return false;
        };
        *line = read_line(buf, prev_row);
        *segs = wrap::wrap_segments(line, viewport.text_width, viewport.wrap);
        let (s, e) = *segs.last().unwrap_or(&(0, 0));
        let target = clamp_to_segment(s, e, visual_col, line);
        write_cursor(buf, Position::new(prev_row, target));
        true
    }
}

fn move_vertical<B: Cursor + Query>(
    buf: &mut B,
    folds: &dyn FoldProvider,
    delta: isize,
    sticky_col: &mut Option<usize>,
    tabstop: usize,
) {
    let cursor = read_cursor(buf);
    // sticky_col now stores a display column (vim's curswant).
    // Bootstrap from the current cursor position converted to display
    // columns so the first `j`/`k` after a horizontal move preserves the
    // visual column.
    let want = if let Some(col) = *sticky_col {
        col
    } else {
        let cursor_line = read_line(buf, cursor.row);
        cursor_visual_col(&cursor_line, cursor.col, tabstop)
    };
    *sticky_col = Some(want);
    // Walk one visible row at a time so closed folds count as one
    // visual line. Stops at top/bottom of buffer.
    let mut target_row = cursor.row;
    let row_count = content_row_count(buf);
    if delta < 0 {
        // vim's `cursor_up` starts from the first line of the cursor's closed
        // fold, so from a hidden row inside one `k` lands above the fold.
        if folds.is_row_hidden(target_row)
            && let Some(first) = folds.prev_visible_row(target_row)
        {
            target_row = first;
        }
        for _ in 0..(-delta) as usize {
            match folds.prev_visible_row(target_row) {
                Some(r) => target_row = r,
                None => break,
            }
        }
    } else {
        for _ in 0..delta as usize {
            match folds.next_visible_row(target_row, row_count) {
                Some(r) => target_row = r,
                None => break,
            }
        }
    }
    // A `j` / `k` that cannot move fails in vim and leaves the cursor where it
    // was, even when the curswant names another column.
    if target_row == cursor.row {
        return;
    }
    // Convert the display column back to a char index on the target line.
    // On a line with tabs, display col 8 might map to char index 5, etc.
    let line = read_line(buf, target_row);
    let char_col = visual_col_to_char_col(&line, want, tabstop);
    let max_col = last_col(&line);
    let target_col = char_col.min(max_col);
    write_cursor(buf, Position::new(target_row, target_col));
}

#[cfg(test)]
mod tests {
    use hjkl_buffer::{
        Position,
        View,
        Wrap,
    };

    use super::super::move_right_in_line;
    use super::super::tests::{
        at,
        folds,
    };
    use super::*;

    #[test]
    fn move_down_preserves_sticky_col_across_short_row() {
        let mut b = View::from_str("hello world\nhi\nlong line again");
        move_right_in_line(&mut b, 7);
        assert_eq!(at(&b), Position::new(0, 7));
        let mut sticky = None;
        {
            let f = folds(&b);
            move_down(&mut b, &f, 1, &mut sticky, 4);
        }
        assert_eq!(at(&b).row, 1);
        // Short row clamps to col 1 (last char of "hi").
        assert_eq!(at(&b).col, 1);
        {
            let f = folds(&b);
            move_down(&mut b, &f, 1, &mut sticky, 4);
        }
        // Sticky col 7 restored on the longer row.
        assert_eq!(at(&b), Position::new(2, 7));
    }

    #[test]
    fn move_down_preserves_sticky_col_across_empty_row() {
        let mut b = View::from_str("hello world\n\nlong line again");
        // position cursor at col 7
        move_right_in_line(&mut b, 7);
        assert_eq!(at(&b), Position::new(0, 7));
        let mut sticky = None;
        {
            let f = folds(&b);
            move_down(&mut b, &f, 1, &mut sticky, 4);
        }
        assert_eq!(at(&b).row, 1);
        assert_eq!(at(&b).col, 0); // empty line clamps to 0
        assert_eq!(sticky, Some(7)); // want preserved
        {
            let f = folds(&b);
            move_down(&mut b, &f, 1, &mut sticky, 4);
        }
        assert_eq!(at(&b), Position::new(2, 7)); // restored on long line
    }

    #[test]
    fn move_down_skips_closed_fold() {
        let mut b = View::from_str("a\nb\nc\nd\ne");
        b.add_fold(1, 3, true);
        let mut sticky = None;
        // From row 0, `j` should land on row 4 — the fold collapses
        // rows 1..=3 into a single visual line at row 1.
        {
            let f = folds(&b);
            move_down(&mut b, &f, 1, &mut sticky, 4);
        }
        assert_eq!(at(&b).row, 1);
        {
            let f = folds(&b);
            move_down(&mut b, &f, 1, &mut sticky, 4);
        }
        assert_eq!(at(&b).row, 4);
    }

    #[test]
    fn move_up_skips_closed_fold() {
        let mut b = View::from_str("a\nb\nc\nd\ne");
        b.add_fold(1, 3, true);
        b.set_cursor(Position::new(4, 0));
        let mut sticky = None;
        {
            let f = folds(&b);
            move_up(&mut b, &f, 1, &mut sticky, 4);
        }
        assert_eq!(at(&b).row, 1);
        {
            let f = folds(&b);
            move_up(&mut b, &f, 1, &mut sticky, 4);
        }
        assert_eq!(at(&b).row, 0);
    }

    #[test]
    fn open_fold_is_walked_normally() {
        let mut b = View::from_str("a\nb\nc\nd\ne");
        b.add_fold(1, 3, false);
        let mut sticky = None;
        // Open fold: every row is visible, plain row-by-row stepping.
        {
            let f = folds(&b);
            move_down(&mut b, &f, 2, &mut sticky, 4);
        }
        assert_eq!(at(&b).row, 2);
    }

    #[test]
    fn move_top_lands_on_first_non_blank() {
        let mut b = View::from_str("    indented\nrow2");
        let mut sticky = None;
        {
            let f = folds(&b);
            move_down(&mut b, &f, 1, &mut sticky, 4);
        }
        move_top(&mut b);
        assert_eq!(at(&b), Position::new(0, 4));
    }

    #[test]
    fn move_bottom_with_count_jumps_to_line() {
        let mut b = View::from_str("a\n  b\nc\nd");
        move_bottom(&mut b, 2);
        assert_eq!(at(&b), Position::new(1, 2));
    }

    #[test]
    fn move_bottom_zero_jumps_to_last_row() {
        let mut b = View::from_str("a\nb\nc");
        move_bottom(&mut b, 0);
        assert_eq!(at(&b), Position::new(2, 0));
    }

    fn make_wrap_viewport(mode: Wrap, text_width: u16) -> hjkl_buffer::Viewport {
        hjkl_buffer::Viewport {
            top_row: 0,
            top_col: 0,
            width: text_width,
            height: 10,
            wrap: mode,
            text_width,
            tab_width: 0,
        }
    }

    #[test]
    fn screen_down_falls_back_to_move_down_when_wrap_off() {
        let mut b = View::from_str("a\nb\nc");
        let v = hjkl_buffer::Viewport::default();
        let mut sticky = None;
        {
            let f = folds(&b);
            move_screen_down(&mut b, &f, &v, 1, &mut sticky, 4);
        }
        assert_eq!(at(&b), Position::new(1, 0));
        {
            let f = folds(&b);
            move_screen_down(&mut b, &f, &v, 1, &mut sticky, 4);
        }
        assert_eq!(at(&b), Position::new(2, 0));
    }

    #[test]
    fn screen_down_walks_within_wrapped_row() {
        // 12-char line, width 4 → segments (0,4), (4,8), (8,12).
        let mut b = View::from_str("aaaabbbbcccc\nx");
        let v = make_wrap_viewport(Wrap::Char, 4);
        b.set_cursor(Position::new(0, 1));
        let mut sticky = None;
        {
            let f = folds(&b);
            move_screen_down(&mut b, &f, &v, 1, &mut sticky, 4);
        }
        // visual_col = 1 → next segment starts at 4 → land col 5.
        assert_eq!(at(&b), Position::new(0, 5));
        {
            let f = folds(&b);
            move_screen_down(&mut b, &f, &v, 1, &mut sticky, 4);
        }
        assert_eq!(at(&b), Position::new(0, 9));
        // Past the last segment crosses to the next doc row.
        {
            let f = folds(&b);
            move_screen_down(&mut b, &f, &v, 1, &mut sticky, 4);
        }
        assert_eq!(at(&b), Position::new(1, 0));
    }

    #[test]
    fn screen_down_bootstraps_curswant_from_visual_column() {
        // "\tabc": the tab spans visual cols 0..3, so 'a' is char col 1 but
        // visual col 4. The first wrap-aware vertical step from a never-moved
        // cursor must store the VISUAL column as curswant (mirroring
        // move_vertical), or a following `j`/`k` snaps to a stale column.
        let mut b = View::from_str("\tabc\nx");
        let v = make_wrap_viewport(Wrap::Char, 4);
        b.set_cursor(Position::new(0, 1));
        let mut sticky = None;
        {
            let f = folds(&b);
            move_screen_down(&mut b, &f, &v, 1, &mut sticky, 4);
        }
        assert_eq!(sticky, Some(4));
    }

    #[test]
    fn screen_up_walks_within_wrapped_row() {
        let mut b = View::from_str("aaaabbbbcccc");
        let v = make_wrap_viewport(Wrap::Char, 4);
        b.set_cursor(Position::new(0, 9));
        let mut sticky = None;
        {
            let f = folds(&b);
            move_screen_up(&mut b, &f, &v, 1, &mut sticky, 4);
        }
        // visual_col = 9 - 8 = 1 → previous segment col = 4 + 1 = 5.
        assert_eq!(at(&b), Position::new(0, 5));
        {
            let f = folds(&b);
            move_screen_up(&mut b, &f, &v, 1, &mut sticky, 4);
        }
        assert_eq!(at(&b), Position::new(0, 1));
        // Already on first segment of first row — no further move.
        {
            let f = folds(&b);
            move_screen_up(&mut b, &f, &v, 1, &mut sticky, 4);
        }
        assert_eq!(at(&b), Position::new(0, 1));
    }

    #[test]
    fn screen_down_clamps_to_short_segment() {
        // First row wraps into a 6-char then a 2-char segment; second
        // row is only 1 char. Visual col 4 should clamp to row 1's
        // last col (0) when crossing into the short row.
        let mut b = View::from_str("aaaaaabb\nx");
        let v = make_wrap_viewport(Wrap::Char, 6);
        b.set_cursor(Position::new(0, 4));
        let mut sticky = None;
        {
            let f = folds(&b);
            move_screen_down(&mut b, &f, &v, 1, &mut sticky, 4);
        }
        // visual_col = 4 → segment 1 is (6, 8); want=10 clamps to 7.
        assert_eq!(at(&b), Position::new(0, 7));
        {
            let f = folds(&b);
            move_screen_down(&mut b, &f, &v, 1, &mut sticky, 4);
        }
        // crosses into row 1, segment (0, 1) — clamps to col 0.
        assert_eq!(at(&b), Position::new(1, 0));
    }

    #[test]
    fn screen_down_count_compounds() {
        let mut b = View::from_str("aaaabbbbcccc");
        let v = make_wrap_viewport(Wrap::Char, 4);
        b.set_cursor(Position::new(0, 0));
        let mut sticky = None;
        {
            let f = folds(&b);
            move_screen_down(&mut b, &f, &v, 2, &mut sticky, 4);
        }
        assert_eq!(at(&b), Position::new(0, 8));
    }

    /// `gj` walks one screen segment at a time down a wrapped line. The
    /// line "abcdefghijklmnop" at text_width 4 wraps into segments
    /// (0,4), (4,8), (8,12), (12,16); from col 0 the first two steps must
    /// land on cols 4 and 8 — the wrap layout must NOT be recomputed per
    /// step (each step lands where the manual trace puts it).
    #[test]
    fn screen_down_steps_through_segments_manual_trace() {
        let mut b = View::from_str("abcdefghijklmnop");
        let v = make_wrap_viewport(Wrap::Char, 4);
        b.set_cursor(Position::new(0, 0));
        let mut sticky = None;
        {
            let f = folds(&b);
            move_screen_down(&mut b, &f, &v, 1, &mut sticky, 4);
        }
        assert_eq!(at(&b), Position::new(0, 4));
        {
            let f = folds(&b);
            move_screen_down(&mut b, &f, &v, 1, &mut sticky, 4);
        }
        assert_eq!(at(&b), Position::new(0, 8));
    }

    // ── First-non-blank line motions (+/-/_) ────────────────────────────────

    #[test]
    fn first_non_blank_next_line_lands_on_non_blank() {
        // `+` from row 0 → row 1, first non-blank.
        let mut b = View::from_str("foo\n    bar\nbaz");
        move_first_non_blank_next_line(&mut b, 1);
        assert_eq!(at(&b), Position::new(1, 4));
    }

    #[test]
    fn first_non_blank_next_line_count() {
        // `3+` from row 0 → row 3.
        let mut b = View::from_str("a\nb\n  c\nd");
        move_first_non_blank_next_line(&mut b, 3);
        assert_eq!(at(&b), Position::new(3, 0));
    }

    #[test]
    fn first_non_blank_next_line_at_last_row_clamps() {
        let mut b = View::from_str("foo\nbar");
        b.set_cursor(Position::new(1, 0));
        move_first_non_blank_next_line(&mut b, 1);
        assert_eq!(at(&b).row, 1);
    }

    #[test]
    fn first_non_blank_prev_line_lands_on_non_blank() {
        // `-` from row 1 → row 0, first non-blank.
        let mut b = View::from_str("    hello\nworld");
        b.set_cursor(Position::new(1, 0));
        move_first_non_blank_prev_line(&mut b, 1);
        assert_eq!(at(&b), Position::new(0, 4));
    }

    #[test]
    fn first_non_blank_prev_line_count() {
        // `3-` from row 3 → row 0.
        let mut b = View::from_str("  a\nb\nc\nd");
        b.set_cursor(Position::new(3, 0));
        move_first_non_blank_prev_line(&mut b, 3);
        assert_eq!(at(&b), Position::new(0, 2));
    }

    #[test]
    fn first_non_blank_prev_line_at_row_zero_clamps() {
        let mut b = View::from_str("  foo\nbar");
        move_first_non_blank_prev_line(&mut b, 1);
        assert_eq!(at(&b).row, 0);
    }

    #[test]
    fn first_non_blank_line_count_1_stays_on_current() {
        // `_` with count=1 stays on current line, first non-blank.
        let mut b = View::from_str("    hello\nworld");
        move_first_non_blank_line(&mut b, 1);
        assert_eq!(at(&b), Position::new(0, 4));
    }

    #[test]
    fn first_non_blank_line_count_2_goes_one_down() {
        // `2_` from row 0 → row 1 (count-1=1 line down), first non-blank.
        let mut b = View::from_str("foo\n  bar\nbaz");
        move_first_non_blank_line(&mut b, 2);
        assert_eq!(at(&b), Position::new(1, 2));
    }

    #[test]
    fn first_non_blank_line_overshoot_stops_on_last_line() {
        let mut b = View::from_str("a\nb");
        // nvim 0.12.5: `10_` on "a\nb" @ (0,0) lands on (1,0).
        move_first_non_blank_line(&mut b, 10);
        assert_eq!(at(&b), Position::new(1, 0));
        // On the last line a count above one fails and stays put.
        move_first_non_blank_line(&mut b, 2);
        assert_eq!(at(&b), Position::new(1, 0));
    }
}
