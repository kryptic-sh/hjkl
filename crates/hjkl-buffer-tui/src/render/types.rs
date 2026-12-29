//! Input configuration types and style resolver trait for buffer rendering.

use ratatui::style::Style;

/// Resolves an opaque [`hjkl_buffer::Span::style`] id to a real ratatui
/// style. The buffer doesn't know about colours; the host (sqeel-vim
/// or any future user) keeps a lookup table.
pub trait StyleResolver {
    fn resolve(&self, style_id: u32) -> Style;
}

/// Convenience impl so simple closures can drive the renderer.
impl<F: Fn(u32) -> Style> StyleResolver for F {
    fn resolve(&self, style_id: u32) -> Style {
        self(style_id)
    }
}

/// `(base_row, covered)` — engine-computed search match byte-ranges for the
/// rows repopulated this frame, where `covered[i]` holds the ranges for
/// absolute doc row `base_row + i`. See [`BufferView::search_ranges`](super::BufferView::search_ranges).
pub type SearchRanges<'a> = (usize, &'a [Vec<(usize, usize)>]);

/// Diff-mode filler plan for one window ([`BufferView::diff_filler`](super::BufferView::diff_filler)).
#[derive(Debug, Clone, Default)]
pub struct DiffFiller {
    /// Sorted `(before_doc_row, count)`: paint `count` filler rows immediately
    /// above `before_doc_row`. An entry keyed at `total_rows` is trailing
    /// filler painted after the last real line. At most one entry per row.
    pub before: Vec<(usize, usize)>,
    /// Background style for filler rows (vim `DiffDelete`).
    pub style: Style,
}

impl DiffFiller {
    /// Filler-row count to paint immediately above `doc_row`.
    pub(super) fn count_before(&self, doc_row: usize) -> usize {
        self.before
            .binary_search_by_key(&doc_row, |&(b, _)| b)
            .map_or(0, |i| self.before[i].1)
    }

    /// Screen-row offset (relative to the viewport top) of real line `doc_row`
    /// when rendering from `top_row`, accounting for all filler rows painted at
    /// or above it: `(doc_row - top_row) + Σ count_before(b)` for
    /// `top_row ≤ b ≤ doc_row`. Mirrors the renderer's accumulation so hosts can
    /// place the cursor / overlays on the correct screen row. Returns `0` if
    /// `doc_row < top_row`.
    pub fn screen_offset(&self, top_row: usize, doc_row: usize) -> usize {
        if doc_row < top_row {
            return 0;
        }
        let filler: usize = self
            .before
            .iter()
            .filter(|&&(b, _)| b >= top_row && b <= doc_row)
            .map(|&(_, c)| c)
            .sum();
        (doc_row - top_row) + filler
    }
}

/// One screen row in a boxed-blame layout ([`BufferView::blame_plan`](super::BufferView::blame_plan)).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlameRow {
    /// A real buffer row painted at this screen line.
    Buffer(usize),
    /// Box top border with a commit title rendered into it.
    BorderTop(String),
    /// Box bottom border (plain rule).
    BorderBottom,
}

/// Controls what numbers are rendered in the gutter.
///
/// Matches vim's `:set number` / `:set relativenumber` combinations.
#[derive(Debug, Clone, Copy, Default)]
pub enum GutterNumbers {
    /// No line numbers — gutter cells painted blank (still occupies width).
    None,
    /// 1-based absolute row numbers (current default).
    #[default]
    Absolute,
    /// Offset from `cursor_row` for non-cursor rows; cursor row shows `0`.
    Relative { cursor_row: usize },
    /// Vim's `nu+rnu`: cursor row shows its absolute number, others show
    /// offset from `cursor_row`.
    Hybrid { cursor_row: usize },
}

/// Configuration for the line-number gutter rendered to the left of
/// the text area. `width` is the number-column cell count reserved
/// (including any trailing spacer); the renderer right-aligns the
/// 1-based row number into the leftmost `width - 1` cells.
///
/// `sign_column_width` reserves cells to the LEFT of the number column
/// for sign chars (LSP diagnostics, git diff markers). The sign column
/// is a dedicated strip separate from the number column: vim/neovim
/// convention is `[ sign | number_padded | spacer | text ]`. When
/// `sign_column_width == 0` the layout collapses to
/// `[ number_padded | spacer | text ]`.
///
/// `line_offset` is added to the displayed line number, so a host
/// rendering a windowed view of a larger document (e.g. picker preview
/// of a 7000-line buffer) can show the original line numbers instead
/// of starting at 1. Only applied in `Absolute` mode.
#[derive(Debug, Clone, Copy, Default)]
pub struct Gutter {
    /// Width of the number column (digits + 1 trailing spacer). Does NOT
    /// include `sign_column_width`.
    pub width: u16,
    pub style: Style,
    pub line_offset: usize,
    /// What kind of numbers to render. Defaults to `Absolute`.
    pub numbers: GutterNumbers,
    /// Width of the dedicated sign column to the left of the number column.
    /// Typically 0 (no signs) or 1 (one sign char per row). Signs are
    /// painted in `area.x .. area.x + sign_column_width`; numbers are
    /// painted in `area.x + sign_column_width .. area.x + sign_column_width + width`.
    pub sign_column_width: u16,
    /// Width of the fold-indicator column, painted to the RIGHT of the
    /// number column and LEFT of the text (`[sign][number][fold][text]`,
    /// matching the cursor/overlay geometry which reserves
    /// `sign_column_width + fold_column_width` of extra gutter). Typically
    /// 0 (no fold cue) or 1. The renderer paints an open/closed fold glyph
    /// per row into this column; `0` collapses it entirely.
    pub fold_column_width: u16,
}

/// Single-cell marker painted into the leftmost gutter column for a
/// document row. Used by hosts to surface LSP diagnostics, git diff
/// signs, etc. Higher `priority` wins when multiple signs land on
/// the same row.
#[derive(Debug, Clone, Copy)]
pub struct Sign {
    pub row: usize,
    pub ch: char,
    pub style: Style,
    pub priority: u8,
}

/// Render-time substitution that hides a byte range and paints
/// `replacement` in its place. The buffer's content stays unchanged;
/// only the rendered cells differ. Used by hosts to pretty-print
/// URLs, conceal markdown markers, etc.
#[derive(Debug, Clone)]
pub struct Conceal {
    pub row: usize,
    pub start_byte: usize,
    pub end_byte: usize,
    pub replacement: String,
}

/// A char-column range on a document row that should be styled with an
/// overlay (e.g. an underline for LSP diagnostics). Applied in a
/// post-paint pass so it composes on top of syntax and selection colours.
///
/// Added in 0.5.0 for LSP diagnostic inline rendering.
#[derive(Debug, Clone, Copy)]
pub struct DiagOverlay {
    /// 0-based document row.
    pub row: usize,
    /// 0-based start char-column (inclusive).
    pub col_start: usize,
    /// 0-based end char-column (exclusive).
    pub col_end: usize,
    /// Style applied to cells in `[col_start, col_end)`.
    pub style: Style,
}

/// End-of-line virtual text (e.g. inline git blame). Painted in the trailing
/// cells of `row` after its real text, in `style`, with a 2-column gap. Purely
/// decorative — occupies no buffer bytes and never affects cursor motion or
/// layout. Truncated at the right edge of the text area; skipped when the row's
/// text already fills the width.
#[derive(Debug, Clone)]
pub struct EolHint {
    /// 0-based document row the hint trails.
    pub row: usize,
    /// The virtual text to paint (already formatted by the host).
    pub text: String,
    /// Style for the hint cells (typically a dimmed fg).
    pub style: Style,
}
