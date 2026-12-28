//! Paragraph and section cursor motions.

use hjkl_buffer::Position;

use crate::types::{
    Cursor,
    Query,
};

use super::{
    content_row_count,
    line_chars,
    read_cursor,
    read_line,
    write_cursor,
};

/// Vim's `findpar()` row scan, shared by `{` and `}` (`:h paragraph`).
///
/// Starting on the cursor's row, walk in `dir` until a paragraph boundary
/// (an empty line) is reached, having passed at least one non-empty line
/// on the way — so a boundary is never reported for the row the scan
/// starts on, and a blank run the cursor already sits in is walked out of
/// rather than counted as the boundary. Only truly empty lines are
/// boundaries; a whitespace-only line is ordinary paragraph text, which is
/// what vim's `startPS` does with no `'paragraphs'` macros in play.
///
/// Returns `None` when a *counted* motion runs off the buffer with
/// repetitions still owed — vim's `findpar` returns `FAIL` there and the
/// cursor does not move at all. A final repetition that runs off the end
/// clamps to the edge row instead.
fn find_paragraph<B: Query + ?Sized>(
    buf: &B,
    start_row: usize,
    forward: bool,
    count: usize,
) -> Option<usize> {
    // `content_row_count`, not `read_row_count`: a trailing `\n` synthesizes a
    // phantom final row that vim does not have, and `}` must stop on the last
    // *content* row like `G`/`j` do.
    let last = content_row_count(buf).saturating_sub(1) as isize;
    let dir: isize = if forward { 1 } else { -1 };
    let mut curr = start_row as isize;
    let mut remaining = count.max(1);
    while remaining > 0 {
        remaining -= 1;
        // `did_skip`: a non-empty line has been seen this repetition.
        let mut did_skip = false;
        let mut first = true;
        loop {
            let empty = buf.line_bytes(curr as usize) == 0;
            if !empty {
                did_skip = true;
            }
            if !first && did_skip && empty {
                break;
            }
            curr += dir;
            first = false;
            if curr < 0 || curr > last {
                if remaining > 0 {
                    return None;
                }
                curr -= dir;
                break;
            }
        }
    }
    Some(curr as usize)
}

/// `{` — previous paragraph boundary (empty line) above the cursor, or row 0.
///
/// A run of consecutive blank lines counts as a single paragraph boundary
/// (matching vim/neovim), so `{` steps over the blank run the cursor sits in
/// before scanning up through the preceding paragraph to the next boundary.
pub fn move_paragraph_prev<B: Cursor + Query>(buf: &mut B, count: usize) {
    let cursor = read_cursor(buf);
    let Some(row) = find_paragraph(buf, cursor.row, false, count) else {
        return;
    };
    write_cursor(buf, Position::new(row, 0));
}

/// `}` — next paragraph boundary (empty line) below the cursor, or last row.
///
/// A run of consecutive blank lines counts as a single paragraph boundary
/// (matching vim/neovim), so `}` steps over the blank run the cursor sits in
/// before scanning down through the following paragraph to the next boundary.
///
/// Landing on the **last row** of the buffer puts the cursor on that row's
/// last character rather than column 0 (vim's `findpar` tail: "put the
/// cursor on the last character in the last line"), so `}` in the final
/// paragraph reaches end-of-buffer. An empty last row keeps column 0.
pub fn move_paragraph_next<B: Cursor + Query>(buf: &mut B, count: usize) {
    let cursor = read_cursor(buf);
    let Some(row) = find_paragraph(buf, cursor.row, true, count) else {
        return;
    };
    let last = content_row_count(buf).saturating_sub(1);
    let col = if row == last {
        line_chars(&read_line(buf, row)).saturating_sub(1)
    } else {
        0
    };
    write_cursor(buf, Position::new(row, col));
}

/// `[[` — backward to the previous `{` at column 0 (C section header).
/// Searches from the line above the cursor; clamps at row 0. Charwise exclusive.
pub fn move_section_backward<B: Cursor + Query>(buf: &mut B, count: usize) {
    let cursor = read_cursor(buf);
    let mut row = cursor.row;
    let mut found = 0;
    let rope = Query::rope(buf);
    while found < count.max(1) {
        if row == 0 {
            break;
        }
        row -= 1;
        if crate::viewport_math::rope_line_slice(&rope, row).starts_with('{') {
            found += 1;
        }
    }
    write_cursor(buf, Position::new(row, 0));
}

/// `]]` — forward to the next `{` at column 0 (C section header).
/// Searches from the line below the cursor; clamps at the last content row
/// (skipping the phantom trailing empty row, like `G`). Charwise exclusive.
pub fn move_section_forward<B: Cursor + Query>(buf: &mut B, count: usize) {
    let cursor = read_cursor(buf);
    let last = content_row_count(buf).saturating_sub(1);
    let mut row = cursor.row;
    let mut found = 0;
    let rope = Query::rope(buf);
    while found < count.max(1) {
        if row >= last {
            break;
        }
        row += 1;
        if crate::viewport_math::rope_line_slice(&rope, row).starts_with('{') {
            found += 1;
        }
    }
    write_cursor(buf, Position::new(row, 0));
}

/// `[]` — backward to the previous `}` at column 0 (C section end).
/// Searches from the line above the cursor; clamps at row 0. Charwise exclusive.
pub fn move_section_end_backward<B: Cursor + Query>(buf: &mut B, count: usize) {
    let cursor = read_cursor(buf);
    let mut row = cursor.row;
    let mut found = 0;
    let rope = Query::rope(buf);
    while found < count.max(1) {
        if row == 0 {
            break;
        }
        row -= 1;
        if crate::viewport_math::rope_line_slice(&rope, row).starts_with('}') {
            found += 1;
        }
    }
    write_cursor(buf, Position::new(row, 0));
}

/// `][` — forward to the next `}` at column 0 (C section end).
/// Searches from the line below the cursor; clamps at the last content row
/// (skipping the phantom trailing empty row, like `G`). Charwise exclusive.
pub fn move_section_end_forward<B: Cursor + Query>(buf: &mut B, count: usize) {
    let cursor = read_cursor(buf);
    let last = content_row_count(buf).saturating_sub(1);
    let mut row = cursor.row;
    let mut found = 0;
    let rope = Query::rope(buf);
    while found < count.max(1) {
        if row >= last {
            break;
        }
        row += 1;
        if crate::viewport_math::rope_line_slice(&rope, row).starts_with('}') {
            found += 1;
        }
    }
    write_cursor(buf, Position::new(row, 0));
}

#[cfg(test)]
mod tests {
    use hjkl_buffer::{
        Position,
        View,
    };

    use super::super::tests::at;
    use super::*;

    // ── Section motions ([[/]]/[][/][) ──────────────────────────────────────

    #[test]
    fn section_forward_finds_brace_at_col0() {
        // "a\n{\nb\n{\nc" — two `{` at col 0 on rows 1 and 3.
        let mut b = View::from_str("a\n{\nb\n{\nc");
        // ]] from row 0 → row 1.
        move_section_forward(&mut b, 1);
        assert_eq!(at(&b), Position::new(1, 0));
        // ]] again → row 3.
        move_section_forward(&mut b, 1);
        assert_eq!(at(&b), Position::new(3, 0));
        // ]] again — no more `{` → stays at row 3 (last row clamped at row 4).
        move_section_forward(&mut b, 1);
        // No `{` below row 3; clamps at last row.
        assert_eq!(at(&b).row, 4); // "c" is row 4
    }

    #[test]
    fn section_forward_count_skips_n_braces() {
        let mut b = View::from_str("a\n{\nb\n{\nc");
        // 2]] from row 0 → row 3 (second `{`).
        move_section_forward(&mut b, 2);
        assert_eq!(at(&b), Position::new(3, 0));
    }

    #[test]
    fn section_backward_finds_brace_at_col0() {
        let mut b = View::from_str("a\n{\nb\n{\nc");
        b.set_cursor(Position::new(4, 0));
        // [[ from row 4 → row 3.
        move_section_backward(&mut b, 1);
        assert_eq!(at(&b), Position::new(3, 0));
        // [[ again → row 1.
        move_section_backward(&mut b, 1);
        assert_eq!(at(&b), Position::new(1, 0));
        // [[ again — no `{` above → row 0.
        move_section_backward(&mut b, 1);
        assert_eq!(at(&b).row, 0);
    }

    #[test]
    fn section_backward_count_skips_n_braces() {
        let mut b = View::from_str("a\n{\nb\n{\nc");
        b.set_cursor(Position::new(4, 0));
        // 2[[ → row 1 (two `{` back from row 4).
        move_section_backward(&mut b, 2);
        assert_eq!(at(&b), Position::new(1, 0));
    }

    #[test]
    fn section_forward_at_bottom_clamps() {
        let mut b = View::from_str("no braces here");
        move_section_forward(&mut b, 1);
        // No `{` found; stays at last row.
        assert_eq!(at(&b).row, 0);
    }

    #[test]
    fn section_backward_at_top_clamps() {
        let mut b = View::from_str("no braces here");
        move_section_backward(&mut b, 1);
        assert_eq!(at(&b).row, 0);
    }

    #[test]
    fn section_end_forward_finds_close_brace_at_col0() {
        let mut b = View::from_str("a\n}\nb\n}\nc");
        // ][ from row 0 → row 1.
        move_section_end_forward(&mut b, 1);
        assert_eq!(at(&b), Position::new(1, 0));
        // ][ again → row 3.
        move_section_end_forward(&mut b, 1);
        assert_eq!(at(&b), Position::new(3, 0));
    }

    #[test]
    fn section_end_backward_finds_close_brace_at_col0() {
        let mut b = View::from_str("a\n}\nb\n}\nc");
        b.set_cursor(Position::new(4, 0));
        // [] from row 4 → row 3.
        move_section_end_backward(&mut b, 1);
        assert_eq!(at(&b), Position::new(3, 0));
        // [] again → row 1.
        move_section_end_backward(&mut b, 1);
        assert_eq!(at(&b), Position::new(1, 0));
    }

    #[test]
    fn section_forward_no_match_stays_off_phantom_row() {
        // Trailing newline makes ropey synthesize a phantom empty final row.
        // `]]` with no further `{` must clamp at the last CONTENT row (like
        // `G`), not land on the phantom — nvim parity, verified 2026-08-18.
        let mut b = View::from_str("{\nfoo\n");
        b.set_cursor(Position::new(0, 0));
        move_section_forward(&mut b, 1);
        assert_eq!(at(&b), Position::new(1, 0), "]] clamps at last content row");
        move_section_forward(&mut b, 1);
        assert_eq!(at(&b), Position::new(1, 0), "]] stays at last content row");
    }

    #[test]
    fn section_end_forward_no_match_stays_off_phantom_row() {
        let mut b = View::from_str("{\nfoo\n");
        b.set_cursor(Position::new(0, 0));
        move_section_end_forward(&mut b, 1);
        assert_eq!(at(&b), Position::new(1, 0), "][ clamps at last content row");
        move_section_end_forward(&mut b, 1);
        assert_eq!(at(&b), Position::new(1, 0), "][ stays at last content row");
    }
}
