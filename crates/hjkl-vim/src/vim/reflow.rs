//! Vim FSM: greedy word-wrap and reflow (`gq` / `gw`).

use super::command::build_indent;
use super::move_first_non_whitespace;
use hjkl_engine::Editor;
use hjkl_engine::buf_helpers::{
    buf_line_chars,
    buf_set_cursor_rc,
};
use hjkl_engine::rope_util::rope_line_to_str;

/// Pure greedy word-wrap of a slice of lines to `width` display columns.
/// Returns the wrapped lines.
///
/// Unlike a naive `split_whitespace` reflow, this preserves interior whitespace
/// runs and trailing whitespace the way nvim's `gq`/`gw` does: each word carries
/// its following gap (the whitespace between it and the next word), the gap is
/// kept when both words land on the same line and dropped when the next word
/// starts a new line, and the gap following the last word is kept verbatim.
///
/// Paragraphs are runs of non-blank lines separated by blank lines (which are
/// output unchanged, whitespace included). Joining a paragraph follows nvim's
/// `do_join` rule: the next line's leading whitespace is dropped, and a single
/// space separates two lines unless the previous line already ends in
/// whitespace. The first line's leading whitespace is the paragraph "leader";
/// under `'autoindent'` it is re-emitted at the start of every wrapped line,
/// as vim's auto-wrap copies the indent onto each line it opens, and without
/// it the continuation lines start at column 0. `tabstop` measures display
/// columns, so a `\t` inside a gap advances to the next tab stop while the tab
/// character itself is preserved in the output.
pub fn greedy_wrap(original: &[String], opts: WrapOpts) -> Vec<String> {
    let mut wrapped: Vec<String> = Vec::new();
    let mut paragraph: Vec<String> = Vec::new();
    for line in original {
        if line.trim().is_empty() {
            // A blank line ends the paragraph and is left exactly as it is —
            // nvim keeps a whitespace-only line's whitespace.
            flush_paragraph(&mut paragraph, &mut wrapped, opts);
            wrapped.push(line.clone());
        } else {
            paragraph.push(line.clone());
        }
    }
    flush_paragraph(&mut paragraph, &mut wrapped, opts);
    wrapped
}

/// The settings `gq` / `gw` wrap by, read once from the editor.
#[derive(Debug, Clone, Copy)]
pub struct WrapOpts {
    /// `'textwidth'`, at least 1.
    pub width: usize,
    /// `'tabstop'`, at least 1.
    pub tabstop: usize,
    /// `'autoindent'`: continuation lines take the paragraph's indent.
    pub autoindent: bool,
    /// `'expandtab'`: indents are rebuilt as spaces, else as tabs + spaces.
    pub expandtab: bool,
}

impl WrapOpts {
    pub fn from_settings(settings: &hjkl_engine::Settings) -> Self {
        Self {
            width: settings.textwidth.max(1),
            tabstop: settings.tabstop.max(1),
            autoindent: settings.autoindent,
            expandtab: settings.expandtab,
        }
    }
}

/// Wrap `paragraph` (a run of non-blank lines) and append its wrapped lines to
/// `out`, then clear the paragraph buffer.
fn flush_paragraph(paragraph: &mut Vec<String>, out: &mut Vec<String>, opts: WrapOpts) {
    if paragraph.is_empty() {
        return;
    }
    out.extend(wrap_paragraph(paragraph, opts));
    paragraph.clear();
}

/// Wrap a single paragraph (a run of non-blank lines) into lines bounded by
/// `opts.width` display columns.
fn wrap_paragraph(lines: &[String], opts: WrapOpts) -> Vec<String> {
    let (leader, tokens) = paragraph_tokens(lines);
    wrap_tokens(&tokens, &leader, opts)
}

/// Join a paragraph's lines the way nvim's `do_join` does: the next line's
/// leading whitespace is dropped, and a single space is inserted between two
/// lines unless the previous line already ends in whitespace (space or tab).
fn join_paragraph(lines: &[String]) -> String {
    let mut joined = lines[0].clone();
    for line in &lines[1..] {
        let stripped = line.trim_start_matches([' ', '\t']);
        let ends_ws = joined.chars().last().is_some_and(|c| c == ' ' || c == '\t');
        if !ends_ws {
            joined.push(' ');
        }
        joined.push_str(stripped);
    }
    joined
}

/// Split `s` into its leading whitespace run (spaces and tabs) and the rest.
fn split_leader(s: &str) -> (&str, &str) {
    let mut end = 0usize;
    for (i, c) in s.char_indices() {
        if c == ' ' || c == '\t' {
            end = i + c.len_utf8();
        } else {
            break;
        }
    }
    s.split_at(end)
}

/// Tokenize a joined paragraph body into `(word, following_gap)` pairs. `body`
/// has its leading whitespace already stripped (it starts with a word), so each
/// word is followed by its gap run — possibly empty for the last word.
fn tokenize_body(body: &str) -> Vec<(String, String)> {
    let mut tokens = Vec::new();
    let mut chars = body.chars().peekable();
    let is_ws = |c: char| c == ' ' || c == '\t';
    while chars.peek().is_some() {
        let mut word = String::new();
        while let Some(&c) = chars.peek() {
            if is_ws(c) {
                break;
            }
            word.push(c);
            chars.next();
        }
        let mut gap = String::new();
        while let Some(&c) = chars.peek() {
            if !is_ws(c) {
                break;
            }
            gap.push(c);
            chars.next();
        }
        tokens.push((word, gap));
    }
    tokens
}

/// `(leader, tokens)` for a paragraph, where `tokens` is the `(word, gap)`
/// pairs covering the joined body (leading whitespace already in `leader`).
fn paragraph_tokens(lines: &[String]) -> (String, Vec<(String, String)>) {
    let joined = join_paragraph(lines);
    let (leader, body) = split_leader(&joined);
    (leader.to_string(), tokenize_body(body))
}

/// Display width (in screen cells) of `s`, expanding tabs to `tabstop`.
fn display_width(s: &str, tabstop: usize) -> usize {
    hjkl_buffer::char_col_to_visual_col(s, s.chars().count(), tabstop)
}

/// Greedy-wrap `tokens` after `leader` — see [`wrap_tokens_with_map`].
fn wrap_tokens(tokens: &[(String, String)], leader: &str, opts: WrapOpts) -> Vec<String> {
    wrap_tokens_with_map(tokens, leader, opts).0
}

/// Greedy-wrap `tokens` (each `(word, following_gap)`) after `leader`, which
/// opens the first line and, under `'autoindent'`, every continuation line
/// too. Returns the wrapped lines and, indexed by char position in the joined
/// text (`leader` + words + gaps, in order), the output `(row, col)` of each
/// char — `None` for gap chars dropped at a line break. Re-emitted leader
/// chars have no joined-text counterpart and are simply absent from the map
/// (the vector only ever indexes joined chars).
fn wrap_tokens_with_map(
    tokens: &[(String, String)],
    leader: &str,
    opts: WrapOpts,
) -> (Vec<String>, Vec<Option<(usize, usize)>>) {
    let WrapOpts { width, tabstop, .. } = opts;
    let leader_width = display_width(leader, tabstop);
    // vim rebuilds the indent it formats with (`set_indent`): same width, but
    // spaces under `expandtab`, tabs + spaces otherwise — `gqq` on `"\taa"`
    // with `expandtab` gives `"    aa"`.
    let shown_leader = build_indent(leader_width, opts.expandtab, tabstop);
    let indent = if opts.autoindent {
        shown_leader.as_str()
    } else {
        ""
    };
    let indent_width = display_width(indent, tabstop);
    let mut lines: Vec<String> = Vec::new();
    let mut map: Vec<Option<(usize, usize)>> = Vec::new();

    let mut current = String::new();
    let mut first = true;
    // `(joined char index where the pending gap starts, the gap string)`.
    let mut pending_gap: Option<(usize, String)> = None;

    // The first line's leader IS part of the joined text: map each of its
    // chars onto the rebuilt indent, clamped where the two differ in length.
    let shown_len = shown_leader.chars().count();
    for (i, _) in leader.chars().enumerate() {
        map.push(Some((0, i.min(shown_len.saturating_sub(1)))));
    }
    current.push_str(&shown_leader);
    let mut current_width = leader_width;

    for (word, gap) in tokens {
        let word_width = display_width(word, tabstop);
        if first {
            for ch in word.chars() {
                map.push(Some((lines.len(), current.chars().count())));
                current.push(ch);
            }
            current_width += word_width;
            first = false;
        } else {
            let (gap_start, gap_str) = pending_gap.take().expect("gap between words");
            let gap_width = display_width(&gap_str, tabstop);
            if current_width + gap_width + word_width > width {
                // Break before this word: drop the pending gap (its map entries
                // stay `None`), flush the line, and start a new line with the
                // continuation indent.
                lines.push(std::mem::take(&mut current));
                current.push_str(indent);
                for ch in word.chars() {
                    map.push(Some((lines.len(), current.chars().count())));
                    current.push(ch);
                }
                current_width = indent_width + word_width;
            } else {
                // Same line: keep the gap (back-fill its map entries).
                for (k, ch) in gap_str.chars().enumerate() {
                    map[gap_start + k] = Some((lines.len(), current.chars().count()));
                    current.push(ch);
                }
                for ch in word.chars() {
                    map.push(Some((lines.len(), current.chars().count())));
                    current.push(ch);
                }
                current_width += gap_width + word_width;
            }
        }
        // Record this word's following gap (unresolved until the next word).
        let gap_start = map.len();
        for _ in gap.chars() {
            map.push(None);
        }
        pending_gap = Some((gap_start, gap.clone()));
    }

    // The last word's following gap (trailing whitespace) is always kept.
    if let Some((gap_start, gap_str)) = pending_gap.take() {
        for (k, ch) in gap_str.chars().enumerate() {
            map[gap_start + k] = Some((lines.len(), current.chars().count()));
            current.push(ch);
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }

    (lines, map)
}
/// Greedy word-wrap the rows in `[top, bot]` to `settings.textwidth`,
/// preserving interior and trailing whitespace (see [`greedy_wrap`]).
/// Splits on blank-line boundaries so paragraph structure is preserved.
/// Cursor lands at the first non-blank of the last reflowed line (nvim's `gq`
/// convention).
pub fn reflow_rows<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    top: usize,
    bot: usize,
) {
    let opts = WrapOpts::from_settings(ed.settings());
    let rope = hjkl_engine::types::Query::rope(ed.buffer());
    let n = rope.len_lines();
    let bot = bot.min(n.saturating_sub(1));
    if top > bot {
        return;
    }
    let original: Vec<String> = (top..=bot).map(|r| rope_line_to_str(&rope, r)).collect();
    let wrapped = greedy_wrap(&original, opts);

    // vim leaves the cursor on the LAST line of the reflowed range, a trailing
    // blank line included (`gqap`, `gq}` and `gqj` over `"aa bb\n\ncc"` all land
    // on row 1 in nvim 0.12.5).
    let last_row = top + wrapped.len().saturating_sub(1);

    // Splice the reflowed rows back with ONE bounded Replace — the row count
    // changes, so a per-row edit can't express it. The span runs through the
    // newline after `bot`; when `bot` IS the buffer's last row the span
    // instead swallows the newline BEFORE `top` (mirroring
    // `Editor::splice_row_range`), so a trailing newline is never doubled
    // nor dropped. push_undo above means `u` reverses.
    use hjkl_buffer::{
        Edit,
        Position,
    };
    let joined = wrapped.join("\n");
    let (start, end, with) = if bot + 1 < n {
        (
            Position::new(top, 0),
            Position::new(bot, buf_line_chars(ed.buffer(), bot)),
            joined,
        )
    } else if top > 0 {
        (
            Position::new(top - 1, buf_line_chars(ed.buffer(), top - 1)),
            Position::new(bot, buf_line_chars(ed.buffer(), bot)),
            format!("\n{joined}"),
        )
    } else {
        (
            Position::new(0, 0),
            Position::new(bot, buf_line_chars(ed.buffer(), bot)),
            joined,
        )
    };
    ed.mutate_edit(Edit::Replace { start, end, with });
    buf_set_cursor_rc(ed.buffer_mut(), last_row, 0);
    move_first_non_whitespace(ed);
    ed.mark_content_dirty();
}
/// Same reflow as `reflow_rows` but also returns the pre-reflow slice, the
/// wrapped lines, and the [`WrapOpts`] used, so the caller can compute a
/// character-preserving cursor position via [`reflow_keep_cursor`].
pub fn reflow_rows_keep_cursor<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    top: usize,
    bot: usize,
) -> (Vec<String>, Vec<String>, WrapOpts) {
    let opts = WrapOpts::from_settings(ed.settings());
    let rope = hjkl_engine::types::Query::rope(ed.buffer());
    let n = rope.len_lines();
    let bot = bot.min(n.saturating_sub(1));
    if top > bot {
        return (Vec::new(), Vec::new(), opts);
    }
    let original: Vec<String> = (top..=bot).map(|r| rope_line_to_str(&rope, r)).collect();
    let wrapped = greedy_wrap(&original, opts);

    // Same single bounded splice as `reflow_rows` — see that fn for the
    // boundary-newline rationale.
    use hjkl_buffer::{
        Edit,
        Position,
    };
    let joined = wrapped.join("\n");
    let (start, end, with) = if bot + 1 < n {
        (
            Position::new(top, 0),
            Position::new(bot, buf_line_chars(ed.buffer(), bot)),
            joined,
        )
    } else if top > 0 {
        (
            Position::new(top - 1, buf_line_chars(ed.buffer(), top - 1)),
            Position::new(bot, buf_line_chars(ed.buffer(), bot)),
            format!("\n{joined}"),
        )
    } else {
        (
            Position::new(0, 0),
            Position::new(bot, buf_line_chars(ed.buffer(), bot)),
            joined,
        )
    };
    ed.mutate_edit(Edit::Replace { start, end, with });
    buf_set_cursor_rc(ed.buffer_mut(), top, 0);
    ed.mark_content_dirty();
    (original, wrapped, opts)
}
/// Compute the new `(row, col)` that preserves the character the cursor
/// was on after `reflow_rows` has been applied to `[top, bot]`.
///
/// `before_lines`/`after_lines` are the pre-reflow snapshot and the wrapped
/// output; `opts` is what `greedy_wrap` was called with.
/// The cursor is mapped by character identity through the whitespace-preserving
/// join + wrap: a cursor on a word char lands on that same char in the wrapped
/// output; a cursor on a gap char that was dropped at a line break clamps to the
/// nearest surviving char before it (matching nvim's `gw`). A cursor on a blank
/// line maps to that blank line.
pub fn reflow_keep_cursor(
    top: usize,
    cursor_row: usize,
    cursor_col: usize,
    before_lines: &[String],
    after_lines: &[String],
    opts: WrapOpts,
) -> (usize, usize) {
    let relative_row = cursor_row.saturating_sub(top);

    // Walk `before_lines`/`after_lines` in lockstep, paragraph by paragraph, to
    // find the paragraph holding the cursor and replay the same wrap greedy_wrap
    // performed so we can map the cursor's joined-text char index to its output.
    let mut before_i = 0usize;
    let mut after_i = 0usize;
    while before_i < before_lines.len() {
        if before_lines[before_i].trim().is_empty() {
            if before_i == relative_row {
                // Cursor on a blank line: maps to the matching output row,
                // which is the same line, so a whitespace-only one keeps the
                // cursor's column.
                let last = before_lines[before_i].chars().count().saturating_sub(1);
                return (top + after_i, cursor_col.min(last));
            }
            before_i += 1;
            after_i += 1;
            continue;
        }
        let para_start = before_i;
        while before_i < before_lines.len() && !before_lines[before_i].trim().is_empty() {
            before_i += 1;
        }
        let para = &before_lines[para_start..before_i];
        let (leader, tokens) = paragraph_tokens(para);
        let (wrapped, map) = wrap_tokens_with_map(&tokens, &leader, opts);
        if relative_row >= para_start && relative_row < before_i {
            let offset = cursor_joined_offset(para, relative_row - para_start, cursor_col);
            let (r, c) = map
                .get(offset)
                .copied()
                .flatten()
                .or_else(|| nearest_map_pos(&map, offset))
                .unwrap_or((0, 0));
            return (top + after_i + r, c);
        }
        after_i += wrapped.len();
    }

    // Cursor was beyond the reflowed content — clamp to the last char of the
    // last reflowed line.
    let last = after_lines.len().saturating_sub(1);
    let last_len = after_lines.get(last).map_or(0, |l| l.chars().count());
    let col = if last_len == 0 { 0 } else { last_len - 1 };
    (top + last, col)
}

/// Char index of `(row_in_para, col)` within a paragraph's joined text —
/// the same string `join_paragraph` produces (`leader` + words + gaps, where
/// the gap between two lines is the previous line's trailing whitespace if any,
/// else a single space, and the next line's leading whitespace is dropped).
fn cursor_joined_offset(para: &[String], row_in_para: usize, col: usize) -> usize {
    let mut offset = 0usize;
    for (i, line) in para.iter().enumerate() {
        if i == row_in_para {
            let (lead, _) = split_leader(line);
            let lead_len = lead.chars().count();
            if i == 0 {
                offset += col.min(line.chars().count());
            } else {
                offset += col.saturating_sub(lead_len);
            }
            return offset;
        }
        let (_lead, rest) = split_leader(line);
        offset += if i == 0 {
            line.chars().count()
        } else {
            rest.chars().count()
        };
        let ends_ws = line.chars().last().is_some_and(|c| c == ' ' || c == '\t');
        if !ends_ws {
            offset += 1; // single-space gap introduced by the join
        }
    }
    offset
}

/// Nearest surviving joined char to `offset`: the closest preceding mapped
/// position, else the closest following one.
fn nearest_map_pos(map: &[Option<(usize, usize)>], offset: usize) -> Option<(usize, usize)> {
    map[..offset.min(map.len())]
        .iter()
        .rev()
        .find_map(|p| *p)
        .or_else(|| map.iter().skip(offset).find_map(|p| *p))
}

#[cfg(test)]
mod tests {
    use super::{
        WrapOpts,
        greedy_wrap,
        reflow_keep_cursor,
        reflow_rows,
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
    // ── reflow splice boundaries ─────────────────────────────────────────────

    /// `gq` over a mid-buffer range replaces only the range; the trailing
    /// newline and the rows after it are byte-identical. The wrap changes the
    /// row count, so the splice must express the new rows through ONE bounded
    /// Replace (a per-row edit cannot).
    #[test]
    fn reflow_rows_mid_buffer_range() {
        let options = Options {
            textwidth: 4,
            ..Options::default()
        };
        let mut ed = Editor::new(
            View::from_str("a b c d e f g h\nTAIL\n"),
            DefaultHost::new(),
            options,
        );
        reflow_rows(&mut ed, 0, 0);
        let rope = ed.buffer().rope();
        assert_eq!(rope_line_str(&rope, 0), "a b");
        assert_eq!(rope_line_str(&rope, 1), "c d");
        assert_eq!(rope_line_str(&rope, 2), "e f");
        assert_eq!(rope_line_str(&rope, 3), "g h");
        assert_eq!(rope_line_str(&rope, 4), "TAIL");
    }

    /// `gq` over the last row with rows above it: the splice swallows the
    /// newline before `top` rather than doubling or dropping a terminator.
    #[test]
    fn reflow_rows_last_row_keeps_preceding_separator() {
        let options = Options {
            textwidth: 4,
            ..Options::default()
        };
        let mut ed = Editor::new(
            View::from_str("KEEP\na b c d e"),
            DefaultHost::new(),
            options,
        );
        reflow_rows(&mut ed, 1, 1);
        let rope = ed.buffer().rope();
        assert_eq!(rope_line_str(&rope, 0), "KEEP");
        assert_eq!(rope_line_str(&rope, 1), "a b");
        assert_eq!(rope_line_str(&rope, 2), "c d");
        assert_eq!(rope_line_str(&rope, 3), "e");
    }

    /// Whole-buffer `gq` (top 0, bot the only row): no preceding separator to
    /// steal.
    #[test]
    fn reflow_rows_whole_buffer() {
        let options = Options {
            textwidth: 4,
            ..Options::default()
        };
        let mut ed = Editor::new(View::from_str("a b c d e"), DefaultHost::new(), options);
        reflow_rows(&mut ed, 0, 0);
        let rope = ed.buffer().rope();
        assert_eq!(rope_line_str(&rope, 0), "a b");
        assert_eq!(rope_line_str(&rope, 1), "c d");
        assert_eq!(rope_line_str(&rope, 2), "e");
    }

    /// A trailing newline survives a whole-buffer reflow (phantom last row).
    #[test]
    fn reflow_rows_preserves_trailing_newline() {
        let options = Options {
            textwidth: 4,
            ..Options::default()
        };
        let mut ed = Editor::new(View::from_str("a b c d e\n"), DefaultHost::new(), options);
        reflow_rows(&mut ed, 0, 0);
        let rope = ed.buffer().rope();
        assert_eq!(rope_line_str(&rope, 0), "a b");
        assert_eq!(rope_line_str(&rope, 1), "c d");
        assert_eq!(rope_line_str(&rope, 2), "e");
        assert_eq!(rope_line_str(&rope, 3), "");
    }

    // ── greedy_wrap whitespace preservation ───────────────────────────────────

    fn mk(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|s| s.to_string()).collect()
    }

    /// `textwidth` / `tabstop` with `'autoindent'` on and `'noexpandtab'`, vim's
    /// defaults.
    fn ai(width: usize, tabstop: usize) -> WrapOpts {
        WrapOpts {
            width,
            tabstop,
            autoindent: true,
            expandtab: false,
        }
    }

    /// nvim: `gqq` with `textwidth=79` on `"aaa  bbb   ccc"` leaves it alone —
    /// the interior runs are not squeezed.
    #[test]
    fn greedy_wrap_preserves_interior_runs_when_within_width() {
        assert_eq!(
            greedy_wrap(&mk(&["aaa  bbb   ccc"]), ai(79, 8)),
            mk(&["aaa  bbb   ccc"])
        );
    }

    /// nvim: `gqq` with `textwidth=10` keeps the interior gaps and drops only
    /// the gap immediately before a break.
    #[test]
    fn greedy_wrap_keeps_interior_gap_drops_gap_before_break() {
        assert_eq!(
            greedy_wrap(&mk(&["aaa  bbb   ccc  ddd  eee"]), ai(10, 8)),
            mk(&["aaa  bbb", "ccc  ddd", "eee"])
        );
    }

    /// nvim `do_join` semantics: a line break becomes a single space when the
    /// previous line ends in a non-whitespace char, and no space when it already
    /// ends in whitespace; the next line's leading whitespace is dropped.
    #[test]
    fn greedy_wrap_joins_multiline_paragraph() {
        assert_eq!(
            greedy_wrap(&mk(&["aaa  bbb", "ccc  ddd"]), ai(10, 8)),
            mk(&["aaa  bbb", "ccc  ddd"])
        );
        assert_eq!(
            greedy_wrap(&mk(&["aaa  ", "bbb  ccc"]), ai(40, 8)),
            mk(&["aaa  bbb  ccc"])
        );
        assert_eq!(
            greedy_wrap(&mk(&["aaa", "   bbb ccc"]), ai(40, 8)),
            mk(&["aaa bbb ccc"])
        );
    }

    /// The first line's leading whitespace is the paragraph leader, re-emitted
    /// on every wrapped line.
    #[test]
    fn greedy_wrap_reemits_leader_on_continuation_lines() {
        assert_eq!(
            greedy_wrap(&mk(&["   aaa  bbb", "ccc"]), ai(10, 8)),
            mk(&["   aaa", "   bbb ccc"])
        );
    }

    /// Trailing whitespace after the last word survives on the last line.
    #[test]
    fn greedy_wrap_preserves_trailing_whitespace() {
        assert_eq!(
            greedy_wrap(&mk(&["aaa  bbb  ccc   "]), ai(10, 8)),
            mk(&["aaa  bbb", "ccc   "])
        );
    }

    /// A word longer than `width` lands on its own line, overflowing.
    #[test]
    fn greedy_wrap_single_long_word_overflows_unchanged() {
        assert_eq!(
            greedy_wrap(&mk(&["supercalifragilistic"]), ai(10, 8)),
            mk(&["supercalifragilistic"])
        );
        assert_eq!(
            greedy_wrap(&mk(&["aaa supercalifragilistic bbb"]), ai(10, 8)),
            mk(&["aaa", "supercalifragilistic", "bbb"])
        );
    }

    /// Tabs count as `tabstop` for the wrap column but are preserved verbatim.
    #[test]
    fn greedy_wrap_tab_counts_tabstop_and_is_preserved() {
        assert_eq!(
            greedy_wrap(&mk(&["aaa\tbbb ccc ddd"]), ai(10, 8)),
            mk(&["aaa", "bbb ccc", "ddd"])
        );
        assert_eq!(
            greedy_wrap(&mk(&["aa\tbb cc"]), ai(40, 8)),
            mk(&["aa\tbb cc"])
        );
    }

    /// Blank lines are paragraph separators and survive verbatim.
    #[test]
    fn greedy_wrap_preserves_blank_line_separators() {
        assert_eq!(
            greedy_wrap(&mk(&["aaa  bbb", "", "ccc  ddd"]), ai(10, 8)),
            mk(&["aaa  bbb", "", "ccc  ddd"])
        );
    }

    // ── reflow_keep_cursor (gw cursor mapping) ────────────────────────────────

    /// Cursor on a word char maps to the same char in the wrapped output.
    #[test]
    fn reflow_keep_cursor_preserves_word_char() {
        // 0-based col 8 = 't' of "three"; "three" starts the second wrapped line.
        let before = mk(&["one two three four five"]);
        let after = mk(&["one two", "three four", "five"]);
        assert_eq!(
            reflow_keep_cursor(0, 0, 8, &before, &after, ai(10, 8)),
            (1, 0)
        );
    }

    /// Cursor on a gap that was dropped at a break clamps to the last surviving
    /// char before it (nvim clamps to the end of the previous line).
    #[test]
    fn reflow_keep_cursor_clamps_dropped_gap_to_previous_line() {
        // 0-based col 9 is a space in the dropped "   " gap before "ccc".
        let before = mk(&["aaa  bbb   ccc  ddd  eee"]);
        let after = mk(&["aaa  bbb", "ccc  ddd", "eee"]);
        assert_eq!(
            reflow_keep_cursor(0, 0, 9, &before, &after, ai(10, 8)),
            (0, 7)
        );
    }
}
