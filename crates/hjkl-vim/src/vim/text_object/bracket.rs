//! Bracket text objects (`i(`, `a(`, `i[`, `a[`, `i{`, `a{`, `i<`, `a<`).

use super::super::vim_buf::{
    VimBuf,
    is_vim_white,
    with_vim_buf,
};
use super::Pos;
use hjkl_engine::Editor;
use hjkl_engine::rope_util::rope_to_lines_vec;
use hjkl_vim_types::RangeKind;

pub fn bracket_text_object<H: hjkl_engine::types::Host>(
    ed: &Editor<hjkl_buffer::View, H>,
    open: char,
    inner: bool,
    count: usize,
) -> Option<(Pos, Pos, RangeKind)> {
    let close = closing_bracket(open)?;
    let (row, col) = ed.cursor();
    let lines = rope_to_lines_vec(&hjkl_engine::types::Query::rope(ed.buffer()));
    let lines = lines.as_slice();
    // If the cursor sits ON the closing bracket, vim anchors the pair to that
    // bracket: the close is at the cursor and the open is found by scanning
    // backward from just before it. Without this, `find_open_bracket` counts
    // the cursor's own close, increments depth, and skips past its matching
    // open — making `di}`/`di{`-on-`}` a silent no-op.
    let cursor_char = lines.get(row).and_then(|l| l.chars().nth(col));
    let (open_pos, close_pos) = if cursor_char == Some(close) {
        match find_open_before(lines, (row, col), open, close) {
            Some(open_pos) => (open_pos, (row, col)),
            // An unmatched close under the cursor: like any cursor outside a
            // pair, take the next pair forward (`di(` on the `)` of
            // `")x (ab)"` empties `(ab)` in nvim 0.12.5).
            None => {
                let open_pos = find_next_open(lines, row, col, open)?;
                let close_pos = find_close_bracket(lines, open_pos.0, open_pos.1 + 1, open, close)?;
                (open_pos, close_pos)
            }
        }
    } else {
        // Walk backward from cursor to find unbalanced opening. When the
        // cursor isn't inside any pair, fall back to scanning forward for
        // the next opening bracket (targets.vim-style: `ci(` works when
        // cursor is before the `(` on the same line or below).
        let open_pos = find_open_bracket(lines, row, col, open, close)
            .or_else(|| find_next_open(lines, row, col, open))?;
        let close_pos = find_close_bracket(lines, open_pos.0, open_pos.1 + 1, open, close)?;
        (open_pos, close_pos)
    };
    // Count: `2i{` / `2a{` target the Nth enclosing pair. Expand outward from
    // the innermost pair, re-anchoring to each enclosing bracket in turn. An
    // unavailable enclosing level makes the Visual text object a no-op.
    let (open_pos, close_pos) = {
        let (mut op, mut cp) = (open_pos, close_pos);
        for _ in 1..count.max(1) {
            let oo = find_open_before(lines, op, open, close)?;
            let oc = find_close_bracket(lines, oo.0, oo.1 + 1, open, close)?;
            op = oo;
            cp = oc;
        }
        (op, cp)
    };
    // End positions are *exclusive*.
    if inner {
        // The inner region is the raw charwise span from just after `{` to just
        // before `}`. Returned as Exclusive: the VISUAL path uses it directly
        // (so `vi{` is charwise — `vi{d` → "{}"), while the OPERATOR path
        // (`di{`/`ci{`) applies vim's exclusive-motion adjustment in
        // `apply_op_with_text_object` to collapse a contentful multi-line block
        // to bare braces ("{\n}") or promote a clean one to linewise.
        // Inner start = position just after `{`. When `{` is the last char on
        // its line, the inner region begins at the start of the next line (so
        // the exclusive-motion adjustment can promote to linewise). `advance_pos`
        // stops at end-of-line, so wrap explicitly here.
        let open_line_len = lines[open_pos.0].chars().count();
        let inner_start = if open_pos.1 + 1 >= open_line_len && open_pos.0 + 1 < lines.len() {
            (open_pos.0 + 1, 0)
        } else {
            advance_pos(lines, open_pos)
        };
        // Empty inner (`{}` / `( )` degenerate) → empty range at the inner
        // start. `di{` then no-ops; `ci{` inserts at that point.
        if inner_start.0 > close_pos.0
            || (inner_start.0 == close_pos.0 && inner_start.1 >= close_pos.1)
        {
            return Some((inner_start, inner_start, RangeKind::Exclusive));
        }
        // Whitespace-only multi-line inner: vim's `di{` is a no-op and `ci{`
        // inserts at the inner start without deleting the whitespace. Model as
        // an empty range at the inner start. Detected when every char strictly
        // between the braces (excluding newlines) is a space/tab, and there is
        // at least one — an inner of only newlines (empty lines) does NOT count
        // and falls through to the normal collapse.
        if close_pos.0 > open_pos.0 {
            let mut saw_ws = false;
            let mut saw_other = false;
            for r in inner_start.0..=close_pos.0 {
                let line: Vec<char> = lines
                    .get(r)
                    .map(|l| l.chars().collect())
                    .unwrap_or_default();
                let from = if r == inner_start.0 { inner_start.1 } else { 0 };
                let to = if r == close_pos.0 {
                    close_pos.1
                } else {
                    line.len()
                };
                for &c in line
                    .iter()
                    .take(to.min(line.len()))
                    .skip(from.min(line.len()))
                {
                    if c == ' ' || c == '\t' {
                        saw_ws = true;
                    } else {
                        saw_other = true;
                    }
                }
            }
            if saw_ws && !saw_other {
                return Some((inner_start, inner_start, RangeKind::Exclusive));
            }
        }
        Some((inner_start, close_pos, RangeKind::Exclusive))
    } else {
        Some((
            open_pos,
            advance_pos(lines, close_pos),
            RangeKind::Exclusive,
        ))
    }
}
/// The bracket that closes `open` for the bracket text objects.
fn closing_bracket(open: char) -> Option<char> {
    match open {
        '(' => Some(')'),
        '[' => Some(']'),
        '{' => Some('}'),
        '<' => Some('>'),
        _ => None,
    }
}

/// The unmatched `open` strictly before `pos`, the way vim's `findmatch`
/// steps off its start position before it looks.
fn find_open_before(lines: &[String], pos: Pos, open: char, close: char) -> Option<Pos> {
    if pos.1 > 0 {
        find_open_bracket(lines, pos.0, pos.1 - 1, open, close)
    } else if pos.0 > 0 {
        let pr = pos.0 - 1;
        let pc = lines[pr].chars().count().saturating_sub(1);
        find_open_bracket(lines, pr, pc, open, close)
    } else {
        None
    }
}

/// The next `open` strictly after `pos` that no earlier `close` on the way
/// pairs with: vim's `findmatchlimit` searching forward (`FM_FORWARD`), where
/// a `close` passed raises the depth an `open` must bring back to zero.
fn find_open_after(lines: &[String], pos: Pos, open: char, close: char) -> Option<Pos> {
    let mut depth = 0usize;
    let mut col = pos.1 + 1;
    for (row, line) in lines.iter().enumerate().skip(pos.0) {
        for (c, ch) in line.chars().enumerate().skip(col) {
            if ch == close {
                depth += 1;
            } else if ch == open {
                if depth == 0 {
                    return Some((row, c));
                }
                depth -= 1;
            }
        }
        col = 0;
    }
    None
}

/// Visual-mode `i(` / `a(` and the other bracket objects on a selection
/// bigger than one cell, from `anchor` to the cursor: vim's `current_block`
/// with Visual active. The search starts from the selection's low end
/// without stepping off a bracket under it (so a selection starting on the
/// `(` finds no enclosing block); with none, it takes the next `(` after
/// that end instead, as vim's forward `findmatchlimit` does. An inner object
/// that would not be bigger than the selection grows to the next enclosing
/// block. Returns the new selection's anchor and cursor, which vim makes
/// charwise.
pub fn bracket_visual<H: hjkl_engine::types::Host>(
    ed: &Editor<hjkl_buffer::View, H>,
    anchor: Pos,
    open: char,
    inner: bool,
    count: usize,
) -> Option<(Pos, Pos)> {
    let close = closing_bracket(open)?;
    let lines = rope_to_lines_vec(&hjkl_engine::types::Query::rope(ed.buffer()));
    let (old_start, old_end) = super::super::order(anchor, ed.cursor());
    let enclosed = find_open_before(&lines, old_start, open, close).is_some();
    let mut open_pos = old_start;
    for _ in 0..count.max(1) {
        open_pos = if enclosed {
            find_open_before(&lines, open_pos, open, close)?
        } else {
            find_open_after(&lines, open_pos, open, close)?
        };
    }
    let mut close_pos = find_close_bracket(&lines, open_pos.0, open_pos.1 + 1, open, close)?;
    if !inner {
        return Some((open_pos, close_pos));
    }
    with_vim_buf(ed, |buf, _| {
        loop {
            let mut start = open_pos;
            buf.incl(&mut start);
            let mut end = close_pos;
            let mut sol = end.1 == 0;
            buf.decl(&mut end);
            // A close preceded only by indent: back over that indent.
            while in_indent(buf, end) {
                sol = true;
                if buf.decl(&mut end) != 0 {
                    break;
                }
            }
            if start >= old_start && end <= old_end {
                let mut from = old_start;
                buf.decl(&mut from);
                open_pos = find_open_before(&lines, from, open, close)?;
                close_pos = find_close_bracket(&lines, open_pos.0, open_pos.1 + 1, open, close)?;
                continue;
            }
            // The close started its line: take the line break before it.
            if sol && buf.gchar(end).is_some() {
                buf.inc(&mut end);
            }
            return Some((start, end));
        }
    })
    .flatten()
}

/// vim `inindent(1)`: whether `p` sits in its line's leading white space.
fn in_indent(buf: &VimBuf<'_>, p: Pos) -> bool {
    (0..=p.1).all(|col| buf.gchar((p.0, col)).is_some_and(is_vim_white))
}

pub fn find_open_bracket(
    lines: &[String],
    row: usize,
    col: usize,
    open: char,
    close: char,
) -> Option<(usize, usize)> {
    let mut depth: i32 = 0;
    let mut r = row;
    let mut c = col as isize;
    loop {
        let cur = &lines[r];
        let chars: Vec<char> = cur.chars().collect();
        // Clamp `c` to the line length: callers may seed `col` past
        // EOL on virtual-cursor lines (e.g., insert mode after `o`)
        // so direct indexing would panic on empty / short lines.
        if (c as usize) >= chars.len() {
            c = chars.len() as isize - 1;
        }
        while c >= 0 {
            let ch = chars[c as usize];
            if ch == close {
                depth += 1;
            } else if ch == open {
                if depth == 0 {
                    return Some((r, c as usize));
                }
                depth -= 1;
            }
            c -= 1;
        }
        if r == 0 {
            return None;
        }
        r -= 1;
        c = lines[r].chars().count() as isize - 1;
    }
}
pub fn find_close_bracket(
    lines: &[String],
    row: usize,
    start_col: usize,
    open: char,
    close: char,
) -> Option<(usize, usize)> {
    let mut depth: i32 = 0;
    let mut r = row;
    let mut c = start_col;
    loop {
        let cur = &lines[r];
        let chars: Vec<char> = cur.chars().collect();
        while c < chars.len() {
            let ch = chars[c];
            if ch == open {
                depth += 1;
            } else if ch == close {
                if depth == 0 {
                    return Some((r, c));
                }
                depth -= 1;
            }
            c += 1;
        }
        if r + 1 >= lines.len() {
            return None;
        }
        r += 1;
        c = 0;
    }
}
/// Forward scan from `(row, col)` for the next occurrence of `open`.
/// Multi-line. Used by bracket text objects to support targets.vim-style
/// "search forward when not currently inside a pair" behaviour.
pub fn find_next_open(
    lines: &[String],
    row: usize,
    col: usize,
    open: char,
) -> Option<(usize, usize)> {
    let mut r = row;
    let mut c = col;
    while r < lines.len() {
        let chars: Vec<char> = lines[r].chars().collect();
        while c < chars.len() {
            if chars[c] == open {
                return Some((r, c));
            }
            c += 1;
        }
        r += 1;
        c = 0;
    }
    None
}
pub fn advance_pos(lines: &[String], pos: (usize, usize)) -> (usize, usize) {
    let (r, c) = pos;
    let line_len = lines[r].chars().count();
    if c < line_len {
        (r, c + 1)
    } else if r + 1 < lines.len() {
        (r + 1, 0)
    } else {
        pos
    }
}
