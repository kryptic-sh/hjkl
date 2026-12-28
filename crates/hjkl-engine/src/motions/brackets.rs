//! Bracket-matching cursor motions and queries.

use hjkl_buffer::Position;

use crate::types::{
    Cursor,
    Query,
};

use super::{
    read_cursor,
    read_line_opt,
    read_row_count,
    write_cursor,
};

/// Pure bracket-match query — returns the `(row, col)` of the bracket
/// that pairs with the character at `(row, col)` without moving the cursor.
///
/// C-style brackets only: `(`, `)`, `[`, `]`, `{`, `}`, `<`, `>`.
/// Nesting is depth-counted so nested pairs resolve correctly.
/// Cross-line scanning: openers scan forward, closers scan backward.
/// Returns `None` when:
/// - `(row, col)` is not a bracket character, or
/// - the bracket is unbalanced (no matching partner found).
///
/// # TODO(#240): tag-pair matching via tree-sitter
/// HTML/XML `<tag>…</tag>` matching is out of scope for the char-scan
/// implementation here. When tree-sitter grammar integration lands,
/// add a separate path that resolves element start/end nodes.
pub fn matching_bracket_pos<B: Cursor + Query>(
    buf: &B,
    row: usize,
    col: usize,
) -> Option<(usize, usize)> {
    let line = read_line_opt(buf, row)?;
    let ch = line.chars().nth(col)?;
    let (open, close, forward) = match ch {
        '(' => ('(', ')', true),
        ')' => ('(', ')', false),
        '[' => ('[', ']', true),
        ']' => ('[', ']', false),
        '{' => ('{', '}', true),
        '}' => ('{', '}', false),
        '<' => ('<', '>', true),
        '>' => ('<', '>', false),
        _ => return None,
    };
    let mut depth: i32 = 0;
    let row_count = read_row_count(buf);
    // One rope snapshot per query; each row borrows its chunk with no alloc.
    let rope = Query::rope(buf);
    if forward {
        let mut r = row;
        let mut c = col;
        loop {
            let line = crate::viewport_math::rope_line_slice(&rope, r);
            // `enumerate().skip(c)` yields the char's index within the line:
            // the first row starts at the cursor col, later rows at 0.
            for (i, here) in line.chars().enumerate().skip(c) {
                if here == open {
                    depth += 1;
                } else if here == close {
                    depth -= 1;
                    if depth == 0 {
                        return Some((r, i));
                    }
                }
            }
            if r + 1 >= row_count {
                return None;
            }
            r += 1;
            c = 0;
        }
    } else {
        let mut r = row;
        let mut c = col as isize;
        loop {
            let line = crate::viewport_math::rope_line_slice(&rope, r);
            let n = line.chars().count();
            // Walk chars at original indices c, c-1, …, 0: reverse the line's
            // chars and skip the ones past `c`. `i` is the offset from the
            // walk start, so the char position is `c - i`. No allocation.
            for (i, here) in line
                .chars()
                .rev()
                .skip(n.saturating_sub(c as usize + 1))
                .enumerate()
            {
                if here == close {
                    depth += 1;
                } else if here == open {
                    depth -= 1;
                    if depth == 0 {
                        let here_pos = c - i as isize;
                        return Some((r, here_pos as usize));
                    }
                }
            }
            if r == 0 {
                return None;
            }
            r -= 1;
            c = crate::viewport_math::rope_line_slice(&rope, r)
                .chars()
                .count()
                .saturating_sub(1) as isize;
        }
    }
}

/// `%` — jump to the matching bracket. Walks the buffer
/// counting nesting depth so nested pairs resolve correctly.
/// Returns `true` when the cursor moved.
///
/// Vim `%` does not require the cursor to sit on a bracket: it first scans
/// forward on the current line to the first bracket at or after the cursor,
/// then jumps to that bracket's match. It is a no-op when the rest of the
/// line holds no bracket.
pub fn match_bracket<B: Cursor + Query>(buf: &mut B) -> bool {
    let cursor = read_cursor(buf);
    let Some(line) = read_line_opt(buf, cursor.row) else {
        return false;
    };
    // Scan for the default `matchpairs` brackets only (`(:)`, `[:]`, `{:}`).
    // vim excludes `<:>` from the default set, so `%` neither scans to nor
    // jumps on angle brackets here. (`matching_bracket_pos` still resolves
    // `<>` for its other callers, e.g. matching-pair highlight.)
    let start_col = line
        .chars()
        .enumerate()
        .skip(cursor.col)
        .find(|(_, c)| matches!(c, '(' | ')' | '[' | ']' | '{' | '}'))
        .map(|(i, _)| i);
    let Some(start_col) = start_col else {
        return false;
    };
    match matching_bracket_pos(buf, cursor.row, start_col) {
        Some((r, c)) => {
            write_cursor(buf, Position::new(r, c));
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

    use super::super::tests::at;
    use super::*;

    #[test]
    fn match_bracket_pairs_within_line() {
        let mut b = View::from_str("if (x + y) {");
        b.set_cursor(Position::new(0, 3));
        assert!(match_bracket(&mut b));
        assert_eq!(at(&b), Position::new(0, 9));
        assert!(match_bracket(&mut b));
        assert_eq!(at(&b), Position::new(0, 3));
    }

    #[test]
    fn match_bracket_handles_nesting() {
        let mut b = View::from_str("((x))");
        b.set_cursor(Position::new(0, 0));
        assert!(match_bracket(&mut b));
        assert_eq!(at(&b), Position::new(0, 4));
    }

    #[test]
    fn match_bracket_crosses_lines() {
        let mut b = View::from_str("{\n  x\n}");
        b.set_cursor(Position::new(0, 0));
        assert!(match_bracket(&mut b));
        assert_eq!(at(&b), Position::new(2, 0));
    }

    #[test]
    fn match_bracket_returns_false_off_bracket() {
        let mut b = View::from_str("hello");
        assert!(!match_bracket(&mut b));
    }

    // ── matching_bracket_pos (pure) tests ─────────────────────────────

    #[test]
    fn matching_bracket_pos_same_line_pair() {
        let b = View::from_str("foo(bar)baz");
        // opener at col 3 → closer at col 7
        assert_eq!(matching_bracket_pos(&b, 0, 3), Some((0, 7)));
        // closer at col 7 → opener at col 3
        assert_eq!(matching_bracket_pos(&b, 0, 7), Some((0, 3)));
    }

    #[test]
    fn matching_bracket_pos_nesting() {
        let b = View::from_str("((x))");
        // outer opener at 0 → outer closer at 4
        assert_eq!(matching_bracket_pos(&b, 0, 0), Some((0, 4)));
        // inner opener at 1 → inner closer at 3
        assert_eq!(matching_bracket_pos(&b, 0, 1), Some((0, 3)));
    }

    #[test]
    fn matching_bracket_pos_cross_line() {
        let b = View::from_str("{\n  x\n}");
        assert_eq!(matching_bracket_pos(&b, 0, 0), Some((2, 0)));
        assert_eq!(matching_bracket_pos(&b, 2, 0), Some((0, 0)));
    }

    #[test]
    fn matching_bracket_pos_off_bracket_none() {
        let b = View::from_str("hello world");
        assert_eq!(matching_bracket_pos(&b, 0, 0), None);
        assert_eq!(matching_bracket_pos(&b, 0, 4), None);
    }

    #[test]
    fn matching_bracket_pos_unbalanced_none() {
        // Unmatched opener — no closing bracket
        let b = View::from_str("(abc");
        assert_eq!(matching_bracket_pos(&b, 0, 0), None);
        // Unmatched closer — no opening bracket
        let b2 = View::from_str("abc)");
        assert_eq!(matching_bracket_pos(&b2, 0, 3), None);
    }

    #[test]
    fn matching_bracket_pos_closer_finds_opener() {
        // Ensure backward scan from a closer correctly returns the opener.
        let b = View::from_str("[hello]");
        assert_eq!(matching_bracket_pos(&b, 0, 6), Some((0, 0)));
    }

    #[test]
    fn match_bracket_scans_forward_on_line() {
        // vim `%` doesn't need the cursor on a bracket: it scans forward on
        // the line to the first bracket, then jumps to its match.
        let mut b = View::from_str("foo(bar)");
        assert_eq!(at(&b), Position::new(0, 0));
        assert!(match_bracket(&mut b));
        assert_eq!(at(&b), Position::new(0, 7));
    }

    #[test]
    fn match_bracket_noop_when_no_bracket_on_line() {
        let mut b = View::from_str("foobar baz");
        assert!(!match_bracket(&mut b));
        assert_eq!(at(&b), Position::new(0, 0));
    }

    #[test]
    fn match_bracket_ignores_angle_brackets() {
        // Default `matchpairs` excludes `<:>`, so `%` does not scan to or jump
        // on angle brackets.
        let mut b = View::from_str("a<b>");
        assert!(!match_bracket(&mut b));
        assert_eq!(at(&b), Position::new(0, 0));
    }
}
