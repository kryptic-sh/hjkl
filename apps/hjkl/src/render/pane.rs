//! What a window's pane reads and updates before it is drawn.

use crate::app::{
    App,
    window,
};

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

/// Copy what drawing needs out of the window's editor (or its slot's).
pub(super) fn pane_state(app: &App, win_id: window::WindowId, slot_idx: usize) -> PaneState {
    // Per-window state (#151 Phase D): settings, cursor, viewport, blame-view
    // come from THIS window's editor. Buffer + syntax spans + per-buffer
    // metadata (blame data, diag/git signs) stay on the slot editor (shared).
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
    // `listchars: ListChars` field is borrowed later, in `render_window` — AFTER
    // the mutable-viewport block — so its immutable `app` borrow doesn't
    // collide with the `get_mut` there.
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
