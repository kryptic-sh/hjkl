//! Vim FSM: linewise, blockwise, and auto-indentation (`>`, `<`, `=`).

use super::command::indent_width;
use super::{
    BlockCols,
    block_cell_width,
    block_start_col,
    move_first_non_whitespace,
};
use hjkl_engine::Editor;
use hjkl_engine::buf_helpers::buf_set_cursor_rc;
use hjkl_engine::rope_util::rope_line_to_str;

/// Prepend `count * shiftwidth` spaces to each row in `[top, bot]`.
/// Rows that are empty are skipped (vim leaves blank lines alone when
/// indenting). `shiftwidth` is read from `editor.settings()` so
/// `:set shiftwidth=N` takes effect on the next operation.
pub fn indent_rows<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    top: usize,
    bot: usize,
    count: usize,
) {
    ed.sync_buffer_content_from_textarea();
    let width = ed.settings().shiftwidth.saturating_mul(count.max(1));
    let expandtab = ed.settings().expandtab;
    let tabstop = ed.settings().tabstop.max(1);
    use hjkl_buffer::{
        Edit,
        Position,
    };
    let rope = hjkl_engine::types::Query::rope(ed.buffer());
    let bot = bot.min(rope.len_lines().saturating_sub(1));
    for r in top..=bot {
        let line = rope_line_to_str(&rope, r);
        if line.is_empty() {
            continue;
        }
        // Recompute the WHOLE indent at the new width rather than prepending:
        // `>>` on a tab-indented line under `expandtab` must re-emit the indent
        // as spaces, not leave the original tab in place (`\tabc` → 8 spaces,
        // not 4 spaces + `\t`). `indent_fill` renders the leading tab stop
        // correctly under `noexpandtab` too.
        let old = indent_width(&line, tabstop);
        let fill = indent_fill(0, old + width, expandtab, tabstop);
        let ws = line.chars().take_while(|c| matches!(c, ' ' | '\t')).count();
        ed.mutate_edit(Edit::Replace {
            start: Position::new(r, 0),
            end: Position::new(r, ws),
            with: fill,
        });
    }
    // Restore cursor to first non-blank of the top row so the next
    // vertical motion aims sensibly — matches vim's `>>` convention.
    buf_set_cursor_rc(ed.buffer_mut(), top, 0);
    move_first_non_whitespace(ed);
}
/// Render `width` display columns of indent that will START at display
/// column `at_col`, honouring `expandtab` / `tabstop`.
///
/// Under `noexpandtab` this is NOT `width / tabstop` tabs plus a remainder:
/// a tab advances to the next tab STOP, so how many columns it is worth
/// depends on where it starts. Measured against neovim 0.12.4 — inserting 8
/// columns at column 2 with `tabstop=8` gives one tab (to column 8) and two
/// spaces, not one tab and no spaces.
fn indent_fill(at_col: usize, width: usize, expandtab: bool, tabstop: usize) -> String {
    if expandtab {
        return " ".repeat(width);
    }
    let tabstop = tabstop.max(1);
    let target = at_col + width;
    let mut out = String::new();
    let mut col = at_col;
    while col < target {
        let next_stop = col + tabstop - col % tabstop;
        if next_stop <= target {
            out.push('\t');
            col = next_stop;
        } else {
            out.push_str(&" ".repeat(target - col));
            col = target;
        }
    }
    out
}

/// Blockwise `>`, vim's `shift_block`: on each row the whitespace around the
/// block's left display column — the run just before it, a tab the edge cuts
/// included, and the run starting there — is rewritten as one stretch
/// `count * shiftwidth` cells wider, from where that whitespace began.
///
/// vim does NOT treat a blockwise `>` as a linewise indent: `<C-v>jl>` with
/// the block starting at column 2 turns `"abcdef"` into `"ab    cdef"`, not
/// `"    abcdef"`. A row that ends before the block is skipped, as is an empty
/// one (vim's `op_shift` never shifts an empty line).
pub fn indent_block<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    top: usize,
    bot: usize,
    cols: BlockCols,
    count: usize,
) {
    ed.sync_buffer_content_from_textarea();
    let width = ed.settings().shiftwidth.saturating_mul(count.max(1));
    let expandtab = ed.settings().expandtab;
    let tabstop = ed.settings().tabstop.max(1);
    let cursor_col = block_start_col(ed, top, cols);
    use hjkl_buffer::{
        Edit,
        Position,
    };
    let rope = hjkl_engine::types::Query::rope(ed.buffer());
    let bot = bot.min(rope.len_lines().saturating_sub(1));
    for r in top..=bot {
        let chars: Vec<char> = rope_line_to_str(&rope, r).chars().collect();
        if chars.is_empty() {
            continue;
        }
        let cells = |ch: char, vcol: usize| block_cell_width(ch, vcol, tabstop);
        // Walk to the block, remembering where the whitespace before it began.
        let (mut vcol, mut i) = (0, 0);
        let (mut ws_vcol, mut ws_start) = (0, 0);
        while vcol < cols.left && i < chars.len() {
            let w = cells(chars[i], vcol);
            vcol += w;
            i += 1;
            if !matches!(chars[i - 1], ' ' | '\t') {
                ws_start = i;
                ws_vcol = vcol;
            }
        }
        if vcol < cols.left {
            continue;
        }
        let mut end = i;
        while end < chars.len() && matches!(chars[end], ' ' | '\t') {
            vcol += cells(chars[end], vcol);
            end += 1;
        }
        let fill = indent_fill(ws_vcol, width + vcol - ws_vcol, expandtab, tabstop);
        ed.mutate_edit(Edit::Replace {
            start: Position::new(r, ws_start),
            end: Position::new(r, end),
            with: fill,
        });
    }
    buf_set_cursor_rc(ed.buffer_mut(), top, cursor_col);
}

/// Blockwise `<`, vim's `shift_block` to the left: on each row it takes up to
/// `count * shiftwidth` cells out of the whitespace that starts at the
/// block's left display column (after a tab the edge cuts), moving the text
/// after it left, and keeps whatever of a tab the new column falls inside as
/// spaces. With `tabstop=8` and `shiftwidth=4`, `"ab\tcd"` outdented from
/// column 2 becomes `"ab  cd"`. A row with no whitespace there is left alone,
/// which is what makes `<C-v>iw<` on `"\t(x).[y]"` a no-op.
pub fn outdent_block<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    top: usize,
    bot: usize,
    cols: BlockCols,
    count: usize,
) {
    ed.sync_buffer_content_from_textarea();
    let width = ed.settings().shiftwidth.saturating_mul(count.max(1));
    let tabstop = ed.settings().tabstop.max(1);
    let cursor_col = block_start_col(ed, top, cols);
    use hjkl_buffer::{
        Edit,
        Position,
    };
    let rope = hjkl_engine::types::Query::rope(ed.buffer());
    let bot = bot.min(rope.len_lines().saturating_sub(1));
    for r in top..=bot {
        let chars: Vec<char> = rope_line_to_str(&rope, r).chars().collect();
        let cells = |ch: char, vcol: usize| block_cell_width(ch, vcol, tabstop);
        let (mut vcol, mut i) = (0, 0);
        while vcol < cols.left && i < chars.len() {
            vcol += cells(chars[i], vcol);
            i += 1;
        }
        if vcol < cols.left {
            continue;
        }
        // The first non-blank at or after the block's start.
        let mut non_white = i;
        while non_white < chars.len() && matches!(chars[non_white], ' ' | '\t') {
            vcol += cells(chars[non_white], vcol);
            non_white += 1;
        }
        let shift = (vcol - cols.left).min(width);
        if shift == 0 {
            continue;
        }
        let dest = vcol - shift;
        // Keep the characters that still end at or before the new column.
        let (mut kept, mut kept_vcol) = (0, 0);
        while kept < non_white {
            let w = cells(chars[kept], kept_vcol);
            if kept_vcol + w > dest {
                break;
            }
            kept_vcol += w;
            kept += 1;
        }
        ed.mutate_edit(Edit::Replace {
            start: Position::new(r, kept),
            end: Position::new(r, non_white),
            with: " ".repeat(dest - kept_vcol),
        });
    }
    buf_set_cursor_rc(ed.buffer_mut(), top, cursor_col);
}

/// Remove up to `count * shiftwidth` leading spaces (or tabs) from
/// each row in `[top, bot]`. Rows with less leading whitespace have
/// all their indent stripped, not clipped to zero length.
pub fn outdent_rows<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    top: usize,
    bot: usize,
    count: usize,
) {
    ed.sync_buffer_content_from_textarea();
    let width = ed.settings().shiftwidth.saturating_mul(count.max(1));
    let expandtab = ed.settings().expandtab;
    let tabstop = ed.settings().tabstop.max(1);
    use hjkl_buffer::{
        Edit,
        Position,
    };
    let rope = hjkl_engine::types::Query::rope(ed.buffer());
    let bot = bot.min(rope.len_lines().saturating_sub(1));
    for r in top..=bot {
        let line = rope_line_to_str(&rope, r);
        let old = indent_width(&line, tabstop);
        if old == 0 {
            continue;
        }
        // Recompute the remaining indent rather than deleting whole whitespace
        // chars: `<<` on a tab-indented line under `expandtab` must re-emit the
        // remaining indent as spaces (`\t\tabc` → 4 spaces, not `\tabc`).
        let fill = indent_fill(0, old.saturating_sub(width), expandtab, tabstop);
        let ws = line.chars().take_while(|c| matches!(c, ' ' | '\t')).count();
        ed.mutate_edit(Edit::Replace {
            start: Position::new(r, 0),
            end: Position::new(r, ws),
            with: fill,
        });
    }
    buf_set_cursor_rc(ed.buffer_mut(), top, 0);
    move_first_non_whitespace(ed);
}
/// Count the number of open/close bracket pairs on a single line for the
/// auto-indent depth scanner. Only bare bracket scanning — does NOT handle
/// string literals or comments (v1 limitation, documented on
/// `auto_indent_range_bridge`).
/// Net bracket count `(open - close)` for a single line, skipping
/// brackets inside `//` line comments, `"..."` string literals, and
/// `'X'` char literals.
///
/// String / char escapes (`\"`, `\'`, `\\`) are honored so the closing
/// quote isn't missed when the literal contains a backslash.
///
/// Limitations:
/// - Block comments `/* ... */` are NOT tracked across lines (a single
///   line `/* foo { bar } */` is correctly skipped only because the
///   `/*` and `*/` are on the same line and we'd see `{` after `/*`).
///   For v1 we leave this since block comments mid-code are rare.
/// - Raw string literals `r"..."` / `r#"..."#` are NOT special-cased.
/// - Lifetime annotations like `'a` look like an unterminated char
///   literal — handled by the heuristic that a char literal MUST close
///   within the line; if the closing `'` isn't found, treat the `'` as
///   a normal character (lifetime).
///
/// Pre-fix the scan was naive — `//! ... }` on a doc comment
/// decremented depth, cascading wrong indentation through the rest of
/// the file. This caused ~19% of lines to mis-indent on a real Rust
/// source diagnostic.
pub fn bracket_net(line: &str) -> i32 {
    let mut net: i32 = 0;
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            // `//` → rest of line is a comment, stop.
            '/' if chars.peek() == Some(&'/') => return net,
            '"' => {
                // String literal — consume until unescaped closing `"`.
                while let Some(c) = chars.next() {
                    match c {
                        '\\' => {
                            chars.next();
                        } // skip escape byte
                        '"' => break,
                        _ => {}
                    }
                }
            }
            '\'' => {
                // Char literal OR lifetime. A char literal closes within
                // a few chars (one or two for escapes). A lifetime is
                // `'ident` with no closing quote.
                //
                // Strategy: peek ahead for a closing `'`. If found
                // within ~4 chars, consume as char literal. Otherwise
                // treat the `'` as the start of a lifetime — leave the
                // remaining chars to be scanned normally.
                let saved: Vec<char> = chars.clone().take(5).collect();
                let close_idx = if saved.first() == Some(&'\\') {
                    saved.iter().skip(2).position(|&c| c == '\'').map(|p| p + 2)
                } else {
                    saved.iter().skip(1).position(|&c| c == '\'').map(|p| p + 1)
                };
                if let Some(idx) = close_idx {
                    for _ in 0..=idx {
                        chars.next();
                    }
                }
                // If no close found, leave chars alone — lifetime path.
            }
            '{' | '(' | '[' => net += 1,
            '}' | ')' | ']' => net -= 1,
            _ => {}
        }
    }
    net
}
/// Reindent rows `[top, bot]` using shiftwidth-based bracket-depth counting.
///
/// The indent for each line is computed as follows:
/// 1. Scan all rows from 0 up to the target row, accumulating a bracket depth
///    (`depth`) from net open − close brackets per line. The scan starts at row
///    0 to give correct depth for code that appears mid-buffer.
/// 2. For the target line, peek at its first non-whitespace character:
///    if it is a close bracket (`}`, `)`, `]`) then `effective_depth =
///    depth.saturating_sub(1)`; otherwise `effective_depth = depth`.
/// 3. Strip the line's existing leading whitespace and prepend
///    `effective_depth × indent_unit` where `indent_unit` is `"\t"` when
///    `expandtab == false` or `" " × shiftwidth` when `expandtab == true`.
/// 4. Empty / whitespace-only lines are left empty (no trailing whitespace).
/// 5. After computing the new line, advance `depth` by the line's bracket
///    net count (open − close), where the leading close-bracket already
///    contributed `−1` to the net of its own line.
///
/// **v1 limitation**: the bracket scan is naive — it does not skip brackets
/// inside string literals (`"{"`, `'['`) or comments (`// {`). Code with
/// such patterns will produce incorrect indent depths. Tree-sitter / LSP
/// indentation is deferred to a follow-up.
pub fn auto_indent_rows<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    top: usize,
    bot: usize,
) {
    ed.sync_buffer_content_from_textarea();
    let shiftwidth = ed.settings().shiftwidth;
    let expandtab = ed.settings().expandtab;
    let indent_unit: String = if expandtab {
        " ".repeat(shiftwidth)
    } else {
        "\t".to_string()
    };

    use hjkl_buffer::{
        Edit,
        Position,
    };
    let rope = hjkl_engine::types::Query::rope(ed.buffer());
    let bot = bot.min(rope.len_lines().saturating_sub(1));

    // Accumulate bracket depth from row 0 up to `top - 1` so we start with
    // the correct depth for the first line of the target range.
    let mut depth: i32 = 0;
    for r in 0..top {
        let line = rope_line_to_str(&rope, r);
        depth += bracket_net(&line);
        if depth < 0 {
            depth = 0;
        }
    }

    for r in top..=bot {
        let line = rope_line_to_str(&rope, r);
        let line_chars = line.chars().count();
        let trimmed_owned = line.trim_start().to_owned();
        // Empty / whitespace-only lines stay empty.
        if trimmed_owned.is_empty() {
            // Only whitespace-only lines need an edit — a truly empty line is
            // already the target text (the old whole-buffer restore rewrote it
            // to the same "").
            if !line.is_empty() {
                ed.mutate_edit(Edit::Replace {
                    start: Position::new(r, 0),
                    end: Position::new(r, line_chars),
                    with: String::new(),
                });
            }
            // depth contribution from an empty line is zero; no bracket scan needed.
            continue;
        }

        // Detect leading close-bracket for effective depth.
        let starts_with_close = trimmed_owned
            .chars()
            .next()
            .is_some_and(|c| matches!(c, '}' | ')' | ']'));
        // Chain continuation: a line starting with `.` (e.g. `.foo()`)
        // hangs off the previous expression and gets one extra indent
        // level, matching cargo fmt / clang-format conventions for
        // method chains like:
        //   let x = foo()
        //       .bar()
        //       .baz();
        // Range expressions (`..`) and try-chains (`?.`) are out of
        // scope for v1 — single leading `.` is the common case.
        let starts_with_dot = trimmed_owned.starts_with('.')
            && !trimmed_owned.starts_with("..")
            && !trimmed_owned.starts_with(".;");
        // `.max(0)` is load-bearing: `depth` is an i32 and `saturating_sub`
        // saturates towards i32::MIN, not towards zero. An unmatched close
        // bracket at depth 0 therefore produced -1, and the `as usize` cast
        // wrapped it to usize::MAX — `indent_unit.repeat(usize::MAX)` panics
        // with "capacity overflow", killing the editor on a plain `==` over
        // a line starting with `}`.
        let effective_depth = if starts_with_close {
            depth.saturating_sub(1)
        } else if starts_with_dot {
            depth.saturating_add(1)
        } else {
            depth
        }
        .max(0) as usize;

        // Build new line: indent × depth + stripped content.
        let new_line = format!("{}{}", indent_unit.repeat(effective_depth), trimmed_owned);

        // Advance depth by this line's net bracket count (scan trimmed content).
        depth += bracket_net(&trimmed_owned);
        if depth < 0 {
            depth = 0;
        }

        ed.mutate_edit(Edit::Replace {
            start: Position::new(r, 0),
            end: Position::new(r, line_chars),
            with: new_line,
        });
    }

    // Restore cursor to the first non-blank of `top` (vim parity for `==`).
    buf_set_cursor_rc(ed.buffer_mut(), top, 0);
    move_first_non_whitespace(ed);
    // Record the touched row range so the host can display a visual flash.
    ed.set_last_indent_range(Some((top, bot)));
}

#[cfg(test)]
mod tests {
    use super::{
        indent_rows,
        outdent_rows,
    };
    use hjkl_buffer::{
        View,
        rope_line_str,
    };
    use hjkl_engine::{
        DefaultHost,
        Editor,
        Options,
    };

    #[test]
    fn outdent_rows_consumes_visual_tab_width() {
        let options = Options {
            tabstop: 4,
            shiftwidth: 4,
            expandtab: false,
            ..Options::default()
        };
        let mut ed = Editor::new(View::from_str("\t\tfoo"), DefaultHost::new(), options);

        outdent_rows(&mut ed, 0, 0, 1);

        assert_eq!(rope_line_str(&ed.buffer().rope(), 0), "\tfoo");
    }

    #[test]
    fn indent_rows_expandtab_recomputes_indent_as_spaces() {
        let options = Options {
            tabstop: 4,
            shiftwidth: 4,
            expandtab: true,
            ..Options::default()
        };
        let mut ed = Editor::new(View::from_str("\tabc"), DefaultHost::new(), options);
        indent_rows(&mut ed, 0, 0, 1);
        // `>>` under expandtab re-emits the WHOLE indent as spaces; the
        // original tab must not survive.
        assert_eq!(rope_line_str(&ed.buffer().rope(), 0), "        abc");
    }

    #[test]
    fn outdent_rows_expandtab_recomputes_indent_as_spaces() {
        let options = Options {
            tabstop: 4,
            shiftwidth: 4,
            expandtab: true,
            ..Options::default()
        };
        let mut ed = Editor::new(View::from_str("\t\tabc"), DefaultHost::new(), options);
        outdent_rows(&mut ed, 0, 0, 1);
        assert_eq!(rope_line_str(&ed.buffer().rope(), 0), "    abc");
    }
}
