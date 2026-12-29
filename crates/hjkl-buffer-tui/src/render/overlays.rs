//! Search match range calculation and diff-filler row painting.

use ratatui::buffer::Buffer as TermBuffer;
use ratatui::layout::Rect;
use ratatui::style::Style;

use super::{
    BufferView,
    StyleResolver,
};

impl<R: StyleResolver> BufferView<'_, R> {
    /// Run the active search regex against `line` and return the
    /// charwise `(start_col, end_col_exclusive)` ranges that need
    /// the search bg painted. Empty when no pattern is set.
    ///
    /// Match scanning is the shared [`hjkl_buffer::search_match_ranges`]
    /// (byte ranges — the same helper the engine's `SearchState` cache and
    /// the app's quickfix-dock overlay use); only the byte→char-column
    /// conversion for cell painting is local.
    pub(super) fn row_search_ranges(&self, doc_row: usize, line: &str) -> Vec<(usize, usize)> {
        // Prefer the engine-computed cache when this row is inside the window
        // populated THIS frame (`base + i`): the cache stores exactly what
        // `search_match_ranges` produces, so the byte→char conversion below is
        // byte-for-byte identical either way. Rows outside the window (beyond
        // the populated viewport, or revealed by a fold) fall back to re-running
        // the regex — their cached ranges may be stale after an edit — so no
        // highlight is ever wrong or lost.
        let matches: std::borrow::Cow<'_, [(usize, usize)]> = match self
            .search_ranges
            .and_then(|(base, cov)| doc_row.checked_sub(base).and_then(|i| cov.get(i)))
        {
            Some(byte_ranges) => std::borrow::Cow::Borrowed(byte_ranges.as_slice()),
            None => {
                let Some(re) = self.search_pattern else {
                    return Vec::new();
                };
                std::borrow::Cow::Owned(hjkl_buffer::search_match_ranges(re, line))
            }
        };
        // Matches arrive byte-ascending and non-overlapping (`find_iter`), so a
        // single forward walk of `char_indices()` converts every boundary — the
        // cursor only ever moves right. `col` counts chars whose byte offset is
        // `< target`, i.e. `line[..target].chars().count()`, so a boundary that
        // lands exactly on a char start (or at EOL, where the iterator is
        // exhausted and `col` is the total char count) resolves identically to
        // the old per-match `line[..b].chars().count()` walk.
        let mut ranges = Vec::with_capacity(matches.len());
        let mut chars = line.char_indices().peekable();
        let mut col = 0usize;
        for &(s, e) in matches.iter() {
            while chars.peek().is_some_and(|&(b, _)| b < s) {
                chars.next();
                col += 1;
            }
            let start = col;
            while chars.peek().is_some_and(|&(b, _)| b < e) {
                chars.next();
                col += 1;
            }
            ranges.push((start, col));
        }
        ranges
    }

    /// Paint a diff-mode filler row (#250): blank the full row width (gutter +
    /// text) and tint it with `style`. Display-only — no doc row, no cursor.
    pub(super) fn paint_filler_row(
        &self,
        term_buf: &mut TermBuffer,
        area: Rect,
        screen_row: u16,
        style: Style,
    ) {
        let y = area.y + screen_row;
        for x in area.x..(area.x + area.width) {
            if let Some(cell) = term_buf.cell_mut((x, y)) {
                cell.set_char(' ');
                cell.set_style(style);
            }
        }
    }
}
