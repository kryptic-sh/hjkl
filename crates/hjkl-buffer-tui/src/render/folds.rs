//! Per-frame fold lookup index and fold-column glyph helpers.

/// Average two terminal colors channel-wise. Used to blend the fold-header bg
/// with the cursorline (or ghost-cursorline) bg when both land on the same
/// row, so the line reads as "fold AND cursor" instead of one overriding the
/// other. Falls back to the first color when either side isn't a concrete RGB
/// value (named/indexed colors can't be averaged meaningfully).
pub(super) fn mix_colors(
    a: ratatui::style::Color,
    b: ratatui::style::Color,
) -> ratatui::style::Color {
    use ratatui::style::Color;
    match (a, b) {
        (Color::Rgb(r1, g1, b1), Color::Rgb(r2, g2, b2)) => Color::Rgb(
            ((r1 as u16 + r2 as u16) / 2) as u8,
            ((g1 as u16 + g2 as u16) / 2) as u8,
            ((b1 as u16 + b2 as u16) / 2) as u8,
        ),
        _ => a,
    }
}

/// Glyph for the fold-indicator column at `doc_row`:
///   `▾` open fold start · `▸` closed fold start ·
///   `│` row inside an open fold body · ` ` no fold.
/// A row that is both an open-fold start and inside an outer open fold
/// still reads as a start (`▾`), matching vim's foldcolumn precedence.
pub(super) fn fold_column_glyph(folds: &[hjkl_buffer::Fold], doc_row: usize) -> char {
    let mut inside_open = false;
    let mut starts_here = false;
    let mut closed_starts_here = false;
    for f in folds {
        if f.start_row == doc_row {
            starts_here = true;
            closed_starts_here |= f.closed;
        }
        if !f.closed && doc_row > f.start_row && doc_row <= f.end_row {
            inside_open = true;
        }
    }
    if starts_here {
        if closed_starts_here { '▸' } else { '▾' }
    } else if inside_open {
        '│'
    } else {
        ' '
    }
}

/// Per-frame fold lookup index. The render loop used to scan the whole fold
/// list per visible row (`folds.iter().any(|f| f.hides(row))`, plus a
/// `.find()` for closed fold markers) — O(rows × F) per frame. This
/// precomputes both queries once per frame:
///
/// * `hidden` — the closed-fold interval union from the shared
///   `hjkl_buffer::FoldIndex`, merged into disjoint half-open `(start, end]`
///   ranges, so "is this row hidden" is a single binary search. Merging (not
///   just sorting) matters: nested folds would otherwise hide a row that a
///   later, shorter interval no longer covers.
/// * `marker_at` — the widest closed fold for each start row, so the marker's
///   skip extent matches the full same-start masking interval.
pub(super) struct FoldIndex {
    /// Merged, disjoint half-open intervals `(start, end]` covering rows
    /// hidden by at least one closed fold, sorted by `start`.
    hidden: hjkl_buffer::FoldIndex,
    /// Closed folds in canonical `(start_row ASC, end_row DESC)` order;
    /// `marker_at` selects the widest same-start fold.
    closed_by_start: Vec<hjkl_buffer::Fold>,
}

impl FoldIndex {
    pub(super) fn new(folds: &[hjkl_buffer::Fold]) -> Self {
        // Canonicalize before handing off to the shared FoldIndex, which
        // debug-asserts `(start_row ASC, end_row DESC)` order. This preserves
        // tolerance for arbitrarily ordered host-supplied `folds_override`.
        let mut sorted = folds.to_vec();
        sorted.sort_by_key(|f| (f.start_row, std::cmp::Reverse(f.end_row)));
        let closed_by_start: Vec<hjkl_buffer::Fold> =
            sorted.iter().copied().filter(|f| f.closed).collect();
        Self {
            hidden: hjkl_buffer::FoldIndex::new(&sorted),
            closed_by_start,
        }
    }

    /// True when `row` is hidden by a closed fold — the O(log F) twin of
    /// `folds.iter().any(|f| f.hides(row))`.
    pub(super) fn hidden_at(&self, row: usize) -> bool {
        self.hidden.hides_row(row)
    }
    /// The widest closed fold whose `start_row == row`, so its marker skips the
    /// complete same-start masking interval.
    pub(super) fn marker_at(&self, row: usize) -> Option<hjkl_buffer::Fold> {
        let start = self.closed_by_start.partition_point(|f| f.start_row < row);
        let end = self.closed_by_start.partition_point(|f| f.start_row <= row);
        self.closed_by_start[start..end]
            .iter()
            .copied()
            .max_by_key(|f| f.end_row)
    }
}
