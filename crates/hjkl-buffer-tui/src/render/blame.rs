//! Boxed-blame frame layout rendering.

use ratatui::buffer::Buffer as TermBuffer;
use ratatui::layout::Rect;

use super::gutter::signs_sorted_by_row;
use super::{
    BlameRow,
    BufferView,
    Conceal,
    StyleResolver,
};

/// Left-frame width reserved by the boxed-blame layout (the `│`/`┌`/`└`
/// column). The host adds this when computing the cursor's screen column.
pub const BLAME_BOX_FRAME_LEFT: u16 = 1;

impl<R: StyleResolver> BufferView<'_, R> {
    /// Render the boxed-blame plan: one screen row per [`BlameRow`]. Buffer
    /// rows paint the buffer line (gutter + syntax/selection/search) framed by
    /// `│` sides; border rows draw the box top (with commit title) / bottom.
    /// `Wrap::None` only — blame mode requires it.
    pub(super) fn render_blame_plan(
        &self,
        area: Rect,
        term_buf: &mut TermBuffer,
        plan: &[BlameRow],
    ) {
        let viewport = *self.viewport;
        let top_col = viewport.top_col;
        let cursor = self.buffer.cursor();
        let folds = self
            .folds_override
            .map_or_else(|| self.buffer.folds(), <[hjkl_buffer::Fold]>::to_vec);
        let signs_by_row = signs_sorted_by_row(self.signs);
        let rope = self.buffer.rope();
        let frame_x = area.x;
        let right_x = area.x + area.width.saturating_sub(1);
        // Inner region after the left frame column.
        let inner = Rect {
            x: area.x + BLAME_BOX_FRAME_LEFT,
            y: area.y,
            width: area.width.saturating_sub(BLAME_BOX_FRAME_LEFT + 1), // also drop right frame
            height: area.height,
        };
        let gutter_total = self
            .gutter
            .map_or(0, |g| g.sign_column_width + g.width + g.fold_column_width);
        let text_area = Rect {
            x: inner.x.saturating_add(gutter_total),
            y: inner.y,
            width: inner.width.saturating_sub(gutter_total),
            height: inner.height,
        };

        let border_style = self.non_text_style;
        let title_style = self
            .non_text_style
            .add_modifier(ratatui::style::Modifier::BOLD);

        for (sr, item) in plan.iter().enumerate().take(area.height as usize) {
            let screen_row = sr as u16;
            let y = area.y + screen_row;
            match item {
                BlameRow::Buffer(dr) => {
                    let dr = *dr;
                    if dr >= rope.len_lines() {
                        // Stale host plan (buffer shrank since it was built):
                        // never index past the rope snapshot.
                        continue;
                    }
                    let line_owned = hjkl_buffer::rope_line_str(&rope, dr);
                    let line: &str = line_owned.as_str();
                    let row_spans = self.spans.get(dr).map_or(&[][..], Vec::as_slice);
                    let tab_width = self.viewport.effective_tab_width();
                    let sel_range = self
                        .selection
                        .and_then(|s| s.row_span_on(dr, line, tab_width));
                    let is_cursor_row = dr == cursor.row;
                    if let Some(gutter) = self.gutter {
                        self.paint_gutter(term_buf, inner, screen_row, dr, gutter);
                        self.paint_signs(term_buf, inner, screen_row, dr, gutter, &signs_by_row);
                        self.paint_fold_column(term_buf, inner, screen_row, dr, gutter, &folds);
                    }
                    let search_ranges = self.row_search_ranges(dr, line);
                    let row_conceals: Vec<&Conceal> = {
                        let mut v: Vec<&Conceal> =
                            self.conceals.iter().filter(|c| c.row == dr).collect();
                        v.sort_by_key(|c| c.start_byte);
                        v
                    };
                    self.paint_row(
                        term_buf,
                        text_area,
                        screen_row,
                        line,
                        row_spans,
                        sel_range,
                        &search_ranges,
                        is_cursor_row,
                        cursor.col,
                        top_col,
                        usize::MAX,
                        true,
                        &row_conceals,
                    );
                    // Side frame borders.
                    if let Some(cell) = term_buf.cell_mut((frame_x, y)) {
                        cell.set_char('\u{2502}'); // │
                        cell.set_style(border_style);
                    }
                    if let Some(cell) = term_buf.cell_mut((right_x, y)) {
                        cell.set_char('\u{2502}');
                        cell.set_style(border_style);
                    }
                }
                BlameRow::BorderTop(_) | BlameRow::BorderBottom => {
                    let (lc, rc) = match item {
                        BlameRow::BorderTop(_) => ('\u{250c}', '\u{2510}'), // ┌ ┐
                        _ => ('\u{2514}', '\u{2518}'),                      // └ ┘
                    };
                    for x in frame_x..=right_x {
                        if let Some(cell) = term_buf.cell_mut((x, y)) {
                            let ch = if x == frame_x {
                                lc
                            } else if x == right_x {
                                rc
                            } else {
                                '\u{2500}' // ─
                            };
                            cell.set_char(ch);
                            cell.set_style(border_style);
                        }
                    }
                    if let BlameRow::BorderTop(title) = item {
                        // Lay " title " over the rule, after the corner + one ─.
                        let label = format!(" {title} ");
                        let start = frame_x + 2;
                        for (i, ch) in label.chars().enumerate() {
                            let x = start + i as u16;
                            if x >= right_x {
                                break;
                            }
                            if let Some(cell) = term_buf.cell_mut((x, y)) {
                                cell.set_char(ch);
                                cell.set_style(title_style);
                            }
                        }
                    }
                }
            }
        }
    }
}
