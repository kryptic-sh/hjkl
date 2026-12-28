//! Paragraph text objects (`ip`, `ap`).

use hjkl_engine::Editor;
use hjkl_engine::rope_util::rope_line_to_str;

pub fn paragraph_text_object<H: hjkl_engine::types::Host>(
    ed: &Editor<hjkl_buffer::View, H>,
    inner: bool,
    count: usize,
) -> Option<((usize, usize), (usize, usize))> {
    let count = count.max(1);
    let (row, _) = ed.cursor();
    let rope = hjkl_engine::types::Query::rope(ed.buffer());
    let raw_n_lines = rope.len_lines();
    if raw_n_lines == 0 {
        return None;
    }
    // Skip vim's single phantom trailing empty row — ropey's len_lines()
    // always synthesizes one extra empty final "line" when the buffer text
    // ends in `\n` (see hjkl_engine::motions::move_bottom / the
    // content_row_count clamp it shares with every vertical motion, and
    // `VimBuf::new` (`vim_buf.rs`), which applies the identical
    // clamp). Without this, a blank-line run reaching real EOF (e.g. `dip`
    // on the trailing blank run of `"a\n\n\n\n"`) extends `bot` one row past
    // the buffer's real last line into the phantom row, which makes
    // `do_delete_range`'s "hi is the last row" branch eat the newline that
    // terminates the preceding *real* content line too — dropping a `\n`
    // that real vim keeps. A genuinely empty *real* last line (e.g.
    // `"One.\n\n"`) is left alone; only a single trailing phantom row is
    // ever skipped.
    let n_lines = if raw_n_lines > 1 && rope_line_to_str(&rope, raw_n_lines - 1).is_empty() {
        raw_n_lines - 1
    } else {
        raw_n_lines
    };
    if n_lines == 0 {
        return None;
    }
    // A paragraph is a run of non-blank lines.
    let is_blank = |r: usize| -> bool {
        if r >= n_lines {
            return true;
        }
        rope_line_to_str(&rope, r).trim().is_empty()
    };
    if !inner {
        // `ap` ("around paragraph"): faithful port of nvim's `current_par()`
        // operator path for `include == true` (src/nvim/textobject.c, nvim
        // 0.12.5). Line numbers below are 1-based to mirror nvim, then shifted
        // to hjkl's 0-based rows at the end.
        //
        // The count drives a UNIFORM loop over whole paragraph units — there is
        // no separate "first unit" step. `end == n_lines` FAILs at the TOP of
        // every iteration, so a unit with nowhere to start (a paragraph whose
        // trailing blank run reaches EOF, or a counted `Nap` that runs out of
        // paragraphs) is a no-op rather than a best-effort clamp. When the
        // cursor starts on a blank run, the LAST unit ends at its paragraph
        // instead of also taking the following blank run.
        //
        // `startPS()` (nroff-macro / form-feed paragraph starts) is ignored
        // here exactly as the `ip` path below ignores it: hjkl models paragraph
        // boundaries with `is_blank` (empty or whitespace-only lines) only.
        let white = |lnum: usize| is_blank(lnum - 1);
        let mut start = row + 1;
        let white_in_front = white(start);
        // Move back to the start of the paragraph or the white run.
        while start > 1 {
            if white_in_front {
                if !white(start - 1) {
                    break;
                }
            } else if white(start - 1) {
                break;
            }
            start -= 1;
        }
        // Move past the end of any white lines, then step back one so `end`
        // sits on the last line of the current (white or non-white) run.
        let mut end = start;
        while end <= n_lines && white(end) {
            end += 1;
        }
        end -= 1;
        let mut i = count;
        while i > 0 {
            i -= 1;
            if end == n_lines {
                return None;
            }
            // Skip to the end of the paragraph.
            end += 1;
            while end < n_lines && !white(end + 1) {
                end += 1;
            }
            // Starting on a blank run, the LAST unit stops at the paragraph
            // itself — it does not also take the following blank run.
            if i == 0 && white_in_front {
                break;
            }
            // Skip to the end of the white lines after the paragraph.
            while end < n_lines && white(end + 1) {
                end += 1;
            }
        }
        // When the paragraph has no trailing blank lines, take the leading
        // blank lines instead.
        if !white_in_front && !white(end) {
            while start > 1 && white(start - 1) {
                start -= 1;
            }
        }
        let end_col = rope_line_to_str(&rope, end - 1).chars().count();
        return Some(((start - 1, 0), (end - 1, end_col)));
    }

    // `ip` ("inner paragraph"): the cursor's same-blankness run.
    let mut top = row;
    let mut bot = row;
    if is_blank(row) {
        // `:h ip` on a blank line selects the blank-line RUN (not a no-op).
        while top > 0 && is_blank(top - 1) {
            top -= 1;
        }
        while bot + 1 < n_lines && is_blank(bot + 1) {
            bot += 1;
        }
    } else {
        while top > 0 && !is_blank(top - 1) {
            top -= 1;
        }
        while bot + 1 < n_lines && !is_blank(bot + 1) {
            bot += 1;
        }
    }
    // `Nip` extends across `count - 1` further same-blankness runs,
    // alternating paragraph → blank gap → paragraph ….
    let mut rem = count - 1;
    while rem > 0 && bot + 1 < n_lines {
        let blank_next = is_blank(bot + 1);
        bot += 1;
        while bot + 1 < n_lines && is_blank(bot + 1) == blank_next {
            bot += 1;
        }
        rem -= 1;
    }
    // When the buffer ends before all `count - 1` further runs could be
    // consumed, `rem` is still positive: nvim treats the counted object as
    // FAILED (a no-op) rather than best-effort extending to the whole buffer.
    // Returning `None` propagates to a no-op in both the operator and visual
    // paths (see `text_object_range`).
    if rem > 0 {
        return None;
    }
    let end_col = rope_line_to_str(&rope, bot).chars().count();
    Some(((top, 0), (bot, end_col)))
}

/// Landing row for `ip` / `ap` extending a Visual selection — vim's
/// `current_par` "extend" path (`textobject.c`): the anchor and visual mode
/// stay untouched and, `count` times, the cursor walks one same-blankness
/// run past itself, away from the anchor (forward when the cursor is on the
/// anchor's row), landing at the run's end on column 0. `ap`
/// (`inner == false`) continues with a second run of the opposite
/// blankness, mirroring `current_par`'s `include` loop. A repetition that
/// starts on the buffer's first / last line is vim's `FAIL`: the walk stops
/// there, and `None` means it never moved (a no-op, not a collapse).
/// Measured against neovim 0.12.4: `<C-v>jip` on `"one\n\ntwo\n"` lands
/// the cursor on row 2 with the block spanning rows 0-2 at column 0.
pub fn paragraph_extend_landing<H: hjkl_engine::types::Host>(
    ed: &Editor<hjkl_buffer::View, H>,
    cursor_row: usize,
    anchor_row: usize,
    inner: bool,
    count: usize,
) -> Option<usize> {
    let rope = hjkl_engine::types::Query::rope(ed.buffer());
    let raw_n_lines = rope.len_lines();
    // Mirror `paragraph_text_object`'s phantom-row-aware count: the single
    // trailing empty row ropey synthesizes for a buffer ending in `\n` is
    // not a real line and must not be walked onto.
    let n_lines = if raw_n_lines > 1 && rope_line_to_str(&rope, raw_n_lines - 1).is_empty() {
        raw_n_lines - 1
    } else {
        raw_n_lines
    };
    let dir: isize = if cursor_row < anchor_row { -1 } else { 1 };
    let is_blank = |r: isize| rope_line_to_str(&rope, r as usize).trim().is_empty();
    // vim's `current_par` treats the first / last line as the walk's edge:
    // no run steps past it, and a repetition cannot start from it.
    let boundary = if dir < 0 { 0 } else { n_lines as isize - 1 };
    let mut land = cursor_row as isize;
    for _ in 0..count.max(1) {
        if land == boundary {
            break;
        }
        let mut prev_blank: Option<bool> = None;
        for _ in 0..2 {
            land += dir;
            let blank0 = is_blank(land);
            if prev_blank == Some(blank0) {
                land -= dir;
                break;
            }
            while land != boundary && is_blank(land + dir) == blank0 {
                land += dir;
            }
            if inner || land == boundary {
                break;
            }
            prev_blank = Some(blank0);
        }
    }
    (land != cursor_row as isize).then_some(land as usize)
}

#[cfg(test)]
mod tests {
    use super::super::tests::make_editor;
    use super::*;

    /// Counted `ip` / `ap` over-run: when the count exceeds the available
    /// paragraph units, the object fails (`None`) instead of best-effort
    /// extending to the whole buffer. Pins the nvim-verified no-op.
    #[test]
    fn paragraph_text_object_counted_over_run_is_none() {
        // Single paragraph, no blank lines: only one `ip` unit exists.
        let mut ed = make_editor("aaa.\nbbb.\nccc.\n");
        ed.set_cursor_quiet(0, 0);
        // count 1 still selects the whole paragraph.
        assert_eq!(paragraph_text_object(&ed, true, 1), Some(((0, 0), (2, 4))));
        // `2ip` / `3ip` run out of units → fail.
        assert_eq!(paragraph_text_object(&ed, true, 2), None);
        assert_eq!(paragraph_text_object(&ed, true, 3), None);
        // `ap` on a single paragraph with no trailing blank also fails at
        // count 2 (`2ap` needs a second paragraph + blank gap).
        assert_eq!(paragraph_text_object(&ed, false, 2), None);

        // Three paragraphs (`aaa`, `bbb`, `ccc`) separated by blank lines.
        // `ip` walks same-blankness runs: para, blank, para, blank, para
        // = 5 units, so counts 1..=5 succeed and 6 over-runs.
        let mut ed = make_editor("aaa.\n\nbbb.\n\nccc.\n");
        ed.set_cursor_quiet(0, 0);
        assert_eq!(paragraph_text_object(&ed, true, 1), Some(((0, 0), (0, 4))));
        assert_eq!(paragraph_text_object(&ed, true, 2), Some(((0, 0), (1, 0))));
        assert_eq!(paragraph_text_object(&ed, true, 3), Some(((0, 0), (2, 4))));
        assert_eq!(paragraph_text_object(&ed, true, 4), Some(((0, 0), (3, 0))));
        assert_eq!(paragraph_text_object(&ed, true, 5), Some(((0, 0), (4, 4))));
        assert_eq!(paragraph_text_object(&ed, true, 6), None);
        // `ap` bundles each paragraph with its trailing blank gap: three
        // units here (the last paragraph has no trailing blank), so `3ap`
        // succeeds and `4ap` over-runs → fail.
        assert_eq!(paragraph_text_object(&ed, false, 1), Some(((0, 0), (1, 0))));
        assert_eq!(paragraph_text_object(&ed, false, 2), Some(((0, 0), (3, 0))));
        assert_eq!(paragraph_text_object(&ed, false, 3), Some(((0, 0), (4, 4))));
        assert_eq!(paragraph_text_object(&ed, false, 4), None);
    }
}
