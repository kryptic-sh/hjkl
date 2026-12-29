//! Single-row cell painting, conceal handling, and layered span style resolution.

use ratatui::buffer::Buffer as TermBuffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use unicode_width::UnicodeWidthChar;

use super::{
    BufferView,
    Conceal,
    StyleResolver,
};

/// Map a C0/C1 control character or DEL to a printable, single-width glyph so
/// raw terminal escape sequences embedded in a file (e.g. `ESC`, OSC 52
/// clipboard writes, title-spoofing) can never reach the terminal when the
/// buffer is rendered. Tabs are handled separately by the caller and pass
/// through unchanged; all other (printable) characters are returned as-is.
///
/// C0 controls map to the Unicode "Control Pictures" block (U+2400..=U+241F),
/// DEL to U+2421 (␡). Both are width-1 — matching the `ch.width().unwrap_or(1)`
/// the width calculation already assigns to control chars — so no column or
/// cursor math shifts. C1 controls (0x80..=0x9F) have no picture glyph and fall
/// back to the replacement character.
pub(super) fn sanitize_control(ch: char) -> char {
    match ch {
        '\t' => ch,
        '\0'..='\u{1f}' => char::from_u32(0x2400 + ch as u32).unwrap_or('\u{fffd}'),
        '\u{7f}' => '\u{2421}',
        '\u{80}'..='\u{9f}' => '\u{fffd}',
        _ => ch,
    }
}

impl<R: StyleResolver> BufferView<'_, R> {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn paint_row(
        &self,
        term_buf: &mut TermBuffer,
        area: Rect,
        screen_row: u16,
        line: &str,
        row_spans: &[hjkl_buffer::Span],
        sel_range: hjkl_buffer::RowSpan,
        search_ranges: &[(usize, usize)],
        is_cursor_row: bool,
        cursor_col: usize,
        seg_start: usize,
        seg_end: usize,
        is_last_segment: bool,
        conceals: &[&Conceal],
    ) {
        let y = area.y + screen_row;
        let mut screen_x = area.x;
        let row_end_x = area.x + area.width;

        // Paint cursor-line bg across the whole row first so empty
        // trailing cells inherit the highlight (matches vim's
        // cursorline). Selection / cursor cells overwrite below.
        if is_cursor_row && self.cursor_line_bg != Style::default() {
            for x in area.x..row_end_x {
                if let Some(cell) = term_buf.cell_mut((x, y)) {
                    cell.set_style(self.cursor_line_bg);
                }
            }
        }

        // Tab width for `\t` expansion — host publishes via
        // `Viewport::tab_width` (driven by engine's `:set tabstop`).
        // `effective_tab_width` falls back to 4 when unset.
        let tab_width = self.viewport.effective_tab_width();

        // Precompute trailing-whitespace boundary for `:set list` trail rendering.
        // `trail_byte_start` is the byte index of the first trailing space/tab
        // at the end of the line. Bytes at or past this index are "trailing".
        let trail_byte_start: usize = if self.listchars.is_some() {
            line.trim_end_matches([' ', '\t']).len()
        } else {
            line.len()
        };

        let mut byte_offset: usize = 0;
        let mut line_col: usize = 0;
        // Reused across every cell in this row so `resolve_span_style` refills
        // and sorts the SAME allocation instead of allocating a Vec per cell.
        let mut span_scratch: Vec<&hjkl_buffer::Span> = Vec::new();

        // The bg a block span paints across this row: a MULTI-ROW span
        // covering the row's end (a markdown fenced code block, a multi-line
        // string), which the span table marks by ending one byte past the
        // row's content — so resolving at `line.len()` finds exactly those.
        // `None` when this row is not inside one.
        let block_bg = self
            .resolve_span_style(row_spans, line.len(), &mut span_scratch, None)
            .and_then(|s| s.bg);
        // On the cursor row the cursorline owns the row, so that colour is
        // dropped from every span carrying it — including NARROW ones. A
        // fence line needs this: markdown captures its ``` as
        // `@markup.raw.block` a second time, as a span covering just those
        // three characters, so without this they keep painting the block tint
        // over the cursorline. A bg span in any OTHER colour — a hex-colour
        // swatch, a TODO marker — is untouched and still paints.
        let drop_bg = if is_cursor_row && self.cursor_line_bg.bg.is_some() {
            block_bg
        } else {
            None
        };
        let mut chars_iter = line.chars().enumerate();
        while let Some((col_idx, ch)) = chars_iter.next() {
            let ch_byte_len = ch.len_utf8();
            if col_idx >= seg_end {
                break;
            }
            // If a conceal starts at this byte, paint the replacement
            // text (using this cell's style) and skip the rest of the
            // concealed range. Cursor / selection / search highlights
            // still attribute to the original char positions.
            if let Some(conc) = conceals.iter().find(|c| c.start_byte == byte_offset) {
                if col_idx >= seg_start {
                    let mut style = if is_cursor_row {
                        self.cursor_line_bg
                    } else {
                        self.background
                    };
                    if let Some(span_style) =
                        self.resolve_span_style(row_spans, byte_offset, &mut span_scratch, drop_bg)
                    {
                        style = style.patch(span_style);
                    }
                    for rch in conc.replacement.chars() {
                        let rwidth = rch.width().unwrap_or(1) as u16;
                        if screen_x + rwidth > row_end_x {
                            break;
                        }
                        if let Some(cell) = term_buf.cell_mut((screen_x, y)) {
                            cell.set_char(rch);
                            cell.set_style(style);
                        }
                        screen_x += rwidth;
                    }
                }
                // Advance byte_offset / chars iter past the concealed
                // range without painting the original cells.
                let mut consumed = ch_byte_len;
                byte_offset += ch_byte_len;
                while byte_offset < conc.end_byte {
                    let Some((_, next_ch)) = chars_iter.next() else {
                        break;
                    };
                    consumed += next_ch.len_utf8();
                    byte_offset = byte_offset.saturating_add(next_ch.len_utf8());
                }
                let _ = consumed;
                continue;
            }
            // Visible cell count: tabs expand to the next tab_width stop
            // based on `line_col` (visible column in the *line*, not the
            // segment), so a tab at line column 0 paints tab_width cells
            // and a tab at line column 3 paints 1 cell.
            let visible_width = if ch == '\t' {
                tab_width - (line_col % tab_width)
            } else {
                ch.width().unwrap_or(1)
            };
            // Skip chars to the left of the segment start (horizontal
            // scroll for `Wrap::None`, segment offset for wrap modes).
            if col_idx < seg_start {
                line_col += visible_width;
                byte_offset += ch_byte_len;
                continue;
            }
            // Stop when we run out of horizontal room.
            let width = visible_width as u16;
            if screen_x + width > row_end_x {
                break;
            }

            // Resolve final style for this cell.
            let mut style = if is_cursor_row {
                self.cursor_line_bg
            } else {
                self.background
            };
            if let Some(span_style) =
                self.resolve_span_style(row_spans, byte_offset, &mut span_scratch, drop_bg)
            {
                style = style.patch(span_style);
            }
            // Search bg first, then selection bg — so when a visual
            // selection covers a search match, the selection wins
            // (last patch overwrites the bg field).
            if self.search_bg != Style::default()
                && search_ranges
                    .iter()
                    .any(|&(s, e)| col_idx >= s && col_idx < e)
            {
                style = style.patch(self.search_bg);
            }
            if let Some((lo, hi)) = sel_range
                && col_idx >= lo
                && col_idx <= hi
            {
                style = style.patch(self.selection_bg);
            }
            if is_cursor_row && col_idx == cursor_col {
                style = style.patch(self.cursor_style);
            }

            if ch == '\t' {
                // Paint tab expansion. When `:set list` is on, substitute
                // the leading cell with `tab_lead` and fill cells with
                // `tab_fill` (or spaces when tab_fill is None).
                if let Some(lc) = self.listchars {
                    // tab_lead occupies the first cell
                    if let Some(cell) = term_buf.cell_mut((screen_x, y)) {
                        cell.set_char(lc.tab_lead);
                        cell.set_style(style);
                    }
                    let fill_ch = lc.tab_fill.unwrap_or(' ');
                    for k in 1..width {
                        if let Some(cell) = term_buf.cell_mut((screen_x + k, y)) {
                            cell.set_char(fill_ch);
                            cell.set_style(style);
                        }
                    }
                } else {
                    // Default: paint tab as `visible_width` space cells carrying
                    // the resolved style — tab/text bg/cursor-line bg all paint
                    // through the expansion.
                    for k in 0..width {
                        if let Some(cell) = term_buf.cell_mut((screen_x + k, y)) {
                            cell.set_char(' ');
                            cell.set_style(style);
                        }
                    }
                }
            } else if let Some(lc) = self.listchars {
                // Listchars substitutions for non-tab characters.
                let display_ch = if ch == '\u{00a0}' {
                    // Non-breaking space
                    lc.nbsp.unwrap_or(ch)
                } else if ch == ' ' {
                    let is_trailing = byte_offset >= trail_byte_start;
                    if is_trailing {
                        lc.trail.or(lc.space).unwrap_or(ch)
                    } else {
                        lc.space.unwrap_or(ch)
                    }
                } else {
                    ch
                };
                if let Some(cell) = term_buf.cell_mut((screen_x, y)) {
                    cell.set_char(sanitize_control(display_ch));
                    cell.set_style(style);
                }
            } else if let Some(cell) = term_buf.cell_mut((screen_x, y)) {
                cell.set_char(sanitize_control(ch));
                cell.set_style(style);
            }
            screen_x += width;
            line_col += visible_width;
            byte_offset += ch_byte_len;
        }

        // Block-bg fill: a block span tints the REST of the row, not just
        // its text. Span tables mark a MULTI-ROW span covering this row's end
        // by recording one byte past the row's content (see
        // `hjkl_syntax::row_local_end`), which is what resolving at
        // `line.len()` picks out — a span confined to this row does not
        // contain that byte and does not fill. Without this a markdown code
        // block's tint stops at each line's last char (and skips blank lines
        // inside the block entirely) instead of reading as one block. Skipped
        // on the cursor row, where the cursorline bg painted above owns it.
        if drop_bg.is_none()
            && screen_x < row_end_x
            && let Some(bg) = block_bg
        {
            let fill = Style::default().bg(bg);
            for x in screen_x..row_end_x {
                if let Some(cell) = term_buf.cell_mut((x, y)) {
                    cell.set_style(cell.style().patch(fill));
                }
            }
        }

        // When `:set list` is on and `eol` is configured, paint the EOL marker
        // immediately after the last character on the last segment.
        if is_last_segment
            && let Some(lc) = self.listchars
            && let Some(eol_ch) = lc.eol
            && screen_x < row_end_x
            && let Some(cell) = term_buf.cell_mut((screen_x, y))
        {
            cell.set_char(eol_ch);
            cell.set_style(Style::default());
            screen_x += 1;
        }
        let _ = screen_x; // consumed by eol branch above; not used further

        // Empty-line selection placeholder. Without this, an empty row
        // covered by a v/V/Ctrl-V selection paints zero cells — the user
        // loses the visible marker that the row is part of the range.
        //
        // For Char/Line selections, `hi == usize::MAX` (the "whole row"
        // sentinel from `Selection::row_span`); paint a single ' ' cell
        // at col 0 — matches Neovim's marker on otherwise-empty rows.
        //
        // For Block selections, `hi` is bounded by the block's right
        // column; paint cols `lo..=hi` so the block stays visually
        // rectangular even where rows have no chars (also matches
        // Neovim).
        //
        // Layered before the cursor-EOL placeholder so the terminal
        // cursor still wins visually.
        if let Some((lo, hi)) = sel_range
            && is_last_segment
            && line.chars().count() <= seg_start
        {
            let (start_col, end_col) = if hi == usize::MAX { (0, 0) } else { (lo, hi) };
            for col in start_col..=end_col {
                // Compare in usize before casting: `col as u16` truncates for
                // block selections on >64K-char columns, which would wrap
                // `pad_x` back inside the row and defeat the bounds check.
                if col >= area.width as usize {
                    break;
                }
                let pad_x = area.x + col as u16;
                if let Some(cell) = term_buf.cell_mut((pad_x, y)) {
                    let prev = cell.style();
                    cell.set_char(' ');
                    cell.set_style(prev.patch(self.selection_bg));
                }
            }
        }

        // If the cursor sits at end-of-line (insert / past-end mode),
        // paint a single REVERSED placeholder cell so it stays visible.
        // Only on the last segment of a wrapped row — earlier segments
        // can't host the past-end cursor.
        if is_cursor_row
            && is_last_segment
            && cursor_col >= line.chars().count()
            && cursor_col >= seg_start
        {
            // Compare in usize before casting: on a >64K-char line the u16
            // cast truncates, painting a phantom cursor cell mid-row (and
            // overflowing `area.x + …` in debug builds).
            //
            // `cursor_col` is a CHAR index and `seg_start` is too, but the
            // cell is measured in screen cells — map both through the same
            // tab expansion / wide-char accounting `paint_row` uses, so the
            // placeholder lands one cell past the painted text even when the
            // segment holds a wide char (a raw `cursor_col - seg_start`
            // counts the wide char once and paints over its second cell).
            let tab_width = self.viewport.effective_tab_width();
            let dx = hjkl_buffer::char_col_to_visual_col(line, cursor_col, tab_width)
                - hjkl_buffer::char_col_to_visual_col(line, seg_start, tab_width);
            if dx < area.width as usize
                && let Some(cell) = term_buf.cell_mut((area.x + dx as u16, y))
            {
                cell.set_char(' ');
                cell.set_style(self.cursor_line_bg.patch(self.cursor_style));
            }
        }
    }

    /// Resolve the final style for a byte by layering every span that
    /// contains it, broadest first and narrowest last. `Style::patch` keeps
    /// the broader span's fields when the narrower span doesn't override
    /// them, so a wide `@markup.raw.block` carrying just `bg = codeblock`
    /// shines through under a narrow `@keyword` carrying just `fg = mauve`,
    /// matching vim/Helix's layered hi-group model.
    ///
    /// Pre-0.6.1 behaviour was narrowest-wins-completely: only one span's
    /// style applied per byte, so broader-span backgrounds were dropped
    /// whenever a narrower foreground span overlapped them. That made it
    /// impossible to give markdown code blocks a tinted bg without also
    /// burdening every injected language's captures with the same bg.
    ///
    /// Hosts that want the old behaviour can ensure their narrower spans
    /// set every field explicitly — `Style::patch` only carries broader
    /// fields through `None` slots.
    ///
    /// `scratch` is a caller-owned reusable buffer (hoisted out of the
    /// per-cell paint loop): it is `clear()`ed, refilled with the overlapping
    /// spans, and sorted in place each call so no per-cell heap allocation
    /// happens. The filter predicate, the sort key (`Reverse` span width, a
    /// stable sort preserving `row_spans` order among equal widths), and the
    /// resulting layered style are identical to the old
    /// collect-into-fresh-Vec form.
    /// `drop_bg` suppresses one colour: every span resolving to that `bg`
    /// contributes only its other fields. The cursor row passes the row's
    /// block-tint colour so the cursorline bg wins over it, whatever span
    /// carries it — the wide code-block span AND the narrow one markdown puts
    /// on the fence's ``` — while a bg span in another colour (a hex-colour
    /// swatch, a TODO marker) still paints.
    fn resolve_span_style<'s>(
        &self,
        row_spans: &'s [hjkl_buffer::Span],
        byte_offset: usize,
        scratch: &mut Vec<&'s hjkl_buffer::Span>,
        drop_bg: Option<ratatui::style::Color>,
    ) -> Option<Style> {
        // Collect every span containing this byte, sorted broadest first.
        scratch.clear();
        scratch.extend(
            row_spans
                .iter()
                .filter(|s| byte_offset >= s.start_byte && byte_offset < s.end_byte),
        );
        if scratch.is_empty() {
            return None;
        }
        scratch.sort_by_key(|s| std::cmp::Reverse(s.end_byte.saturating_sub(s.start_byte)));
        let resolve = |s: &hjkl_buffer::Span| {
            let mut style = self.resolver.resolve(s.style);
            if drop_bg.is_some() && style.bg == drop_bg {
                style.bg = None;
            }
            style
        };
        let mut style = resolve(scratch[0]);
        for s in &scratch[1..] {
            style = style.patch(resolve(s));
        }
        Some(style)
    }
}
