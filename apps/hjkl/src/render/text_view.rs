//! Drawing a window's buffer text with the `BufferView` widget.

use super::{
    annotations::{
        RowMarks,
        row_marks,
    },
    buffer_background_style,
    cursor_line_bg,
    gutter::pane_gutter,
    pane::{
        Pane,
        PaneState,
    },
};
use crate::app::{
    App,
    window,
};
use hjkl_buffer::Viewport;
use hjkl_buffer_tui::BufferView;
use hjkl_engine::Query;
use hjkl_vim::VimEditorExt;
use ratatui::{
    Frame,
    layout::Rect,
    style::{
        Color,
        Style,
    },
};

/// Where the renderer put the rows, for what paints over them afterwards.
pub(super) struct RowPlan {
    pub(super) box_mode: bool,
    pub(super) blame_box_plan: Vec<hjkl_buffer_tui::render::BlameRow>,
    pub(super) diff_filler_plan: Option<hjkl_buffer_tui::render::DiffFiller>,
}

/// Render the pane's buffer text, gutter and decorations.
pub(super) fn draw_text(
    frame: &mut Frame,
    app: &App,
    pane: &Pane,
    state: &PaneState,
    show_cursor: bool,
    search_rows: (usize, usize),
    explorer_render: Option<&crate::app::explorer::ExplorerRenderData>,
) -> RowPlan {
    let Pane {
        win_id,
        slot_idx,
        is_focused,
        is_explorer: is_explorer_slot,
        area,
        ..
    } = *pane;
    let PaneState {
        w_cursor_row,
        w_cursor_col,
        w_is_blame,
        nu,
        rnu,
        cul,
        cuc,
        list_active,
        indent_guides_enabled,
        indent_guide_char,
        indent_guide_shiftwidth,
        fold_enabled,
        ..
    } = *state;
    let (populate_top, populate_bot) = search_rows;
    // Borrow the owned `Settings` field (`listchars: ListChars`) for the rest
    // of the draw instead of cloning the whole struct (#312). Bound AFTER
    // `publish_viewport_size` so this immutable `app` borrow doesn't collide
    // with the `get_mut` there.
    let settings_ref = app
        .window_editors
        .get(&win_id)
        .map_or_else(|| app.slots()[slot_idx].settings(), |e| e.settings());
    let listchars_ref = &settings_ref.listchars;

    let gutter = pane_gutter(app, pane.gutter, nu, rnu, w_cursor_row);

    let viewport_ref: &Viewport = &pane.viewport;
    let vp_top = viewport_ref.top_row;

    let RowMarks {
        visible_signs,
        diag_overlays,
        eol_hints,
    } = row_marks(app, slot_idx, is_focused, state, vp_top, area);

    // Visual selection belongs to the focused window only. The selection is
    // editor state shared by every window on the same slot, so an unfocused
    // split would otherwise paint the active window's selection too.
    let selection = if is_focused {
        app.window_editors
            .get(&win_id)
            .and_then(|e| e.buffer_selection())
    } else {
        None
    };
    // styled_spans / style_table live on the window editor, not the slot
    // (#151 Stage 2b — see `App::install_syntax_spans_for_slot`): a buffer
    // open in N splits gets N independent installs, and a span's `style` id
    // only resolves correctly against the SAME editor's style table that
    // assigned it. `syntax_glue::recompute_and_install` installs into every
    // window showing a slot, so a live window editor always has spans by the
    // time it's focused enough to render with signs/gutter; the fallback
    // here (no window editor yet) is the same "should not happen" case as
    // elsewhere and just renders unstyled.
    let buffer_spans: &[Vec<hjkl_buffer::Span>] = app
        .window_editors
        .get(&win_id)
        .map_or(&[][..], |e| e.buffer_spans());

    let (search_pattern_owned, search_ranges) =
        search_highlight(app, win_id, populate_top, populate_bot);
    let search_pattern = search_pattern_owned.as_ref();

    let search_bg = if search_pattern.is_some() {
        app.theme.ui.search_match_style()
    } else {
        Style::default()
    };

    // Borrow this window editor's style table (#312) instead of cloning the
    // whole `Vec<Style>` per window per frame — the resolver only reads it. The
    // borrow lives until the `BufferView` is rendered below; no `app` mutation
    // happens in between (the only `get_mut` is in `publish_viewport_size`).
    let style_table = app
        .window_editors
        .get(&win_id)
        .map_or(&[][..], |e| e.style_table());
    let resolver = |id: u32| {
        hjkl_engine_tui::style_to_ratatui(style_table.get(id as usize).copied().unwrap_or_default())
    };

    let (cursor_line_style, cursor_column_style) = cursor_styles(app, cul, cuc, show_cursor);

    // Colorcolumn indices (1-based) — rendered under syntax. Parsed by
    // `refresh_colorcolumn_memo`, once per distinct `colorcolumn` string
    // rather than once per window per frame.
    let cc_cols: &[u16] = &app.colorcolumn_memo.1;
    let cc_style = Style::default().bg(app.theme.ui.colorcolumn_bg);

    let indent_guide_active_col = active_indent_col(app, slot_idx, is_focused, state);

    // Boxed-blame layout: when the blame view is on (Wrap::None), build a
    // render plan that frames each commit run in a box (titled top border,
    // `│` sides, bottom border). The engine's cursor/scroll stays authoritative
    // — this only changes how the viewport is painted.
    let box_mode = w_is_blame && matches!(pane.viewport.wrap, hjkl_buffer::Wrap::None);
    let blame_box_plan = boxed_blame_rows(app, slot_idx, box_mode, &pane.viewport, area);

    // ── Explorer conceals: hide the <US><id> tail on each non-root line ─────
    //
    // When this slot is the explorer and debug_mode is off, there is one Conceal
    // per buffer line that contains a Unit Separator (U+001F). The conceal
    // covers [byte of US .. end of line] with an empty replacement so the tail
    // is invisible. The buffer text itself is unchanged; only the rendered cells
    // differ. In debug_mode the raw ids are shown for diagnostics.
    // Built (with the rest of the explorer render data) by
    // `explorer_render_data`.
    let explorer_conceals: &[hjkl_buffer_tui::Conceal] =
        explorer_render.map_or(&[][..], |d| d.conceals.as_slice());

    // Diff-mode filler plan (#250): blank rows that keep the two diff windows
    // aligned. Built once and reused by the renderer, the cursor placement, and
    // the diff-band overlay so all three agree on screen rows.
    let diff_filler_plan = app.diff_filler_plan(win_id);

    let open_folds = opened_folds(app, win_id, slot_idx, is_focused, fold_enabled);

    let view = BufferView {
        buffer: app.slots()[slot_idx].buffer(),
        viewport: viewport_ref,
        selection,
        resolver: &resolver,
        cursor_line_bg: cursor_line_style,
        // Cursorline row = THIS window's own editor cursor (`w_cursor_row`), the
        // same single source of truth (#151) that relative line numbers, indent
        // guides, and EOL hints above already key off. It resolves correctly for
        // both cases: the focused window's authoritative cursor is its window
        // editor, and each unfocused split keeps its own saved cursor — so the
        // ghost line stays put when a sibling window on the same buffer moves.
        //
        // Passing it explicitly (rather than `None` → the renderer's slot-buffer
        // fallback) matters because `BufferView.buffer` is the SHARED slot
        // editor's buffer, whose cursor is a distinct object from the focused
        // window editor's cursor; the two can diverge, and the fallback would
        // then paint the cursorline on the wrong row.
        cursor_line_row: Some(w_cursor_row),
        // Same reason as `cursor_line_row` directly above, for the other axis.
        // Without it the bar reads the shared slot buffer's cursor, which no
        // window moves — so `:set cuc` painted column 0 for the whole session.
        cursor_column: Some(w_cursor_col),
        // The explorer is a tree, not code — don't tint folded directory rows.
        fold_line_bg: if is_explorer_slot {
            Style::default()
        } else {
            Style::default().bg(app.theme.ui.fold_line_bg)
        },
        // Unfocused windows render their OWN fold snapshot (window-level folds);
        // the shared buffer holds only the focused window's set. Focused window:
        // `None` reads the live `buffer.folds()`. Under `:set nofoldenable`
        // both go through `open_folds` instead — see its definition.
        folds_override: if !fold_enabled {
            Some(open_folds.as_slice())
        } else if is_focused {
            None
        } else {
            app.window_folds.get(&win_id).map(Vec::as_slice)
        },
        cursor_column_bg: cursor_column_style,
        selection_bg: Style::default().bg(Color::Blue),
        cursor_style: Style::default(),
        gutter,
        search_bg,
        signs: &visible_signs,
        conceals: explorer_conceals,
        spans: buffer_spans,
        search_pattern,
        search_ranges,
        non_text_style: Style::default().fg(app.theme.ui.non_text),
        show_eob: app.slots()[slot_idx].features.end_of_buffer,
        diag_overlays: &diag_overlays,
        colorcolumn_cols: cc_cols,
        colorcolumn_style: cc_style,
        listchars: if list_active {
            Some(listchars_ref)
        } else {
            None
        },
        indent_guides_enabled,
        indent_guide_char,
        indent_guide_shiftwidth,
        indent_guide_fg: app.theme.ui.indent_guide_fg,
        indent_guide_active_fg: app.theme.ui.indent_guide_active_fg,
        indent_guide_active_col,
        // Inline EOL ghost text (cursor line): diagnostics + git blame.
        eol_hints: &eol_hints,
        blame_plan: if box_mode {
            Some(&blame_box_plan)
        } else {
            None
        },
        diff_filler: diff_filler_plan.as_ref(),
        // Terminal-background painting (#303): fill the text area + gutter with
        // the theme's editor background so the terminal's own bg doesn't show
        // through. `transparent = true` in config clears it (no fill), restoring
        // vim's see-through behaviour.
        background: buffer_background_style(app),
    };
    frame.render_widget(view, area);

    RowPlan {
        box_mode,
        blame_box_plan,
        diff_filler_plan,
    }
}

/// This window's armed search pattern and its cached match ranges.
fn search_highlight(
    app: &App,
    win_id: window::WindowId,
    populate_top: usize,
    populate_bot: usize,
) -> (
    Option<regex::Regex>,
    Option<hjkl_buffer_tui::SearchRanges<'_>>,
) {
    // `:set nohlsearch` suppresses the highlight while leaving the pattern
    // ARMED, so `n` / `N` keep working — that is what distinguishes the option
    // from the `:nohlsearch` command, which disarms the pattern itself.
    // Dropping the pattern here (rather than downstream) turns off both the
    // per-row range cache and the match style in one place.
    let search_pattern_owned = app
        .window_editors
        .get(&win_id)
        .filter(|e| e.settings().hlsearch)
        .and_then(|e| e.search_state().pattern.clone());
    let search_pattern = search_pattern_owned.as_ref();
    // Engine-computed per-row match cache. Only expose the rows repopulated
    // THIS frame (`[populate_top, populate_bot)`), carried as `(base, covered)`
    // so the widget indexes relative to `base`. `dirty_gen` is a single global
    // counter, so a leftover `matches[row]` from a prior frame is stale after
    // any edit until repopulated; rows outside this window fall back to
    // `search_pattern` (the regex), so no highlight is ever wrong or lost.
    let search_ranges: Option<hjkl_buffer_tui::SearchRanges<'_>> = if search_pattern.is_some() {
        app.window_editors.get(&win_id).map(|e| {
            let m = e.search_state().matches.as_slice();
            let end = m.len().min(populate_bot);
            let base = populate_top.min(end);
            (base, &m[base..end])
        })
    } else {
        None
    };
    (search_pattern_owned, search_ranges)
}

/// The `cursorline` and `cursorcolumn` styles.
fn cursor_styles(app: &App, cul: bool, cuc: bool, show_cursor: bool) -> (Style, Style) {
    // Resolve cursorline / cursorcolumn styles for this window. The cursor line
    // stays visible on UNFOCUSED windows too (e.g. the explorer's selection when
    // focus is in the editor), painted with a fainter bg and without the cursor.
    let cursor_line_style = if cul {
        if show_cursor {
            cursor_line_bg(&app.theme.ui)
        } else {
            Style::default().bg(app.theme.ui.cursor_line_inactive_bg)
        }
    } else {
        Style::default()
    };
    let cursor_column_style = if show_cursor && cuc {
        Style::default().bg(app.theme.ui.cursor_column_bg)
    } else {
        Style::default()
    };
    (cursor_line_style, cursor_column_style)
}

/// The indent guide to highlight as the cursor's own.
fn active_indent_col(
    app: &App,
    slot_idx: usize,
    is_focused: bool,
    state: &PaneState,
) -> Option<usize> {
    let PaneState {
        w_cursor_row,
        indent_guides_enabled,
        indent_guide_shiftwidth,
        indent_guide_tabstop,
        ..
    } = *state;
    // Compute indent guide active column from the cursor row's leading whitespace.
    // The active column is the deepest guide column at the cursor's indent level:
    //   active_col = floor((leading_vcols - 1) / sw) * sw
    // Returns None when sw == 0 or the cursor row has no leading whitespace.
    // Only the focused window highlights its active indent column — it keys off
    // the shared editor cursor, so an unfocused window would otherwise track the
    // active window's cursor instead of staying put.
    if is_focused && indent_guides_enabled && indent_guide_shiftwidth > 0 {
        let cursor_row = w_cursor_row;
        let rope = app.slots()[slot_idx].buffer().rope();
        let cursor_line = hjkl_buffer::rope_line_str(&rope, cursor_row);
        let tab_width = indent_guide_tabstop.max(1);
        let leading_vcols = hjkl_buffer::leading_visual_width(&cursor_line, tab_width);
        if leading_vcols >= indent_guide_shiftwidth {
            // paint_row paints guides at sw, 2*sw, ... while
            // `guide_col < leading_vcols`. Deepest painted is
            // ((L - 1) / sw) * sw.
            let level = (leading_vcols - 1) / indent_guide_shiftwidth;
            Some(level * indent_guide_shiftwidth)
        } else {
            None
        }
    } else {
        None
    }
}

/// The boxed-blame render plan, empty outside box mode.
fn boxed_blame_rows(
    app: &App,
    slot_idx: usize,
    box_mode: bool,
    viewport: &Viewport,
    area: Rect,
) -> Vec<hjkl_buffer_tui::render::BlameRow> {
    if box_mode {
        let s = &app.slots()[slot_idx];
        let vp_top = viewport.top_row;
        let line_count = s.buffer().line_count() as usize;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        let buf = s.buffer();
        crate::app::git_hunks::build_blame_box_plan(
            &s.blame,
            line_count,
            |r| buf.is_row_hidden(r),
            vp_top,
            area.height as usize,
            now,
        )
    } else {
        Vec::new()
    }
}

/// An all-open copy of the window's folds while `foldenable` is off, else empty.
fn opened_folds(
    app: &App,
    win_id: window::WindowId,
    slot_idx: usize,
    is_focused: bool,
    fold_enabled: bool,
) -> Vec<hjkl_buffer::Fold> {
    // `:set nofoldenable` (vim's `zn`) shows every line while KEEPING each
    // fold's closed state, so `zi` restores exactly what was folded. Render an
    // all-open copy of this window's folds; the stored folds are untouched.
    // Only allocated while foldenable is off — normally this is an empty Vec.
    if fold_enabled {
        Vec::new()
    } else {
        let mut fs = if is_focused {
            app.slots()[slot_idx].buffer().folds()
        } else {
            app.window_folds.get(&win_id).cloned().unwrap_or_default()
        };
        for f in &mut fs {
            f.closed = false;
        }
        fs
    }
}
