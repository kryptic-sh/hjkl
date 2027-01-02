//! What a window's pane reads and updates before it is drawn.

use super::gutter::GutterWidths;
use crate::app::{
    App,
    window,
};
use hjkl_buffer::Viewport;
use hjkl_engine::Host;
use ratatui::layout::Rect;

/// The window being drawn: which one, where on screen and at what scroll.
pub(super) struct Pane {
    pub(super) win_id: window::WindowId,
    pub(super) slot_idx: usize,
    pub(super) is_focused: bool,
    pub(super) is_explorer: bool,
    /// Inside the explorer's side padding.
    pub(super) area: Rect,
    pub(super) gutter: GutterWidths,
    /// The window's viewport, its top row animated during a smooth scroll.
    pub(super) viewport: Viewport,
}

/// The cursor position, the blame-view flag and the scalar settings of one
/// window's editor.
pub(super) struct PaneState {
    pub(super) w_cursor_row: usize,
    pub(super) w_cursor_col: usize,
    pub(super) w_is_blame: bool,
    pub(super) nu: bool,
    pub(super) rnu: bool,
    pub(super) cul: bool,
    pub(super) cuc: bool,
    pub(super) list_active: bool,
    pub(super) indent_guides_enabled: bool,
    pub(super) indent_guide_char: char,
    pub(super) indent_guide_shiftwidth: usize,
    pub(super) indent_guide_tabstop: usize,
    pub(super) diagnostics_inline_mode: hjkl_engine::types::DiagInlineMode,
    pub(super) blame_inline: bool,
    pub(super) fold_enabled: bool,
}

/// Copy what drawing needs out of the window's editor, or without one out of
/// the slot.
pub(super) fn pane_state(app: &App, win_id: window::WindowId, slot_idx: usize) -> PaneState {
    // Per-window state (#151 Phase D): settings, cursor, viewport, blame-view
    // come from THIS window's editor. Buffer + syntax spans + per-buffer
    // metadata (blame data, diag/git signs) stay on the slot (shared).
    // `is_blame` has no slot-level counterpart (#151 Stage 2b — it's
    // transient per-window UI state, never meant to persist beyond a
    // window's life); default it off in the (should-not-happen) fallback.
    let (w_cursor_row, w_cursor_col, w_is_blame) = app.window_editors.get(&win_id).map_or_else(
        || {
            let c = app.slots()[slot_idx].buffer().cursor();
            (c.row, c.col, false)
        },
        |e| {
            let c = e.buffer().cursor();
            (c.row, c.col, e.is_blame())
        },
    );
    // Scalar (Copy) settings copied out of THIS window's editor (or the slot
    // fallback) without cloning the whole `Settings` struct (#312). The owned
    // `listchars: ListChars` field is borrowed later, in `draw_text` — AFTER
    // `publish_viewport_size` — so its immutable `app` borrow doesn't collide
    // with the `get_mut` there.
    let (
        nu,
        rnu,
        cul,
        cuc,
        list_active,
        indent_guides_enabled,
        indent_guide_char,
        indent_guide_shiftwidth,
        indent_guide_tabstop,
        diagnostics_inline_mode,
        blame_inline,
        fold_enabled,
    ) = {
        let st = app
            .window_editors
            .get(&win_id)
            .map_or_else(|| app.slots()[slot_idx].settings(), |e| e.settings());
        (
            st.number,
            st.relativenumber,
            st.cursorline,
            st.cursorcolumn,
            st.list,
            st.indent_guides,
            st.indent_guide_char,
            st.shiftwidth,
            st.tabstop,
            st.diagnostics_inline,
            st.blame_inline,
            st.foldenable,
        )
    };
    PaneState {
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
        indent_guide_tabstop,
        diagnostics_inline_mode,
        blame_inline,
        fold_enabled,
    }
}

/// Write the pane's size into the window's editor.
pub(super) fn publish_viewport_size(
    app: &mut App,
    win_id: window::WindowId,
    area: Rect,
    text_width: u16,
    indent_guide_tabstop: usize,
) {
    let tabstop = indent_guide_tabstop as u16;
    if let Some(e) = app.window_editors.get_mut(&win_id) {
        let vp = e.host_mut().viewport_mut();
        vp.width = text_width;
        vp.height = area.height;
        vp.text_width = text_width;
        vp.tab_width = tabstop;
        e.set_viewport_height(area.height);
    }
}

/// Fill the search match cache for the rows about to be painted and return
/// them as `(top, bottom)`.
pub(super) fn populate_search_rows(
    app: &mut App,
    win_id: window::WindowId,
    area: Rect,
) -> (usize, usize) {
    // P7: populate the engine's per-row hlsearch match cache for exactly the
    // rows this frame will paint, so `BufferView` reads cached byte ranges
    // instead of re-running the search regex on every visible line every frame.
    // The range mirrors the widget's prefetch (`viewport.top_row` for
    // `area.height` rows); the animated render top is derived the same way as
    // `vp_top` in `pane_viewport`, so the two agree. This `&mut` borrow MUST
    // finish before the long-lived immutable `settings()` / `buffer_spans()` /
    // `search_state()` borrows `draw_text` takes to build the view.
    let render_top = app
        .window_editors
        .get(&win_id)
        .map(|e| e.host().viewport().top_row)
        .unwrap_or_default();
    let populate_top = app.scroll_anim_render_top(win_id).unwrap_or(render_top);
    let populate_bot = populate_top + area.height as usize;
    if let Some(e) = app.window_editors.get_mut(&win_id) {
        e.populate_search_cache(populate_top, populate_bot);
    }
    (populate_top, populate_bot)
}

/// Re-parse `colorcolumn` when this window's string differs from the memo's.
pub(super) fn refresh_colorcolumn_memo(app: &mut App, win_id: window::WindowId, slot_idx: usize) {
    // Refresh the `colorcolumn` memo while `app` is still mutable (the parsed
    // columns are borrowed out of it by `draw_text`, after the immutable
    // `settings_ref` borrow starts). Steady state: one string compare.
    let cc_reparse = {
        let cc = app
            .window_editors
            .get(&win_id)
            .map_or_else(|| app.slots()[slot_idx].settings(), |e| e.settings())
            .colorcolumn
            .as_str();
        (app.colorcolumn_memo.0 != cc).then(|| (cc.to_string(), parse_colorcolumn(cc)))
    };
    if let Some(fresh) = cc_reparse {
        app.colorcolumn_memo = fresh;
    }
}

/// Parse a comma-separated colorcolumn string into a sorted `Vec<u16>` of
/// 1-based column indices. Non-numeric or zero entries are silently ignored.
fn parse_colorcolumn(cc: &str) -> Vec<u16> {
    if cc.is_empty() {
        return Vec::new();
    }
    let mut cols: Vec<u16> = cc
        .split(',')
        .filter_map(|s| s.trim().parse::<u16>().ok())
        .filter(|&n| n > 0)
        .collect();
    cols.sort_unstable();
    cols.dedup();
    cols
}

/// The window's viewport at the pane's size with its top row animated, and the
/// top row the scroll is heading for.
pub(super) fn pane_viewport(
    app: &App,
    win_id: window::WindowId,
    area: Rect,
    text_width: u16,
) -> (Viewport, usize) {
    // Viewport for this window: focused uses editor's live viewport (with
    // auto-scroll applied); non-focused builds one from the window's own
    // stored scroll position so it doesn't chase the focused editor.
    // This window's viewport comes from its own editor (#151 Phase D): focused
    // windows get live auto-scrolled scroll; non-focused windows keep the scroll
    // they were left at (their editor isn't dispatched while unfocused).
    let mut viewport_owned = app
        .window_editors
        .get(&win_id)
        .map(|e| *e.host().viewport())
        .unwrap_or_default();
    viewport_owned.width = text_width;
    viewport_owned.height = area.height;
    viewport_owned.text_width = text_width;

    // Smooth-scroll (#195): interpolate the RENDER top so the text
    // `BufferView` paints in `draw_text` and the overlays that key off
    // `vp_top` (signs, matchparen, hop, diff bands, the explorer devicon pass)
    // all agree on which doc rows are on screen during an active anim.
    //
    // Before this fix, `vp_top` was computed (as below) and used ONLY by
    // the overlays — `viewport_owned.top_row` (what `BufferView` actually
    // draws from, `viewport_ref` in `draw_text`) stayed at the FINAL
    // target the whole time. So the feature was visually inert (text never moved
    // during the anim) AND the overlays were misaligned relative to that
    // static text by up to `|target - start|` rows while a scroll was
    // mid-flight. Writing the animated top back into `viewport_owned`
    // before `viewport_ref` is taken fixes both at once.
    //
    // `target_top_row` (the real, un-animated top) is kept for the cursor
    // block in `cursor_cell`: `Editor::cursor_screen_pos` reads the ENGINE's
    // own live viewport (a separate object from this function's local
    // `viewport_owned` snapshot, so it's untouched by the write below) and
    // has no "compute from an arbitrary top" variant — it always resolves
    // the cursor's screen row from the target top. Left alone, the cursor
    // would now be the thing that disagrees with the animated text (the
    // exact bug this fix is closing, just moved from overlays to the
    // cursor); the cursor block re-derives the screen row from `vp_top`
    // using the same fold/wrap-aware row counting the engine uses
    // (`View::screen_rows_between`) to keep it in step.
    let target_top_row = viewport_owned.top_row;
    let vp_top = app.scroll_anim_render_top(win_id).unwrap_or(target_top_row);
    viewport_owned.top_row = vp_top;
    (viewport_owned, target_top_row)
}
