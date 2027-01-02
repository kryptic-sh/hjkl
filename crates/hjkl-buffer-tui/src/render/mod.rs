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

mod blame;
mod folds;
mod gutter;
mod overlays;
mod row;
mod types;

pub use blame::BLAME_BOX_FRAME_LEFT;
pub use types::{
    BlameRow,
    Conceal,
    DiagOverlay,
    DiffFiller,
    EolHint,
    Gutter,
    GutterNumbers,
    SearchRanges,
    Sign,
    StyleResolver,
};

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
    sanitize_cell,
};

#[cfg(test)]
use folds::fold_column_glyph;
use folds::{
    FoldIndex,
    mix_colors,
};
use gutter::signs_sorted_by_row;
#[cfg(test)]
use hjkl_buffer::sanitize_control;

thread_local! {
    /// Reusable per-frame line buffers. `String::clear()` retains each buffer's
    /// capacity, so steady-state frames allocate nothing; a fresh `Vec` is only
    /// built on the very first frame (or after a `take` that never came back).
    static LINE_SCRATCH: std::cell::RefCell<Vec<String>> =
        const { std::cell::RefCell::new(Vec::new()) };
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

struct RenderContext<'a> {
    area: Rect,
    text_area: Rect,
    total_rows: usize,
    cursor: hjkl_buffer::Position,
    folds: &'a [hjkl_buffer::Fold],
    fold_index: &'a FoldIndex,
    signs_by_row: &'a [&'a Sign],
}

struct PaintedRows {
    screen_row: u16,
    search_hit_at_cursor_col: Vec<bool>,
    screen_to_doc: Vec<Option<usize>>,
}

/// Fetch only the viewport-bounded row slice. The render loop walks
/// at most `height` screen rows, so on a 100K-row buffer we clone ~50 rows
/// instead of the entire `Vec<String>`. Closed folds can skip past the
/// precomputed bound — the rare overflow branch falls back to
/// `hjkl_buffer::rope_line_str`.
fn prefetch_lines<'a>(
    buffer: &View,
    top_row: usize,
    height: usize,
    scratch: &'a mut LineScratch,
) -> (usize, impl Fn(usize) -> std::borrow::Cow<'a, str> + use<'a>) {
    let rope = buffer.rope();
    // Derive the row count from the same rope snapshot the line fetches
    // use. `row_count()` takes a separate lock; another view mutating the
    // shared Buffer between the two reads could leave a stale count and
    // panic `rope.line()` past the snapshot's last line.
    let total_rows = rope.len_lines();
    let prefetch_end = top_row.saturating_add(height).min(total_rows);
    let prefetch_base = top_row;
    let prefetch_end_idx = prefetch_end;
    let n_prefetch = prefetch_end.saturating_sub(top_row);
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
    let lines_prefetch: &'a [String] = &scratch.0[..n_prefetch];
    // Borrow the prefetched string for rows inside the fetched window;
    // only rows outside it (closed folds can advance `doc_row` past the
    // precomputed bound) pay for a fresh owned fetch. Avoids a String
    // clone per visible row across the main + EOL-hint + indent passes.
    let line_at = move |row: usize| -> std::borrow::Cow<'a, str> {
        if row >= prefetch_base && row < prefetch_end_idx {
            std::borrow::Cow::Borrowed(lines_prefetch[row - prefetch_base].as_str())
        } else {
            std::borrow::Cow::Owned(hjkl_buffer::rope_line_str(&rope, row))
        }
    };
    (total_rows, line_at)
}

/// Write `text`, which is not buffer text, from `(x, y)` up to column `right`,
/// each character filtered and measured as the row painter does. A character
/// of no width is left out: in a cell of its own, with nothing drawn over it,
/// the cells after it could land a column to the left.
fn paint_virtual_text(
    term_buf: &mut TermBuffer,
    (mut x, y): (u16, u16),
    right: u16,
    text: &str,
    style: Style,
) {
    for ch in text.chars() {
        let ch = sanitize_cell(ch);
        let width = ch.width().unwrap_or(1) as u16;
        if width == 0 {
            continue;
        }
        if x >= right || width > right - x {
            break;
        }
        if let Some(cell) = term_buf.cell_mut((x, y)) {
            cell.set_char(ch);
            cell.set_style(style);
        }
        // The cells a wide character covers must not keep what was there.
        for covered in x + 1..x + width {
            if let Some(cell) = term_buf.cell_mut((covered, y)) {
                cell.set_char(' ');
                cell.set_style(style);
            }
        }
        x += width;
    }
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
        let folds = self
            .folds_override
            .map_or_else(|| self.buffer.folds(), <[hjkl_buffer::Fold]>::to_vec);
        // Per-frame fold + sign lookup indexes: the row walk (main pass
        // and indent-guide pass) queries "is this row hidden" and "is a
        // closed fold marker here" once per visible row. Both used to scan
        // the whole fold list per row — O(rows × F) per frame. Precompute
        // once here so each query is O(log F); signs get the same treatment
        // (O(rows × S) → O(log S) per row).
        let fold_index = FoldIndex::new(&folds);
        let signs_by_row = signs_sorted_by_row(self.signs);
        let top_row = viewport.top_row;
        let top_col = viewport.top_col;
        let mut scratch = LineScratch::take();
        let (total_rows, line_at) =
            prefetch_lines(self.buffer, top_row, area.height as usize, &mut scratch);

        let gutter_total = self
            .gutter
            .map_or(0, |g| g.sign_column_width + g.width + g.fold_column_width);
        let text_area = Rect {
            x: area.x.saturating_add(gutter_total),
            y: area.y,
            width: area.width.saturating_sub(gutter_total),
            height: area.height,
        };

        let ctx = RenderContext {
            area,
            text_area,
            total_rows,
            cursor,
            folds: &folds,
            fold_index: &fold_index,
            signs_by_row: &signs_by_row,
        };
        let rendered = self.paint_rows(term_buf, &ctx, &line_at);
        let screen_row = self.paint_eob_rows(term_buf, area, text_area, rendered.screen_row);
        self.paint_eol_hints(term_buf, text_area, &rendered.screen_to_doc, &line_at);
        self.paint_cursor_column(
            term_buf,
            text_area,
            cursor,
            screen_row,
            &rendered.search_hit_at_cursor_col,
            &line_at,
        );
        self.paint_color_columns(term_buf, text_area, screen_row);
        self.paint_indent_guides(term_buf, area, text_area, total_rows, &fold_index, &line_at);

        // Diag overlay pass: apply underline / style over visible char
        // columns. Only supported in Wrap::None mode; wrap is a future
        // concern. Overlays beyond the visible horizontal scroll are
        // skipped silently.
        if matches!(viewport.wrap, Wrap::None) && !self.diag_overlays.is_empty() {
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
                let Some(sr) = rendered
                    .screen_to_doc
                    .iter()
                    .position(|&d| d == Some(overlay.row))
                else {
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

impl<R: StyleResolver> BufferView<'_, R> {
    fn paint_rows<'a>(
        &self,
        term_buf: &mut TermBuffer,
        ctx: &RenderContext<'_>,
        line_at: &impl Fn(usize) -> std::borrow::Cow<'a, str>,
    ) -> PaintedRows {
        let area = ctx.area;
        let text_area = ctx.text_area;
        let viewport = *self.viewport;
        let top_row = viewport.top_row;
        let top_col = viewport.top_col;
        let wrap_mode = viewport.wrap;
        let seg_width = if viewport.text_width > 0 {
            viewport.text_width
        } else {
            text_area.width
        };
        // Cursorline lands on the overridden row (unfocused window's saved
        // cursor) when set, else the buffer's live cursor row.
        let cursor_line_row = self.cursor_line_row.unwrap_or(ctx.cursor.row);
        let mut doc_row = top_row;
        let mut screen_row: u16 = 0;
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
        while doc_row < ctx.total_rows && screen_row < area.height {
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
            if ctx.fold_index.hidden_at(doc_row) {
                doc_row += 1;
                continue;
            }
            let folded_at_start = ctx.fold_index.marker_at(doc_row);
            let line_owned = line_at(doc_row);
            let line: &str = &line_owned;
            let row_spans = self.spans.get(doc_row).map_or(&[][..], Vec::as_slice);
            let tab_width = self.viewport.effective_tab_width();
            let sel_range = self
                .selection
                .and_then(|s| s.row_span_on(doc_row, line, tab_width));
            let is_cursor_row = doc_row == cursor_line_row;
            if let Some(fold) = folded_at_start {
                if let Some(gutter) = self.gutter {
                    self.paint_gutter(term_buf, area, screen_row, doc_row, gutter);
                    self.paint_signs(
                        term_buf,
                        area,
                        screen_row,
                        doc_row,
                        gutter,
                        ctx.signs_by_row,
                    );
                    self.paint_fold_column(term_buf, area, screen_row, doc_row, gutter, ctx.folds);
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
                    ctx.cursor.col,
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
                    .any(|&(s, e)| ctx.cursor.col >= s && ctx.cursor.col < e);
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
                .any(|&(s, e)| ctx.cursor.col >= s && ctx.cursor.col < e);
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
                Wrap::Char | Wrap::Word => {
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
                            ctx.signs_by_row,
                        );
                        self.paint_fold_column(
                            term_buf, area, screen_row, doc_row, gutter, ctx.folds,
                        );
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
                    ctx.cursor.col,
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
        PaintedRows {
            screen_row,
            search_hit_at_cursor_col,
            screen_to_doc,
        }
    }

    /// Tilde pass: paint `~` on every screen row past the last buffer
    /// line (vim's NonText marker). Gutter on those rows stays blank.
    fn paint_eob_rows(
        &self,
        term_buf: &mut TermBuffer,
        area: Rect,
        text_area: Rect,
        mut screen_row: u16,
    ) -> u16 {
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
        screen_row
    }

    /// EOL virtual-text pass (#202): paint host hints after row text.
    fn paint_eol_hints<'a>(
        &self,
        term_buf: &mut TermBuffer,
        text_area: Rect,
        screen_to_doc: &[Option<usize>],
        line_at: &impl Fn(usize) -> std::borrow::Cow<'a, str>,
    ) {
        if self.eol_hints.is_empty() {
            return;
        }
        let top_col = self.viewport.top_col;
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
            paint_virtual_text(term_buf, (x, y), right, &hint.text, hint.style);
        }
    }

    /// Cursorcolumn pass: layer the bg over the cursor's visible
    /// column once every row is painted so it composes on top of
    /// syntax / cursorline backgrounds without disturbing fg.
    /// Skipped when wrapping — the cursor's screen x depends on the
    /// segment it lands in, and vim's cursorcolumn semantics with
    /// wrap are fuzzy. Revisit if it bites.
    fn paint_cursor_column<'a>(
        &self,
        term_buf: &mut TermBuffer,
        text_area: Rect,
        cursor: hjkl_buffer::Position,
        screen_row: u16,
        search_hit_at_cursor_col: &[bool],
        line_at: &impl Fn(usize) -> std::borrow::Cow<'a, str>,
    ) {
        // The column is a CHAR index; the screen is measured in cells, so it
        // has to go through the same tab expansion `paint_row` applies or the
        // bar drifts left of the cursor by one cell per tab on that line.
        let top_col = self.viewport.top_col;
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
        if matches!(self.viewport.wrap, Wrap::None)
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
    }

    /// Colorcolumn pass: paint vertical ruler(s) under syntax.
    /// Applied only in `Wrap::None` mode; skips indices that are
    /// scrolled out of the visible horizontal window.
    fn paint_color_columns(&self, term_buf: &mut TermBuffer, text_area: Rect, screen_row: u16) {
        if !matches!(self.viewport.wrap, Wrap::None) || self.colorcolumn_cols.is_empty() {
            return;
        }
        let top_col = self.viewport.top_col;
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

    /// Indent guides pass: paint guide characters at shiftwidth-aligned
    /// columns on every visible row that has sufficient leading whitespace.
    /// Only active in `Wrap::None` mode. Computes leading visual width per
    /// screen row from the pre-fetched line strings.
    fn paint_indent_guides<'a>(
        &self,
        term_buf: &mut TermBuffer,
        area: Rect,
        text_area: Rect,
        total_rows: usize,
        fold_index: &FoldIndex,
        line_at: &impl Fn(usize) -> std::borrow::Cow<'a, str>,
    ) {
        if !matches!(self.viewport.wrap, Wrap::None)
            || !self.indent_guides_enabled
            || self.indent_guide_shiftwidth == 0
        {
            return;
        }
        let top_row = self.viewport.top_row;
        let top_col = self.viewport.top_col;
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
                                cell.set_char(sanitize_cell(self.indent_guide_char));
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
}

#[cfg(test)]
mod tests;
