//! Direct cell-write `ratatui::widgets::Widget` for [`hjkl_buffer::View`].
//!
//! ## Render path
//!
//! [`BufferView`] implements
//! `ratatui::widgets::Widget`. The widget is **single-pass** — text,
//! selection, gutter signs, and styled spans all paint together. There is
//! no separate `Paragraph` or layout step. Writes one cell at a time so
//! syntax span fg, cursor-line bg, cursor cell REVERSED, and selection bg
//! layer in a single pass without the grapheme / wrap machinery `Paragraph`
//! does.
//!
//! Caller wraps a `&View` in [`BufferView`], hands it the style table
//! that resolves opaque [`hjkl_buffer::Span`] style ids to real ratatui styles
//! via a [`StyleResolver`], and renders into a `ratatui::Frame`.
//!
//! ## StyleResolver hooks
//!
//! The [`StyleResolver`] trait is the host's bridge from opaque `u32` style
//! ids (stored in [`hjkl_buffer::Span::style`]) to real `ratatui::style::Style`
//! values. Implement it against your own theme. A convenience blanket impl
//! exists for closures `Fn(u32) -> Style`.

use ratatui::buffer::Buffer as TermBuffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::widgets::Widget;
use unicode_width::UnicodeWidthChar;

use hjkl_buffer::wrap::wrap_segments;
use hjkl_buffer::{
    Selection,
    Span,
    View,
    Viewport,
    Wrap,
};

thread_local! {
    /// Reusable per-frame line buffers. `String::clear()` retains each buffer's
    /// capacity, so steady-state frames allocate nothing; a fresh `Vec` is only
    /// built on the very first frame (or after a `take` that never came back).
    static LINE_SCRATCH: std::cell::RefCell<Vec<String>> =
        const { std::cell::RefCell::new(Vec::new()) };

    /// Reusable gutter-label buffer. Same deal as [`LINE_SCRATCH`]: the number
    /// label is formatted into this instead of a fresh `String` per visible
    /// row, so steady-state frames allocate nothing for the gutter.
    static GUTTER_LABEL: std::cell::RefCell<String> =
        const { std::cell::RefCell::new(String::new()) };
}

/// Borrows the thread-local line scratch for one frame and returns it on drop,
/// so an early return or a panic mid-render cannot lose the retained capacity.
struct LineScratch(Vec<String>);

impl LineScratch {
    fn take() -> Self {
        Self(LINE_SCRATCH.with(|c| std::mem::take(&mut *c.borrow_mut())))
    }
}

impl Drop for LineScratch {
    fn drop(&mut self) {
        LINE_SCRATCH.with(|c| *c.borrow_mut() = std::mem::take(&mut self.0));
    }
}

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
fn sanitize_control(ch: char) -> char {
    match ch {
        '\t' => ch,
        '\0'..='\u{1f}' => char::from_u32(0x2400 + ch as u32).unwrap_or('\u{fffd}'),
        '\u{7f}' => '\u{2421}',
        '\u{80}'..='\u{9f}' => '\u{fffd}',
        _ => ch,
    }
}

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

/// Render-time wrapper around `&View` that carries the optional
/// [`Selection`] + a [`StyleResolver`]. Created per draw, dropped
/// when the frame is done — cheap, holds only refs.
///
/// 0.0.34 (Patch C-δ.1): added the `viewport` field. The viewport
/// previously lived on the buffer itself; with the relocation to the
/// engine `Host`, the renderer takes a borrow per draw.
///
/// 0.0.37: added the `spans` and `search_pattern` fields. Per-row
/// syntax spans + the active `/` regex used to live on the buffer
/// (`View::spans` / `View::search_pattern`); both moved out per
/// step 3 of `DESIGN_33_METHOD_CLASSIFICATION.md`. The host now feeds
/// each into the view per draw — populated from
/// `Editor::buffer_spans()` and `Editor::search_state().pattern`.
/// `(base_row, covered)` — engine-computed search match byte-ranges for the
/// rows repopulated this frame, where `covered[i]` holds the ranges for
/// absolute doc row `base_row + i`. See [`BufferView::search_ranges`].
pub type SearchRanges<'a> = (usize, &'a [Vec<(usize, usize)>]);

pub struct BufferView<'a, R: StyleResolver> {
    pub buffer: &'a View,
    /// Viewport snapshot the host published this frame. Owned by the
    /// engine `Host`; the renderer borrows for the duration of the
    /// draw.
    pub viewport: &'a Viewport,
    pub selection: Option<Selection>,
    pub resolver: &'a R,
    /// Bg painted across the cursor row (vim's `cursorline`). Pass
    /// `Style::default()` to disable.
    pub cursor_line_bg: Style,
    /// Doc row to paint [`Self::cursor_line_bg`] across. When the host tracks a
    /// per-window cursor that is authoritative over [`Self::buffer`]'s own
    /// cursor — e.g. multiple windows share one buffer's `Buffer` but each
    /// keeps its own cursor — it should pass that row here so the cursorline
    /// follows the intended window rather than whichever cursor the shared
    /// buffer happens to hold. `None` falls back to `buffer.cursor().row`, for
    /// simple single-view callers (e.g. the picker preview) where the buffer's
    /// own cursor is the source of truth.
    pub cursor_line_row: Option<usize>,
    /// Bg painted across a closed fold's header row — brighter than
    /// `cursor_line_bg` so a collapsed fold is visually distinct.
    /// `Style::default()` to disable.
    pub fold_line_bg: Style,
    /// Fold set to render, overriding `buffer.folds()`. Used for **unfocused**
    /// windows under window-level folds: each window keeps its own open/closed
    /// state, and the shared buffer only holds the focused window's set, so an
    /// unfocused split must render against its own snapshot. `None` = read the
    /// live `buffer.folds()` (the focused-window default).
    pub folds_override: Option<&'a [hjkl_buffer::Fold]>,
    /// Bg painted down the cursor column (vim's `cursorcolumn`). Pass
    /// `Style::default()` to disable.
    pub cursor_column_bg: Style,
    /// Cursor CHAR column the `cursorcolumn` bar follows, overriding
    /// [`Self::buffer`]'s own cursor — the exact counterpart of
    /// [`Self::cursor_line_row`], and needed for the same reason.
    ///
    /// `buffer` is the SHARED slot buffer, whose cursor is a different object
    /// from the focused window editor's. A host that tracks per-window cursors
    /// must pass this, or the bar paints wherever the slot's cursor happens to
    /// sit — which is column 0 for the whole session, since nothing moves it.
    ///
    /// `None` falls back to the buffer's cursor, which is correct only for a
    /// host with a single cursor per buffer.
    pub cursor_column: Option<usize>,
    /// Bg painted under selected cells. Composed over syntax fg.
    pub selection_bg: Style,
    /// Style for the cursor cell. `REVERSED` is the conventional
    /// choice; works against any theme.
    pub cursor_style: Style,
    /// Optional left-side line-number gutter. `width` includes the
    /// trailing space separating the number from text. Pass `None`
    /// to disable. Numbers are 1-based, right-aligned.
    pub gutter: Option<Gutter>,
    /// Bg painted under cells covered by an active `/` search match.
    /// `Style::default()` to disable.
    pub search_bg: Style,
    /// Per-row gutter signs (LSP diagnostic dots, git diff markers,
    /// …). Painted into the leftmost gutter column after the line
    /// number, so they overwrite the leading space tui-style gutters
    /// reserve. Highest-priority sign per row wins.
    pub signs: &'a [Sign],
    /// Per-row substitutions applied at render time. Each conceal
    /// hides the byte range `[start_byte, end_byte)` and paints
    /// `replacement` in its place. Empty slice = no conceals.
    pub conceals: &'a [Conceal],
    /// Per-row syntax spans the host has computed for this frame.
    /// `spans[row]` carries the styled byte ranges for that row;
    /// rows beyond `spans.len()` get no syntax styling. Pass `&[]`
    /// for hosts without syntax integration.
    ///
    /// 0.0.37: lifted out of `View` per step 3 of
    /// `DESIGN_33_METHOD_CLASSIFICATION.md`. The engine populates
    /// this via `Editor::buffer_spans()`.
    pub spans: &'a [Vec<Span>],
    /// Active `/` search regex, if any. The renderer paints
    /// [`Self::search_bg`] under cells that match. Pass `None` to
    /// disable hlsearch.
    ///
    /// 0.0.37: lifted out of `View` (was `View::search_pattern`)
    /// per step 3 of `DESIGN_33_METHOD_CLASSIFICATION.md`. The engine
    /// publishes the pattern via `Editor::search_state().pattern`.
    pub search_pattern: Option<&'a regex::Regex>,
    /// Engine-computed search match byte-ranges for ONLY the rows populated
    /// this frame: `(base_row, covered)` where `covered[i]` holds the ranges
    /// for absolute doc row `base_row + i`. When a row falls in this window the
    /// painter uses the cached ranges instead of re-running the regex. Rows
    /// OUTSIDE the window (beyond the populated viewport, or revealed by a fold
    /// compressing enough doc rows) fall back to `search_pattern` — the cache's
    /// `dirty_gen` is a single global counter, so a leftover `matches[row]` from
    /// a prior frame is only trustworthy for rows repopulated this frame.
    pub search_ranges: Option<SearchRanges<'a>>,
    /// Style for the `~` tilde marker painted on screen rows that are
    /// past the last buffer line (vim's `NonText` highlight group).
    /// Pass `Style::default()` to use terminal defaults.
    ///
    /// The gutter on those rows is painted blank; the `~` appears at the
    /// leftmost text column. Rows within the buffer are unaffected.
    pub non_text_style: Style,
    /// Whether to paint the end-of-buffer `~` markers (vim's `fillchars=eob:`).
    /// `true` is the default vim behaviour; `false` leaves rows past the last
    /// line blank (e.g. the file explorer).
    pub show_eob: bool,
    /// Diagnostic overlays (LSP inline highlights). Applied in a
    /// post-paint pass after every row is drawn so they layer on top of
    /// syntax and selection colours without a second layout traversal.
    /// Pass `&[]` to disable. Added in 0.5.0.
    pub diag_overlays: &'a [DiagOverlay],
    /// 1-based column indices for vertical rulers (vim's `colorcolumn`).
    /// The renderer paints `colorcolumn_style` on those text-area cells
    /// beneath syntax highlights. Pass `&[]` to disable.
    pub colorcolumn_cols: &'a [u16],
    /// Background style applied to cells at a `colorcolumn` position.
    /// Ignored when `colorcolumn_cols` is empty.
    pub colorcolumn_style: Style,
    /// When `Some`, invisibles rendering is active. The [`hjkl_buffer::ListChars`]
    /// value controls which glyphs substitute whitespace characters.
    /// Matches vim's `:set list` + `:set listchars`. Pass `None` to disable.
    pub listchars: Option<&'a hjkl_buffer::ListChars>,
    /// When `true`, paint thin vertical indent guide characters at every
    /// `shiftwidth`-aligned leading-whitespace column on each row. Only active
    /// in `Wrap::None` mode. Pass `false` to disable.
    pub indent_guides_enabled: bool,
    /// Character to paint as the indent guide. Typically `'│'`.
    pub indent_guide_char: char,
    /// Number of leading visual columns that qualify as "shiftwidth" per level.
    /// Derived from `Settings::shiftwidth` / `Settings::tabstop`. The renderer
    /// uses this to locate guide columns on each row.
    pub indent_guide_shiftwidth: usize,
    /// Fg color for inactive indent guide cells.
    pub indent_guide_fg: ratatui::style::Color,
    /// Fg color for the active (cursor's indent level) guide cell.
    pub indent_guide_active_fg: ratatui::style::Color,
    /// Visual column of the active indent guide, if any. Computed from the
    /// cursor row's leading whitespace and `indent_guide_shiftwidth`.
    /// `None` when the cursor sits on a non-indented or empty row.
    pub indent_guide_active_col: Option<usize>,
    /// End-of-line virtual-text hints (e.g. inline git blame). Painted after
    /// each row's real text in a post-pass. Empty slice = none. Added for #202.
    pub eol_hints: &'a [EolHint],
    /// Boxed-blame layout. When `Some`, the renderer draws exactly this
    /// sequence of screen rows (top-to-bottom) instead of deriving rows from
    /// `top_row`: `Buffer(doc_row)` paints that buffer row, `BorderTop`/
    /// `BorderBottom` paint a box rule. The host (render level) builds the plan
    /// — the engine's cursor/scroll stays the source of truth. `Wrap::None`
    /// only. `None` = normal rendering.
    pub blame_plan: Option<&'a [BlameRow]>,
    /// Diff-mode filler rows (#250). When `Some`, the renderer paints that many
    /// blank, tinted "filler" rows immediately ABOVE the keyed buffer row,
    /// pushing subsequent real rows down so two diff windows stay aligned. The
    /// cursor never lands on filler (it's display-only). `None` = no filler.
    pub diff_filler: Option<&'a DiffFiller>,
    /// Base background painted across the whole text area + gutter before any
    /// glyph, syntax, cursorline, or selection styling — so those all layer on
    /// top. `Style::default()` (the default) paints nothing, leaving the
    /// terminal's own background to show through (vim's transparent behaviour).
    /// Set a `bg` to paint the editor background (theme-driven); the host clears
    /// it to honour a `transparent = true` config.
    pub background: Style,
}

/// Diff-mode filler plan for one window ([`BufferView::diff_filler`]).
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
    fn count_before(&self, doc_row: usize) -> usize {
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

/// One screen row in a boxed-blame layout ([`BufferView::blame_plan`]).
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

/// Average two terminal colors channel-wise. Used to blend the fold-header bg
/// with the cursorline (or ghost-cursorline) bg when both land on the same
/// row, so the line reads as "fold AND cursor" instead of one overriding the
/// other. Falls back to the first color when either side isn't a concrete RGB
/// value (named/indexed colors can't be averaged meaningfully).
fn mix_colors(a: ratatui::style::Color, b: ratatui::style::Color) -> ratatui::style::Color {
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
fn fold_column_glyph(folds: &[hjkl_buffer::Fold], doc_row: usize) -> char {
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
struct FoldIndex {
    /// Merged, disjoint half-open intervals `(start, end]` covering rows
    /// hidden by at least one closed fold, sorted by `start`.
    hidden: hjkl_buffer::FoldIndex,
    /// Closed folds in canonical `(start_row ASC, end_row DESC)` order;
    /// `marker_at` selects the widest same-start fold.
    closed_by_start: Vec<hjkl_buffer::Fold>,
}

impl FoldIndex {
    fn new(folds: &[hjkl_buffer::Fold]) -> Self {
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
    fn hidden_at(&self, row: usize) -> bool {
        self.hidden.hides_row(row)
    }
    /// The widest closed fold whose `start_row == row`, so its marker skips the
    /// complete same-start masking interval.
    fn marker_at(&self, row: usize) -> Option<hjkl_buffer::Fold> {
        let start = self.closed_by_start.partition_point(|f| f.start_row < row);
        let end = self.closed_by_start.partition_point(|f| f.start_row <= row);
        self.closed_by_start[start..end]
            .iter()
            .copied()
            .max_by_key(|f| f.end_row)
    }
}

/// Sort `signs` by row (stable: equal rows keep buffer order, so the
/// per-row `max_by_key(priority)` tie-break of "last wins" is preserved).
/// Per-frame precompute turns the per-row `O(S)` sign scan into an
/// `O(log S)` binary search.
fn signs_sorted_by_row(signs: &[Sign]) -> Vec<&Sign> {
    let mut v: Vec<&Sign> = signs.iter().collect();
    v.sort_by_key(|s| s.row);
    v
}

impl<R: StyleResolver> Widget for BufferView<'_, R> {
    fn render(self, area: Rect, term_buf: &mut TermBuffer) {
        // Boxed-blame layout: render the host-supplied plan instead of the
        // normal doc-row walk. Keeps the engine's cursor/scroll authoritative;
        // this is a pure render transform.
        if let Some(plan) = self.blame_plan {
            self.render_blame_plan(area, term_buf, plan);
            return;
        }
        // Base background fill: paint the whole area (gutter + text) with the
        // theme background before any glyph/syntax/cursorline styling so those
        // layer on top, and so empty trailing cells past each line's text (and
        // blank rows past EOB) carry the editor bg too. `Style::default()` = no
        // fill (transparent), preserving the terminal's own background.
        if self.background != Style::default() {
            for y in area.y..area.y.saturating_add(area.height) {
                for x in area.x..area.x.saturating_add(area.width) {
                    if let Some(cell) = term_buf.cell_mut((x, y)) {
                        cell.set_style(self.background);
                    }
                }
            }
        }
        let viewport = *self.viewport;
        let cursor = self.buffer.cursor();
        // Cursorline lands on the overridden row (unfocused window's saved
        // cursor) when set, else the buffer's live cursor row.
        let cursor_line_row = self.cursor_line_row.unwrap_or(cursor.row);
        let spans = self.spans;
        let folds = self
            .folds_override
            .map_or_else(|| self.buffer.folds(), <[hjkl_buffer::Fold]>::to_vec);
        // Per-frame fold + sign lookup indexes: the row walk below (main pass
        // and indent-guide pass) queries "is this row hidden" and "is a
        // closed fold marker here" once per visible row. Both used to scan
        // the whole fold list per row — O(rows × F) per frame. Precompute
        // once here so each query is O(log F); signs get the same treatment
        // (O(rows × S) → O(log S) per row).
        let fold_index = FoldIndex::new(&folds);
        let signs_by_row = signs_sorted_by_row(self.signs);
        let top_row = viewport.top_row;
        let top_col = viewport.top_col;
        // Fetch only the viewport-bounded row slice. The render loop walks
        // at most `area.height` screen rows, so on a 100K-row buffer we
        // clone ~50 rows instead of the entire Vec<String>. Closed folds
        // can skip past the precomputed bound — the rare overflow branch
        // falls back to `View::line(row)`.
        let rope = self.buffer.rope();
        // Derive the row count from the same rope snapshot the line fetches
        // use. `row_count()` takes a separate lock; another view mutating the
        // shared Buffer between the two reads could leave a stale count and
        // panic `rope.line()` past the snapshot's last line.
        let total_rows = rope.len_lines();
        let prefetch_end = top_row.saturating_add(area.height as usize).min(total_rows);
        let prefetch_base = top_row;
        let prefetch_end_idx = prefetch_end;
        let n_prefetch = prefetch_end.saturating_sub(top_row);
        let mut scratch = LineScratch::take();
        // Grow to cover the window; never truncate — keeping the extra Strings
        // alive preserves their capacity for later frames (bounded by the max
        // viewport height).
        if scratch.0.len() < n_prefetch {
            scratch.0.resize_with(n_prefetch, String::new);
        }
        for (i, row) in (top_row..prefetch_end).enumerate() {
            let s = &mut scratch.0[i];
            s.clear(); // retains capacity
            for chunk in rope.line(row).chunks() {
                s.push_str(chunk);
            }
            // ropey includes the trailing '\n' on non-final lines; strip it to
            // match `hjkl_buffer::rope_line_str` semantics exactly.
            if s.ends_with('\n') {
                s.pop();
            }
        }
        let lines_prefetch: &[String] = &scratch.0[..n_prefetch];
        // Borrow the prefetched string for rows inside the fetched window;
        // only rows outside it (closed folds can advance `doc_row` past the
        // precomputed bound) pay for a fresh owned fetch. Avoids a String
        // clone per visible row across the main + EOL-hint + indent passes.
        let line_at = |row: usize| -> std::borrow::Cow<'_, str> {
            if row >= prefetch_base && row < prefetch_end_idx {
                std::borrow::Cow::Borrowed(lines_prefetch[row - prefetch_base].as_str())
            } else {
                std::borrow::Cow::Owned(hjkl_buffer::rope_line_str(&rope, row))
            }
        };

        let gutter_total = self
            .gutter
            .map_or(0, |g| g.sign_column_width + g.width + g.fold_column_width);
        let text_area = Rect {
            x: area.x.saturating_add(gutter_total),
            y: area.y,
            width: area.width.saturating_sub(gutter_total),
            height: area.height,
        };

        // total_rows already captured above.
        let mut doc_row = top_row;
        let mut screen_row: u16 = 0;
        let wrap_mode = viewport.wrap;
        let seg_width = if viewport.text_width > 0 {
            viewport.text_width
        } else {
            text_area.width
        };
        // Per-screen-row flag: true when the cell at the cursor's
        // column on that screen row is part of an active `/` search
        // match. The cursorcolumn pass uses this to skip cells that
        // search bg already painted, so search highlight wins over
        // the column bg.
        let mut search_hit_at_cursor_col: Vec<bool> = Vec::new();
        // Map each painted screen row to the doc row whose LAST visual segment
        // landed there, so the EOL-hint pass can paint at the right y for the
        // correct row (handles folds + soft-wrap: only the last segment row of
        // a doc row is recorded). `None` for tilde/blank rows.
        let mut screen_to_doc: Vec<Option<usize>> = vec![None; area.height as usize];
        // Walk the document forward, skipping rows hidden by closed
        // folds. Emit the start row of a closed fold as a marker
        // line instead of its actual content.
        while doc_row < total_rows && screen_row < area.height {
            // Diff-mode filler rows (#250): paint blank tinted rows immediately
            // above this real line so two diff windows stay vertically aligned.
            if let Some(df) = self.diff_filler {
                let count = df.count_before(doc_row);
                for _ in 0..count {
                    if screen_row >= area.height {
                        break;
                    }
                    self.paint_filler_row(term_buf, area, screen_row, df.style);
                    // Filler rows have no doc row; keep the per-screen-row
                    // bookkeeping vecs aligned.
                    search_hit_at_cursor_col.push(false);
                    screen_row += 1;
                }
                if screen_row >= area.height {
                    break;
                }
            }
            // Skip rows hidden by a closed fold (any row past start
            // of a closed fold).
            if fold_index.hidden_at(doc_row) {
                doc_row += 1;
                continue;
            }
            let folded_at_start = fold_index.marker_at(doc_row);
            let line_owned = line_at(doc_row);
            let line: &str = &line_owned;
            let row_spans = spans.get(doc_row).map_or(&[][..], Vec::as_slice);
            let tab_width = self.viewport.effective_tab_width();
            let sel_range = self
                .selection
                .and_then(|s| s.row_span_on(doc_row, line, tab_width));
            let is_cursor_row = doc_row == cursor_line_row;
            if let Some(fold) = folded_at_start {
                if let Some(gutter) = self.gutter {
                    self.paint_gutter(term_buf, area, screen_row, doc_row, gutter);
                    self.paint_signs(term_buf, area, screen_row, doc_row, gutter, &signs_by_row);
                    self.paint_fold_column(term_buf, area, screen_row, doc_row, gutter, &folds);
                }
                // Render the fold's first line exactly like a normal line
                // (real syntax highlighting, selection, search matches, conceals).
                // Only the first screen segment (Wrap::None: top_col..MAX) is needed
                // since a closed fold collapses to exactly one screen row.
                let fold_search_ranges = self.row_search_ranges(doc_row, line);
                let fold_conceals: Vec<&Conceal> = {
                    let mut v: Vec<&Conceal> =
                        self.conceals.iter().filter(|c| c.row == doc_row).collect();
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
                    &fold_search_ranges,
                    is_cursor_row,
                    cursor.col,
                    top_col,
                    usize::MAX,
                    true, // is_last_segment
                    &fold_conceals,
                );
                // Overlay fold bg across the full row (gutter + text) so the
                // collapsed fold header is visually distinct. Patched so only
                // bg changes — fg, glyphs, and text are preserved. When the
                // cursor row (or an unfocused window's ghost cursor row) lands
                // on the fold header, blend the two backgrounds so the row
                // reads as "fold AND cursorline" instead of one hiding the
                // other.
                if self.fold_line_bg != Style::default() {
                    let overlay =
                        match (is_cursor_row, self.fold_line_bg.bg, self.cursor_line_bg.bg) {
                            (true, Some(fold_bg), Some(cur_bg)) => {
                                Style::default().bg(mix_colors(fold_bg, cur_bg))
                            }
                            _ => self.fold_line_bg,
                        };
                    let y = area.y + screen_row;
                    for x in area.x..(area.x + area.width) {
                        if let Some(cell) = term_buf.cell_mut((x, y)) {
                            cell.set_style(cell.style().patch(overlay));
                        }
                    }
                }
                let fold_has_hit = fold_search_ranges
                    .iter()
                    .any(|&(s, e)| cursor.col >= s && cursor.col < e);
                search_hit_at_cursor_col.push(fold_has_hit);
                if (screen_row as usize) < screen_to_doc.len() {
                    screen_to_doc[screen_row as usize] = Some(doc_row);
                }
                screen_row += 1;
                // Saturating: `folds_override` is host data and may carry
                // `end_row == usize::MAX`.
                doc_row = fold.end_row.saturating_add(1);
                continue;
            }
            let search_ranges = self.row_search_ranges(doc_row, line);
            let row_has_hit_at_cursor_col = search_ranges
                .iter()
                .any(|&(s, e)| cursor.col >= s && cursor.col < e);
            // Collect conceals for this row, sorted by start_byte.
            let row_conceals: Vec<&Conceal> = {
                let mut v: Vec<&Conceal> =
                    self.conceals.iter().filter(|c| c.row == doc_row).collect();
                v.sort_by_key(|c| c.start_byte);
                v
            };
            // Compute screen segments for this doc row. `Wrap::None`
            // produces a single segment that spans the whole line; the
            // existing `top_col` horizontal scroll is preserved by
            // passing `top_col` as the segment start. Wrap modes split
            // the line into multiple visual rows that fit
            // `viewport.text_width` (falls back to `text_area.width`
            // when the host hasn't published a text width yet).
            // `Wrap::None` is the default and its single segment is known
            // without touching the heap — keep it on the stack and borrow,
            // so only the wrapping modes pay for a `Vec` per visible row.
            let none_segment = [(top_col, usize::MAX)];
            let wrapped_segments;
            let segments: &[(usize, usize)] = match wrap_mode {
                Wrap::None => &none_segment,
                _ => {
                    wrapped_segments = wrap_segments(line, seg_width, wrap_mode);
                    &wrapped_segments
                }
            };
            let last_seg_idx = segments.len().saturating_sub(1);
            for (seg_idx, &(seg_start, seg_end)) in segments.iter().enumerate() {
                if screen_row >= area.height {
                    break;
                }
                if let Some(gutter) = self.gutter {
                    if seg_idx == 0 {
                        self.paint_gutter(term_buf, area, screen_row, doc_row, gutter);
                        self.paint_signs(
                            term_buf,
                            area,
                            screen_row,
                            doc_row,
                            gutter,
                            &signs_by_row,
                        );
                        self.paint_fold_column(term_buf, area, screen_row, doc_row, gutter, &folds);
                    } else {
                        self.paint_blank_gutter(term_buf, area, screen_row, gutter);
                    }
                }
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
                    seg_start,
                    seg_end,
                    seg_idx == last_seg_idx,
                    &row_conceals,
                );
                search_hit_at_cursor_col.push(row_has_hit_at_cursor_col);
                if seg_idx == last_seg_idx && (screen_row as usize) < screen_to_doc.len() {
                    screen_to_doc[screen_row as usize] = Some(doc_row);
                }
                screen_row += 1;
            }
            doc_row += 1;
        }
        // Tilde pass: paint `~` on every screen row past the last buffer
        // line (vim's NonText marker). Gutter on those rows stays blank.
        while screen_row < area.height {
            // Blank gutter if present.
            if let Some(gutter) = self.gutter {
                self.paint_blank_gutter(term_buf, area, screen_row, gutter);
            }
            // Paint `~` at the first text column (unless eob markers are off).
            if self.show_eob {
                let y = text_area.y + screen_row;
                if let Some(cell) = term_buf.cell_mut((text_area.x, y)) {
                    cell.set_char('~');
                    cell.set_style(self.background.patch(self.non_text_style));
                }
            }
            screen_row += 1;
        }
        // ── EOL virtual-text pass (#202): paint host hints after row text ──
        if !self.eol_hints.is_empty() {
            let tab_width = self.viewport.effective_tab_width();
            for (sr, maybe_doc) in screen_to_doc.iter().enumerate() {
                let Some(doc) = *maybe_doc else { continue };
                let Some(hint) = self.eol_hints.iter().find(|h| h.row == doc) else {
                    continue;
                };
                // Visual width of the row's text in cells (tab-expanded),
                // minus horizontal scroll, to find where real text ends.
                let line = line_at(doc);
                let text_cols = hjkl_buffer::char_col_to_visual_col(&line, usize::MAX, tab_width);
                let start_vis = text_cols.saturating_sub(top_col);
                // 2-col gap after the text. Compare in usize before casting:
                // `start_vis as u16` truncates on very long lines and would
                // paint the hint over the row's text.
                let x_off = start_vis.saturating_add(2);
                if x_off >= text_area.width as usize {
                    continue; // no room
                }
                let x = text_area.x + x_off as u16;
                let y = text_area.y + sr as u16;
                let right = text_area.x + text_area.width;
                for (i, ch) in hint.text.chars().enumerate() {
                    let cx = x + i as u16;
                    if cx >= right {
                        break;
                    }
                    if let Some(cell) = term_buf.cell_mut((cx, y)) {
                        cell.set_char(ch);
                        cell.set_style(hint.style);
                    }
                }
            }
        }

        // Cursorcolumn pass: layer the bg over the cursor's visible
        // column once every row is painted so it composes on top of
        // syntax / cursorline backgrounds without disturbing fg.
        // Skipped when wrapping — the cursor's screen x depends on the
        // segment it lands in, and vim's cursorcolumn semantics with
        // wrap are fuzzy. Revisit if it bites.
        //
        // The column is a CHAR index; the screen is measured in cells, so it
        // has to go through the same tab expansion `paint_row` applies or the
        // bar drifts left of the cursor by one cell per tab on that line.
        let cuc_char_col = self.cursor_column.unwrap_or(cursor.col);
        let cuc_visual_col = {
            let row = self.cursor_line_row.unwrap_or(cursor.row);
            let line = line_at(row);
            hjkl_buffer::char_col_to_visual_col(
                &line,
                cuc_char_col,
                self.viewport.effective_tab_width(),
            )
        };
        if matches!(wrap_mode, Wrap::None)
            && self.cursor_column_bg != Style::default()
            && cuc_visual_col >= top_col
            && (cuc_visual_col - top_col) < text_area.width as usize
        {
            let x = text_area.x + (cuc_visual_col - top_col) as u16;
            for sy in 0..screen_row {
                // Skip rows where search bg already painted this cell —
                // search highlight wins over cursorcolumn so `/foo`
                // matches stay readable when the cursor sits on them.
                if search_hit_at_cursor_col
                    .get(sy as usize)
                    .copied()
                    .unwrap_or(false)
                {
                    continue;
                }
                let y = text_area.y + sy;
                if let Some(cell) = term_buf.cell_mut((x, y)) {
                    cell.set_style(cell.style().patch(self.cursor_column_bg));
                }
            }
        }

        // Colorcolumn pass: paint vertical ruler(s) under syntax.
        // Applied only in Wrap::None mode; skips indices that are
        // scrolled out of the visible horizontal window.
        if matches!(wrap_mode, Wrap::None) && !self.colorcolumn_cols.is_empty() {
            for &col_1based in self.colorcolumn_cols {
                let col = col_1based as usize; // convert to 0-based
                if col == 0 || col < top_col + 1 {
                    continue; // out of visible range (scrolled past left edge)
                }
                let screen_col = col - 1 - top_col; // 0-based screen offset
                if screen_col >= text_area.width as usize {
                    continue; // out of visible range (past right edge)
                }
                let x = text_area.x + screen_col as u16;
                for sy in 0..screen_row {
                    let y = text_area.y + sy;
                    if let Some(cell) = term_buf.cell_mut((x, y)) {
                        cell.set_style(cell.style().patch(self.colorcolumn_style));
                    }
                }
            }
        }

        // Indent guides pass: paint guide characters at shiftwidth-aligned
        // columns on every visible row that has sufficient leading whitespace.
        // Only active in Wrap::None mode. Computes leading visual width per
        // screen row from the pre-fetched line strings.
        if matches!(wrap_mode, Wrap::None)
            && self.indent_guides_enabled
            && self.indent_guide_shiftwidth > 0
        {
            let sw = self.indent_guide_shiftwidth;
            let tab_width = self.viewport.effective_tab_width();
            // Walk the same doc_row range as the first pass.
            let mut ig_doc_row = top_row;
            let mut ig_screen_row: u16 = 0;
            while ig_doc_row < total_rows && ig_screen_row < area.height {
                // Diff-mode filler rows (#250): the main pass paints blank
                // tinted rows immediately above each real line and advances
                // `screen_row` for each; advance past them here too, so
                // guides land on the correct screen rows instead of the
                // fillers.
                if let Some(df) = self.diff_filler {
                    let count = df.count_before(ig_doc_row);
                    ig_screen_row =
                        ig_screen_row.saturating_add(count.min(usize::from(area.height)) as u16);
                    if ig_screen_row >= area.height {
                        break;
                    }
                }
                if fold_index.hidden_at(ig_doc_row) {
                    ig_doc_row += 1;
                    continue;
                }
                // Skip closed fold markers — they collapse to a single marker row.
                if let Some(fold) = fold_index.marker_at(ig_doc_row) {
                    ig_screen_row += 1;
                    ig_doc_row = fold.end_row.saturating_add(1);
                    continue;
                }
                let line_owned = line_at(ig_doc_row);
                let line: &str = &line_owned;
                // Compute leading visual column count: walk until non-whitespace.
                let leading_vcols = hjkl_buffer::leading_visual_width(line, tab_width);
                // Paint guides at sw, 2*sw, 3*sw, ... while < leading_vcols.
                let y = text_area.y + ig_screen_row;
                let mut guide_col = sw;
                while guide_col < leading_vcols {
                    // Convert visual column to screen x, accounting for top_col scroll.
                    if guide_col >= top_col {
                        let screen_col = guide_col - top_col;
                        if screen_col < text_area.width as usize {
                            let x = text_area.x + screen_col as u16;
                            let is_active = Some(guide_col) == self.indent_guide_active_col;
                            let fg = if is_active {
                                self.indent_guide_active_fg
                            } else {
                                self.indent_guide_fg
                            };
                            if let Some(cell) = term_buf.cell_mut((x, y)) {
                                // Only paint guide if the cell currently holds a space
                                // (i.e., leading whitespace was painted there).
                                if cell.symbol() == " " {
                                    cell.set_char(self.indent_guide_char);
                                    // Preserve bg; only set fg.
                                    let existing = cell.style();
                                    cell.set_style(existing.fg(fg));
                                }
                            }
                        }
                    }
                    guide_col += sw;
                }
                ig_screen_row += 1;
                ig_doc_row += 1;
            }
        }

        // Diag overlay pass: apply underline / style over visible char
        // columns. Only supported in Wrap::None mode; wrap is a future
        // concern. Overlays beyond the visible horizontal scroll are
        // skipped silently.
        if matches!(wrap_mode, Wrap::None) && !self.diag_overlays.is_empty() {
            // Resolve each overlay's doc row to its screen row through the
            // doc→screen mapping the main pass already recorded in
            // `screen_to_doc`. That mapping accounts for diff-filler rows
            // (which push real rows down) and closed folds; rows never
            // painted (past EOB, hidden by a fold) have no entry and their
            // overlays are skipped. Wrap::None paints each doc row on exactly
            // one screen row, so the lookup is unambiguous.
            let vp_top = top_row;
            let vp_bot = vp_top + area.height as usize;
            for overlay in self.diag_overlays {
                if overlay.row < vp_top || overlay.row >= vp_bot {
                    continue;
                }
                let Some(sr) = screen_to_doc.iter().position(|&d| d == Some(overlay.row)) else {
                    continue;
                };
                let y = text_area.y + sr as u16;
                // Paint the char columns in the overlay range, clamped
                // to the horizontal scroll window and text area width.
                //
                // `col_start`/`col_end` are CHAR columns; the screen is
                // measured in cells, so they go through the same tab
                // expansion and wide-char accounting `paint_row` applies
                // (via `char_col_to_visual_col`), and `top_col` — a char
                // index — is converted the same way, so the underline
                // lands exactly on the painted text for this row.
                let line = line_at(overlay.row);
                let tab_width = self.viewport.effective_tab_width();
                let col_start = overlay.col_start;
                let col_end = overlay.col_end.max(col_start + 1);
                let vis_top = hjkl_buffer::char_col_to_visual_col(&line, top_col, tab_width);
                let vis_start = hjkl_buffer::char_col_to_visual_col(&line, col_start, tab_width);
                let vis_end = hjkl_buffer::char_col_to_visual_col(&line, col_end, tab_width);
                let screen_start = vis_start.saturating_sub(vis_top);
                let screen_end = vis_end
                    .saturating_sub(vis_top)
                    .min(text_area.width as usize);
                for screen_col in screen_start..screen_end {
                    let x = text_area.x + screen_col as u16;
                    if let Some(cell) = term_buf.cell_mut((x, y)) {
                        cell.set_style(cell.style().patch(overlay.style));
                    }
                }
            }
        }
    }
}

/// Left-frame width reserved by the boxed-blame layout (the `│`/`┌`/`└`
/// column). The host adds this when computing the cursor's screen column.
pub const BLAME_BOX_FRAME_LEFT: u16 = 1;

impl<R: StyleResolver> BufferView<'_, R> {
    /// Render the boxed-blame plan: one screen row per [`BlameRow`]. Buffer
    /// rows paint the buffer line (gutter + syntax/selection/search) framed by
    /// `│` sides; border rows draw the box top (with commit title) / bottom.
    /// `Wrap::None` only — blame mode requires it.
    fn render_blame_plan(&self, area: Rect, term_buf: &mut TermBuffer, plan: &[BlameRow]) {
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

    /// Run the active search regex against `line` and return the
    /// charwise `(start_col, end_col_exclusive)` ranges that need
    /// the search bg painted. Empty when no pattern is set.
    ///
    /// Match scanning is the shared [`hjkl_buffer::search_match_ranges`]
    /// (byte ranges — the same helper the engine's `SearchState` cache and
    /// the app's quickfix-dock overlay use); only the byte→char-column
    /// conversion for cell painting is local.
    fn row_search_ranges(&self, doc_row: usize, line: &str) -> Vec<(usize, usize)> {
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

    fn paint_signs(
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
            cell.set_char(sign.ch);
            cell.set_style(sign.style);
        }
    }

    /// Paint a wrap-continuation gutter row: blank cells in the
    /// gutter style so the bg stays continuous, no line number.
    fn paint_blank_gutter(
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

    /// Paint a diff-mode filler row (#250): blank the full row width (gutter +
    /// text) and tint it with `style`. Display-only — no doc row, no cursor.
    fn paint_filler_row(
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

    fn paint_gutter(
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
    fn paint_fold_column(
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

    #[allow(clippy::too_many_arguments)]
    fn paint_row(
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

#[cfg(test)]
mod tests;
