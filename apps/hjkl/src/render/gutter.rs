//! The widths of the window gutters.

use crate::app::{
    App,
    window,
};

/// Widest line-number gutter across all open (non-explorer) buffers, so the
/// number column can be sized to the biggest file and the text column stays put
/// when switching buffers. Buffers with line numbers off contribute 0.
///
/// Deliberately `is_explorer`, NOT `is_special` (#63 Phase 5 audit): this set
/// must be exactly the set of windows that RENDER a gutter, and the explorer
/// is the only gutterless one — the quickfix dock and the `q:` window draw
/// their gutters like any other window (vim's quickfix window honours
/// `'number'` too). Excluding them from the max while `render_window` still
/// sizes their number column to it would make their own text column narrower
/// than the numbers they draw. [`stable_gutter_extra`] and
/// [`rendered_gutter_width`] partition on the same line for the same reason;
/// all three move together or not at all.
pub fn max_lnum_width(app: &App) -> u16 {
    app.slots()
        .iter()
        .enumerate()
        .filter(|(_, s)| !s.is_explorer())
        .map(|(idx, slot)| {
            let mut has_window = false;
            let mut max_w = 0u16;
            for (wid, w) in app.windows.iter().enumerate() {
                if let Some(w) = w.as_ref()
                    && w.slot == idx
                {
                    has_window = true;
                    let w_lnum = app
                        .window_editors
                        .get(&wid)
                        .map_or_else(|| slot.lnum_width(), |e| e.lnum_width());
                    max_w = max_w.max(w_lnum);
                }
            }
            if has_window { max_w } else { slot.lnum_width() }
        })
        .max()
        .unwrap_or(0)
}

/// Stable `(sign_column_width, fold_column_width)` reserved for ALL non-explorer
/// buffers — sized to the max each would need across every open buffer. This
/// keeps the text column from shifting when a diagnostic/git sign (or a fold)
/// appears in one buffer but not another (or scrolls in/out of view): once any
/// buffer needs a sign/fold column, it's reserved everywhere.
///
/// The sign decision uses whether a buffer has ANY signs (not just ones in the
/// current viewport), so scrolling within a buffer doesn't jiggle either.
///
/// `is_explorer` rather than `is_special` on purpose — see
/// [`max_lnum_width`]: the explorer is the only gutterless window.
pub fn stable_gutter_extra(app: &App) -> (u16, u16) {
    use hjkl_engine::types::SignColumnMode;
    let mut sign_w = 0u16;
    let mut fold_w = 0u16;
    for (idx, slot) in app
        .slots()
        .iter()
        .enumerate()
        .filter(|(_, s)| !s.is_explorer())
    {
        let has_any_signs = !slot.diag_signs.is_empty()
            || !slot.diag_signs_lsp.is_empty()
            || !slot.git_signs.is_empty();
        let has_folds = slot.buffer().has_folds();
        let mut accumulate = |st: &hjkl_engine::Settings| {
            let sw = match st.signcolumn {
                SignColumnMode::Yes => 1,
                SignColumnMode::No => 0,
                SignColumnMode::Auto => u16::from(has_any_signs),
            };
            sign_w = sign_w.max(sw);
            let fw = (st.foldcolumn.min(12) as u16).max(u16::from(has_folds));
            fold_w = fold_w.max(fw);
        };
        let mut has_window = false;
        for (wid, w) in app.windows.iter().enumerate() {
            if let Some(w) = w.as_ref()
                && w.slot == idx
            {
                has_window = true;
                let st = app
                    .window_editors
                    .get(&wid)
                    .map_or_else(|| slot.settings(), |e| e.settings());
                accumulate(st);
            }
        }
        if !has_window {
            accumulate(slot.settings());
        }
    }
    // Window-level folds: the shared buffer only holds the focused window's
    // set, so an unfocused window with folds wouldn't be seen by the loop
    // above. Reserve the fold column if ANY window's snapshot has folds.
    if fold_w == 0 && app.window_folds.values().any(|f| !f.is_empty()) {
        fold_w = 1;
    }
    (sign_w, fold_w)
}

/// Total rendered gutter width (sign + number + fold cells) for `slot_idx`,
/// matching exactly what `render_window` draws: the number column is sized to
/// the cross-buffer max, and the sign/fold columns are the stable reserved
/// widths. The explorer pane is gutterless (0) — and only the explorer, which
/// is what `render_window` itself draws (`is_explorer_slot` there); this is
/// the single source of truth shared with the mouse hit-test so clicks map to
/// the right column even when the gutter is widened beyond the buffer's own
/// line-count width, so the two must agree exactly.
pub fn rendered_gutter_width(app: &App, win_id: window::WindowId) -> u16 {
    let Some(Some(win)) = app.windows.get(win_id) else {
        return 0;
    };
    let slot_idx = win.slot;
    let Some(slot) = app.slots().get(slot_idx) else {
        return 0;
    };
    if slot.is_explorer() {
        return 0;
    }
    let (sign_w, fold_w) = stable_gutter_extra(app);
    // lnum_width depends on per-window `number`/`relativenumber` (#151 Phase D) —
    // read this window's editor so the mouse gutter matches render_window's.
    let own_lnum = app
        .window_editors
        .get(&win_id)
        .map_or_else(|| slot.lnum_width(), |e| e.lnum_width());
    let num_gw = if own_lnum > 0 { max_lnum_width(app) } else { 0 };
    sign_w + num_gw + fold_w
}
