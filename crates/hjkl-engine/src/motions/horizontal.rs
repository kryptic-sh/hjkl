//! Horizontal and line-local cursor motions.

use hjkl_buffer::Position;

use crate::types::{
    Cursor,
    Query,
};

use super::{
    last_col,
    line_chars,
    read_cursor,
    read_line,
    read_line_opt,
    write_cursor,
};

/// `h` — clamps at column 0; never wraps to the previous line.
pub fn move_left<B: Cursor + Query>(buf: &mut B, count: usize) {
    let cursor = read_cursor(buf);
    let new_col = cursor.col.saturating_sub(count.max(1));
    write_cursor(buf, Position::new(cursor.row, new_col));
}

/// `l` — clamps at the last char on the line. Operator
/// callers wanting "one past end" use [`move_right_to_end`].
pub fn move_right_in_line<B: Cursor + Query>(buf: &mut B, count: usize) {
    let cursor = read_cursor(buf);
    let line = read_line(buf, cursor.row);
    let limit = last_col(&line);
    let new_col = (cursor.col + count.max(1)).min(limit);
    write_cursor(buf, Position::new(cursor.row, new_col));
}

/// Operator-context `l`: allowed past the last char so a range
/// motion includes it. Clamps at `chars()` (one past end).
pub fn move_right_to_end<B: Cursor + Query>(buf: &mut B, count: usize) {
    let cursor = read_cursor(buf);
    let line = read_line(buf, cursor.row);
    let limit = line_chars(&line);
    let new_col = (cursor.col + count.max(1)).min(limit);
    write_cursor(buf, Position::new(cursor.row, new_col));
}

/// `<Space>` — vim's right-motion with line wrap (default `whichwrap=b,s`
/// includes `s`): moves right `count` chars, wrapping to the first column of
/// the next line at end-of-line, stopping at the last line. Cursor context
/// only; operator context (`d<Space>`) uses [`move_right_to_end`] so a
/// mid-line `d<Space>` deletes one char like `dl`.
pub fn move_space_fwd<B: Cursor + Query>(buf: &mut B, count: usize) {
    for _ in 0..count.max(1) {
        let cur = read_cursor(buf);
        let line = read_line(buf, cur.row);
        if cur.col < last_col(&line) {
            write_cursor(buf, Position::new(cur.row, cur.col + 1));
        } else if read_line_opt(buf, cur.row + 1).is_some() {
            write_cursor(buf, Position::new(cur.row + 1, 0));
        } else {
            break;
        }
    }
}

/// `<BS>` — vim's left-motion with line wrap (default `whichwrap=b,s` includes
/// `b`): moves left `count` chars, wrapping to the last char of the previous
/// line at beginning-of-line, stopping at the first line. Cursor context only;
/// operator context (`d<BS>`) uses [`move_left`] (mid-line, no wrap).
pub fn move_backspace_back<B: Cursor + Query>(buf: &mut B, count: usize) {
    for _ in 0..count.max(1) {
        let cur = read_cursor(buf);
        if cur.col > 0 {
            write_cursor(buf, Position::new(cur.row, cur.col - 1));
        } else if cur.row > 0 {
            let prev = read_line(buf, cur.row - 1);
            write_cursor(buf, Position::new(cur.row - 1, last_col(&prev)));
        } else {
            break;
        }
    }
}

/// `0` — first column of the current row.
pub fn move_line_start<B: Cursor + Query>(buf: &mut B) {
    let row = read_cursor(buf).row;
    write_cursor(buf, Position::new(row, 0));
}

/// `^` — first non-blank column. On a row that is all blanks it lands on
/// the last char, and on an empty row on 0: vim's
/// `beginline(BL_WHITE | BL_FIX)`, which never leaves the cursor past the end.
/// A blank is a space or a tab, as vim's `skipwhite` reads it; other Unicode
/// white space (U+3000, U+00A0) is text.
pub fn move_first_non_blank<B: Cursor + Query>(buf: &mut B) {
    let row = read_cursor(buf).row;
    let line = read_line(buf, row);
    let col = line
        .chars()
        .position(|c| !matches!(c, ' ' | '\t'))
        .unwrap_or_else(|| last_col(&line));
    write_cursor(buf, Position::new(row, col));
}

/// `$` — last char on the row. Empty rows stay at column 0.
pub fn move_line_end<B: Cursor + Query>(buf: &mut B) {
    let row = read_cursor(buf).row;
    let col = last_col(&read_line(buf, row));
    write_cursor(buf, Position::new(row, col));
}

/// `{count}|` — jump to column `count` on the current line (1-based;
/// count=0 or no count → column 1 → index 0). Clamped to line length.
pub fn move_goto_column<B: Cursor + Query>(buf: &mut B, count: usize) {
    let cursor = read_cursor(buf);
    // count is 1-based in vim: `1|` → col 0, `5|` → col 4.
    // count=0 is treated as 1 (no count given → go to column 1).
    let target_col = if count == 0 { 0 } else { count - 1 };
    let line = read_line(buf, cursor.row);
    let clamped = target_col.min(last_col(&line));
    write_cursor(buf, Position::new(cursor.row, clamped));
}

/// `g_` — last non-blank char on the row. Empty / all-blank rows
/// stay at column 0.
pub fn move_last_non_blank<B: Cursor + Query>(buf: &mut B) {
    let row = read_cursor(buf).row;
    let line = read_line(buf, row);
    let col = line
        .char_indices()
        .rev()
        .find(|(_, c)| !c.is_whitespace())
        .map_or(0, |(byte, _)| line[..byte].chars().count());
    write_cursor(buf, Position::new(row, col));
}

/// `f` / `F` / `t` / `T` — find `ch` on the current row.
/// `forward = true` searches right of the cursor; `till = true`
/// stops one cell short of the match (the `t`/`T` semantic).
///
/// `skip_adjacent` handles the `t`/`T` repeat quirk: after `t{c}` the cursor
/// sits one cell before `{c}`, so a naive repeat re-finds the same match and
/// sticks. When `skip_adjacent` is set (used by `;`/`,` and by the 2nd..Nth
/// step of a counted `t`/`T`), an immediately-adjacent target is skipped so
/// the motion advances to the next occurrence. It has no effect on `f`/`F`.
///
/// Returns `true` when the cursor moved.
pub fn find_char_on_line<B: Cursor + Query>(
    buf: &mut B,
    ch: char,
    forward: bool,
    till: bool,
    skip_adjacent: bool,
) -> bool {
    let cursor = read_cursor(buf);
    let Some(line) = read_line_opt(buf, cursor.row) else {
        return false;
    };
    let chars: Vec<char> = line.chars().collect();
    if chars.is_empty() {
        return false;
    }
    let target_col = if forward {
        // Skip an immediately-adjacent target for a `t` repeat.
        let mut from = cursor.col + 1;
        if skip_adjacent && till && chars.get(from) == Some(&ch) {
            from += 1;
        }
        chars
            .iter()
            .enumerate()
            .skip(from)
            .find(|(_, c)| **c == ch)
            .map(|(i, _)| if till { i.saturating_sub(1) } else { i })
    } else {
        // Skip an immediately-adjacent target for a `T` repeat.
        let mut upto = cursor.col;
        if skip_adjacent && till && upto > 0 && chars.get(upto - 1) == Some(&ch) {
            upto -= 1;
        }
        (0..upto)
            .rev()
            .find(|&i| chars[i] == ch)
            .map(|i| if till { i + 1 } else { i })
    };
    match target_col {
        Some(col) => {
            write_cursor(buf, Position::new(cursor.row, col));
            true
        }
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use hjkl_buffer::{
        Position,
        View,
    };

    use super::super::move_down;
    use super::super::tests::{
        at,
        folds,
    };
    use super::*;

    #[test]
    fn move_left_clamps_at_zero() {
        let mut b = View::from_str("abcd");
        move_right_in_line(&mut b, 3);
        assert_eq!(at(&b), Position::new(0, 3));
        move_left(&mut b, 10);
        assert_eq!(at(&b), Position::new(0, 0));
    }

    #[test]
    fn move_left_does_not_wrap_to_prev_row() {
        let mut b = View::from_str("abc\ndef");
        let mut sticky = None;
        {
            let f = folds(&b);
            move_down(&mut b, &f, 1, &mut sticky, 4);
        }
        assert_eq!(at(&b).row, 1);
        move_left(&mut b, 99);
        assert_eq!(at(&b), Position::new(1, 0));
    }

    #[test]
    fn move_right_in_line_stops_at_last_char() {
        let mut b = View::from_str("abcd");
        move_right_in_line(&mut b, 99);
        assert_eq!(at(&b), Position::new(0, 3));
    }

    #[test]
    fn move_right_to_end_allows_one_past() {
        let mut b = View::from_str("abcd");
        move_right_to_end(&mut b, 99);
        assert_eq!(at(&b), Position::new(0, 4));
    }

    #[test]
    fn move_line_start_end() {
        let mut b = View::from_str("  hello");
        move_line_end(&mut b);
        assert_eq!(at(&b), Position::new(0, 6));
        move_line_start(&mut b);
        assert_eq!(at(&b), Position::new(0, 0));
        move_first_non_blank(&mut b);
        assert_eq!(at(&b), Position::new(0, 2));
    }

    #[test]
    fn move_line_end_on_empty_row_stays_at_zero() {
        let mut b = View::from_str("");
        move_line_end(&mut b);
        assert_eq!(at(&b), Position::new(0, 0));
    }

    #[test]
    fn find_char_forward_lands_on_match() {
        let mut b = View::from_str("foo,bar,baz");
        assert!(find_char_on_line(&mut b, ',', true, false, false));
        assert_eq!(at(&b), Position::new(0, 3));
        assert!(find_char_on_line(&mut b, ',', true, false, false));
        assert_eq!(at(&b), Position::new(0, 7));
    }

    #[test]
    fn find_char_till_stops_one_short() {
        let mut b = View::from_str("foo,bar");
        assert!(find_char_on_line(&mut b, ',', true, true, false));
        assert_eq!(at(&b), Position::new(0, 2));
    }

    #[test]
    fn find_char_till_repeat_skips_adjacent() {
        // `t,` lands one cell before the comma; a repeat with `skip_adjacent`
        // advances to just before the NEXT comma instead of sticking.
        let mut b = View::from_str("a,b,c");
        assert!(find_char_on_line(&mut b, ',', true, true, false));
        assert_eq!(at(&b), Position::new(0, 0));
        assert!(find_char_on_line(&mut b, ',', true, true, true));
        assert_eq!(at(&b), Position::new(0, 2));
    }

    #[test]
    fn find_char_till_reverse_repeat_skips_adjacent() {
        // `T,` from the end lands one cell after the comma; a reverse repeat
        // advances to just after the previous comma.
        let mut b = View::from_str("a,b,c");
        b.set_cursor(Position::new(0, 4));
        assert!(find_char_on_line(&mut b, ',', false, true, false));
        assert_eq!(at(&b), Position::new(0, 4));
        assert!(find_char_on_line(&mut b, ',', false, true, true));
        assert_eq!(at(&b), Position::new(0, 2));
    }

    #[test]
    fn find_char_backward_lands_on_match() {
        let mut b = View::from_str("foo,bar,baz");
        b.set_cursor(Position::new(0, 10));
        assert!(find_char_on_line(&mut b, ',', false, false, false));
        assert_eq!(at(&b), Position::new(0, 7));
    }

    #[test]
    fn find_char_no_match_returns_false() {
        let mut b = View::from_str("hello");
        assert!(!find_char_on_line(&mut b, 'z', true, false, false));
        assert_eq!(at(&b), Position::new(0, 0));
    }

    #[test]
    fn motion_count_zero_treated_as_one() {
        let mut b = View::from_str("abcd");
        move_right_in_line(&mut b, 0);
        assert_eq!(at(&b), Position::new(0, 1));
    }
}
