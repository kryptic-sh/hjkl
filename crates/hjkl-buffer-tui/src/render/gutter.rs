//! Gutter column painting (line numbers, signs, and fold indicators).

use hjkl_buffer::sanitize_cell;
use ratatui::buffer::Buffer as TermBuffer;
use ratatui::layout::Rect;

use super::folds::fold_column_glyph;
use super::{
    BufferView,
    Gutter,
    GutterNumbers,
    Sign,
    StyleResolver,
};

thread_local! {
    /// Reusable gutter-label buffer. Same deal as [`LINE_SCRATCH`](super::LINE_SCRATCH): the number
    /// label is formatted into this instead of a fresh `String` per visible
    /// row, so steady-state frames allocate nothing for the gutter.
    static GUTTER_LABEL: std::cell::RefCell<String> =
        const { std::cell::RefCell::new(String::new()) };
}

/// Sort `signs` by row (stable: equal rows keep buffer order, so the
/// per-row `max_by_key(priority)` tie-break of "last wins" is preserved).
/// Per-frame precompute turns the per-row `O(S)` sign scan into an
/// `O(log S)` binary search.
pub(super) fn signs_sorted_by_row(signs: &[Sign]) -> Vec<&Sign> {
    let mut v: Vec<&Sign> = signs.iter().collect();
    v.sort_by_key(|s| s.row);
    v
}

impl<R: StyleResolver> BufferView<'_, R> {
    pub(super) fn paint_signs(
        &self,
        term_buf: &mut TermBuffer,
        area: Rect,
        screen_row: u16,
        doc_row: usize,
        gutter: Gutter,
        signs_by_row: &[&Sign],
    ) {
        // Only paint when a sign column is reserved.
        if gutter.sign_column_width == 0 {
            return;
        }
        let y = area.y + screen_row;
        let sign_x = area.x;
        // Fill sign column cells with blank first (gutter style bg).
        for x in sign_x..sign_x + gutter.sign_column_width {
            if let Some(cell) = term_buf.cell_mut((x, y)) {
                cell.set_char(' ');
                cell.set_style(self.background.patch(gutter.style));
            }
        }
        // Paint the highest-priority sign for this row in the leftmost cell.
        // `signs_by_row` is pre-sorted by row (stable), so the row's signs
        // form one contiguous run — binary search it instead of scanning the
        // whole list per row. `max_by_key` over the run keeps the original
        // "last max wins" tie-break because the stable sort preserves order.
        let start = signs_by_row.partition_point(|s| s.row < doc_row);
        let end = signs_by_row.partition_point(|s| s.row <= doc_row);
        let Some(sign) = signs_by_row[start..end].iter().max_by_key(|s| s.priority) else {
            return;
        };
        if let Some(cell) = term_buf.cell_mut((sign_x, y)) {
            cell.set_char(sanitize_cell(sign.ch));
            cell.set_style(sign.style);
        }
    }

    /// Paint a wrap-continuation gutter row: blank cells in the
    /// gutter style so the bg stays continuous, no line number.
    pub(super) fn paint_blank_gutter(
        &self,
        term_buf: &mut TermBuffer,
        area: Rect,
        screen_row: u16,
        gutter: Gutter,
    ) {
        let y = area.y + screen_row;
        let total = gutter.sign_column_width + gutter.width;
        for x in area.x..(area.x + total) {
            if let Some(cell) = term_buf.cell_mut((x, y)) {
                cell.set_char(' ');
                cell.set_style(self.background.patch(gutter.style));
            }
        }
    }

    pub(super) fn paint_gutter(
        &self,
        term_buf: &mut TermBuffer,
        area: Rect,
        screen_row: u16,
        doc_row: usize,
        gutter: Gutter,
    ) {
        let y = area.y + screen_row;
        // Number column starts after the sign column.
        let num_start = area.x + gutter.sign_column_width;
        // Total gutter cells in the number column, leaving one trailing spacer.
        let number_width = gutter.width.saturating_sub(1) as usize;

        // Compute the number to display based on the numbers mode. All three
        // numbered modes render it identically (right-aligned in
        // `number_width`); only the value differs.
        let number = match gutter.numbers {
            GutterNumbers::None => {
                // Blank — paint all number-column cells (including spacer) as spaces.
                for x in num_start..(num_start + gutter.width) {
                    if let Some(cell) = term_buf.cell_mut((x, y)) {
                        cell.set_char(' ');
                        cell.set_style(self.background.patch(gutter.style));
                    }
                }
                return;
            }
            GutterNumbers::Absolute => doc_row + 1 + gutter.line_offset,
            GutterNumbers::Relative { cursor_row } => {
                if doc_row == cursor_row {
                    0
                } else {
                    doc_row.abs_diff(cursor_row)
                }
            }
            GutterNumbers::Hybrid { cursor_row } => {
                if doc_row == cursor_row {
                    doc_row + 1 + gutter.line_offset
                } else {
                    doc_row.abs_diff(cursor_row)
                }
            }
        };

        // Format into the reused thread-local buffer rather than a fresh
        // `String` per row.
        GUTTER_LABEL.with_borrow_mut(|label| {
            use std::fmt::Write as _;
            label.clear();
            let _ = write!(label, "{number:>number_width$}");

            let mut x = num_start;
            for ch in label.chars() {
                if x >= num_start + gutter.width.saturating_sub(1) {
                    break;
                }
                if let Some(cell) = term_buf.cell_mut((x, y)) {
                    cell.set_char(ch);
                    cell.set_style(self.background.patch(gutter.style));
                }
                x = x.saturating_add(1);
            }
        });
        // Spacer cell — same gutter style so the background is
        // continuous when a bg colour is set.
        let spacer_x = num_start + gutter.width.saturating_sub(1);
        if let Some(cell) = term_buf.cell_mut((spacer_x, y)) {
            cell.set_char(' ');
            cell.set_style(self.background.patch(gutter.style));
        }
    }

    /// Paint the fold-indicator column for `doc_row`. The column sits to
    /// the RIGHT of the number column and LEFT of the text
    /// (`[sign][number][fold][text]`). One glyph per row:
    ///   `▸` closed fold start · `▾` open fold start ·
    ///   `│` open fold body · ` ` otherwise.
    /// No-op when `fold_column_width == 0`.
    pub(super) fn paint_fold_column(
        &self,
        term_buf: &mut TermBuffer,
        area: Rect,
        screen_row: u16,
        doc_row: usize,
        gutter: Gutter,
        folds: &[hjkl_buffer::Fold],
    ) {
        if gutter.fold_column_width == 0 {
            return;
        }
        let y = area.y + screen_row;
        let fold_x = area.x + gutter.sign_column_width + gutter.width;
        let glyph = fold_column_glyph(folds, doc_row);
        // Only the leftmost fold cell carries the glyph; any remaining
        // fold-column cells are blanked so the gutter bg stays continuous.
        for (i, x) in (fold_x..fold_x + gutter.fold_column_width).enumerate() {
            if let Some(cell) = term_buf.cell_mut((x, y)) {
                cell.set_char(if i == 0 { glyph } else { ' ' });
                cell.set_style(self.background.patch(gutter.style));
            }
        }
    }
}
