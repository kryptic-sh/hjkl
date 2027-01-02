//! The gutter columns of the windows.

use hjkl_buffer_tui::{
    Gutter,
    GutterNumbers,
};
use ratatui::style::Style;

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

/// The widths of one window's gutter columns.
#[derive(Clone, Copy)]
pub(super) struct GutterWidths {
    pub(super) sign: u16,
    pub(super) fold: u16,
    pub(super) num: u16,
    /// Cells the number column is widened by beyond the buffer's own width.
    pub(super) lnum_pad: u16,
}

/// The gutter widths `render_window` draws `slot_idx` with.
pub(super) fn pane_gutter_widths(
    app: &App,
    win_id: window::WindowId,
    slot_idx: usize,
    is_explorer_slot: bool,
) -> GutterWidths {
    // Stable sign + fold columns: reserve the max width each would need across
    // ALL open buffers, so a diagnostic/git sign (or fold) appearing in one
    // buffer doesn't shift the text column when switching buffers or scrolling.
    // The explorer pane is gutterless.
    let (sign_w, fold_w) = if is_explorer_slot {
        (0, 0)
    } else {
        stable_gutter_extra(app)
    };
    // Stable line-number gutter: when this buffer shows numbers, size the column
    // to the widest needed across ALL open buffers (the biggest file's line
    // count) so switching buffers doesn't shift the text column horizontally.
    let own_lnum = app
        .window_editors
        .get(&win_id)
        .map_or_else(|| app.slots()[slot_idx].lnum_width(), |e| e.lnum_width());
    let num_gw_for_text = if own_lnum > 0 { max_lnum_width(app) } else { 0 };
    // Extra padding added to the number column beyond the buffer's own width —
    // folded into the cursor's gutter offset in `render_window` so the caret
    // stays aligned.
    let lnum_pad = num_gw_for_text.saturating_sub(own_lnum);
    GutterWidths {
        sign: sign_w,
        fold: fold_w,
        num: num_gw_for_text,
        lnum_pad,
    }
}

/// The gutter the renderer draws, or `None` when every column is empty.
pub(super) fn pane_gutter(
    app: &App,
    widths: GutterWidths,
    nu: bool,
    rnu: bool,
    w_cursor_row: usize,
) -> Option<Gutter> {
    // Relative/hybrid line numbers count from THIS window's cursor row. The
    // focused window's editor cursor is authoritative and matches its saved
    // `cursor_row`; an unfocused window must use its own saved row so its
    // relative numbers don't count from the active window's cursor.
    let cursor_row = w_cursor_row;
    let numbers = match (nu, rnu) {
        (false, false) => GutterNumbers::None,
        (true, false) => GutterNumbers::Absolute,
        (false, true) => GutterNumbers::Relative { cursor_row },
        (true, true) => GutterNumbers::Hybrid { cursor_row },
    };
    // Number-column width only (sign/fold widths are tracked separately).
    // Uses the stable cross-buffer max from `pane_gutter_widths`.
    let GutterWidths {
        sign: sign_w,
        fold: fold_w,
        num: num_gw,
        ..
    } = widths;
    if num_gw > 0 || sign_w > 0 || fold_w > 0 {
        Some(Gutter {
            width: num_gw,
            style: Style::default().fg(app.theme.ui.gutter),
            line_offset: 0,
            numbers,
            sign_column_width: sign_w,
            fold_column_width: fold_w,
        })
    } else {
        None
    }
}
