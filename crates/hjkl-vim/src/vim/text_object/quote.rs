//! Quote text objects (`i"`, `a"`, `i'`, `a'`, `` i` ``, `` a` ``).

use hjkl_engine::Editor;
use hjkl_engine::buf_helpers::buf_line;

/// `i<q>` / `a<q>`. With a `count` of 2 or more, `i<q>` takes the quotes
/// themselves but none of the white space `a<q>` adds (`:h i"`).
pub fn quote_text_object<H: hjkl_engine::types::Host>(
    ed: &Editor<hjkl_buffer::View, H>,
    q: char,
    inner: bool,
    count: usize,
) -> Option<((usize, usize), (usize, usize))> {
    let (row, col) = ed.cursor();
    let line = buf_line(ed.buffer(), row)?;
    // All columns here are CHAR indices — both the cursor `col` and the
    // returned range. Pre-0.33.5 this scanned BYTE offsets and compared
    // them against the char-indexed cursor, so `di"` / `ci"` picked the
    // wrong pair (and cut the wrong span) on lines with multibyte text.
    let chars: Vec<char> = line.chars().collect();
    // Find opening and closing quote on the same line.
    let mut positions: Vec<usize> = Vec::new();
    for (i, &c) in chars.iter().enumerate() {
        if c == q {
            positions.push(i);
        }
    }
    if positions.len() < 2 {
        return None;
    }
    // vim's `current_quote`: on a quote, the quotes pair up from the start of
    // the line; anywhere else the nearest quote before the cursor opens (the
    // first one after it when there is none) and the next quote closes, so
    // the `.` in `"ab"."cd"` sits inside `"."`.
    let (open, close) = if chars.get(col) == Some(&q) {
        let &[open, close] = positions
            .as_chunks::<2>()
            .0
            .iter()
            .find(|[open, close]| (*open..=*close).contains(&col))?;
        (open, close)
    } else {
        let open = positions
            .iter()
            .rev()
            .find(|&&p| p < col)
            .or_else(|| positions.iter().find(|&&p| p > col))
            .copied()?;
        let close = positions.iter().find(|&&p| p > open).copied()?;
        (open, close)
    };
    // End columns are *exclusive* — one past the last character to act on.
    if inner && count >= 2 {
        Some(((row, open), (row, close + 1)))
    } else if inner {
        if close <= open + 1 {
            return None;
        }
        Some(((row, open + 1), (row, close)))
    } else {
        // `da<q>` — "around" includes the surrounding whitespace on one
        // side: trailing whitespace if any exists after the closing quote;
        // otherwise leading whitespace before the opening quote. This
        // matches vim's `:help text-objects` behaviour and avoids leaving
        // a double-space when the quoted span sits mid-sentence.
        let after_close = close + 1; // char index after closing quote
        if after_close < chars.len() && chars[after_close].is_ascii_whitespace() {
            // Eat trailing whitespace run.
            let mut end = after_close;
            while end < chars.len() && chars[end].is_ascii_whitespace() {
                end += 1;
            }
            Some(((row, open), (row, end)))
        } else if open > 0 && chars[open - 1].is_ascii_whitespace() {
            // Eat leading whitespace run.
            let mut start = open;
            while start > 0 && chars[start - 1].is_ascii_whitespace() {
                start -= 1;
            }
            Some(((row, start), (row, close + 1)))
        } else {
            Some(((row, open), (row, close + 1)))
        }
    }
}
