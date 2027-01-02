//! The zones of the screen and which one a cell belongs to.

use hjkl_engine::{
    Host,
    Query,
};
#[cfg(test)]
use ratatui::layout::Rect;
use ratatui::{
    layout::Position,
    widgets::Block,
};

use super::coords::box_plan_doc_row;
use super::{
    SplitOrientation,
    cell_to_doc,
    hit_test_border,
    hit_test_window,
};
use crate::app::{
    App,
    window,
};
use crate::render::{
    BarEntry,
    top_bar_line,
};

/// The semantic zone of a terminal cell — used by right-click dispatch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Zone {
    /// Inside the text area of a window.
    Code {
        win_id: window::WindowId,
        doc_row: usize,
        doc_col: usize,
    },
    /// Inside the gutter (line numbers / signs / fold column) of a window.
    Gutter {
        win_id: window::WindowId,
        doc_row: usize,
    },
    /// On the vim-style tab bar at the top of the screen.
    TabBar { tab_idx: usize },
    /// Click on the close glyph (`✕`) of a tab-bar entry.
    TabBarClose { tab_idx: usize },
    /// On the buffer-line region of the unified top bar (one entry per open
    /// slot, left-aligned) — shown when more than one slot is not a special
    /// pane. Always at row 0; shares the row with `TabBar` entries
    /// (right-aligned).
    BufferLine { slot_idx: usize },
    /// Click on the close glyph (`✕`) of a buffer-line entry.
    BufferLineClose { slot_idx: usize },
    /// On the status line (bottom row when no prompt/command overlay is active).
    StatusLine,
    /// On a split border (the 1-cell divider between two panes).
    SplitBorder {
        /// Orientation of the split this border belongs to.
        orientation: SplitOrientation,
        /// Border cell in terminal coordinates (col, row).
        border_cell: (u16, u16),
        /// Origin of the split's `last_rect` (x for VSplit, y for HSplit).
        split_origin: u16,
        /// Total size of the split's `last_rect`.
        split_total: u16,
    },
    /// On a visible row inside the picker overlay. `row_idx` is the
    /// 0-based index into the picker's current filtered list.
    PickerRow { row_idx: usize },
    /// Outside every known zone.
    None,
}

/// The columns `[start, end)` of each entry of a top bar `bar_width` wide that
/// `keep` keeps, left to right.
#[cfg(test)]
fn entry_ranges(app: &App, bar_width: u16, keep: fn(BarEntry) -> bool) -> Vec<(u16, u16)> {
    let mut ranges = Vec::new();
    for col in 0..bar_width {
        if let (_, Some(hit)) = top_bar_line(app, bar_width, Some(col))
            && keep(hit.entry)
        {
            let range = (hit.cols.start as u16, hit.cols.end as u16);
            if ranges.last() != Some(&range) {
                ranges.push(range);
            }
        }
    }
    ranges
}

/// The columns of the tabs on the top bar.
#[cfg(test)]
pub fn tab_x_ranges(app: &App, bar_width: u16) -> Vec<(u16, u16)> {
    entry_ranges(app, bar_width, |e| matches!(e, BarEntry::Tab { .. }))
}

/// The columns of the buffer-line entries on the top bar.
#[cfg(test)]
pub fn buffer_line_x_ranges(app: &App, bar_width: u16) -> Vec<(u16, u16)> {
    entry_ranges(app, bar_width, |e| matches!(e, BarEntry::Buffer { .. }))
}

/// The rect of the picker overlay, while one is open.
#[cfg(test)]
pub fn picker_overlay_rect(app: &App) -> Option<Rect> {
    crate::render::open_picker_areas(app).map(|a| a.area)
}

/// Hit-test a terminal cell against the picker's result list, returning the
/// 0-based filtered-row index when the click lands on a list item.
pub fn hit_test_picker_row(app: &App, col: u16, row: u16) -> Option<usize> {
    let picker = app.picker.as_ref()?;
    let areas = crate::render::open_picker_areas(app)?;

    // The rows are inside the list block's 1-cell border.
    let inner = Block::bordered().inner(areas.list);
    if !inner.contains(Position::new(col, row)) {
        return None;
    }
    let shown = crate::render::picker_rows(picker.selected, picker.matched(), inner.height.into());
    let item_idx = shown.start + usize::from(row - inner.y);
    (item_idx < shown.end).then_some(item_idx)
}

/// Classify a terminal cell `(col, row)` into a [`Zone`].
///
/// Resolution order:
/// 1. **Picker exclusive**: when the picker is open, check `hit_test_picker_row`.
///    Returns `Zone::PickerRow` or `Zone::None`; no other zones are tested.
/// 2. If the unified top bar is visible (`app.tabs.len() > 1 ||
///    app.real_slot_count() > 1`) and `row == 0`:
///    - Right side (tab region): if `col` falls in a tab range → `Zone::TabBar`.
///    - Left side (buffer region): if `col` falls in a buffer range →
///      `Zone::BufferLine`.
///    - Otherwise → `Zone::None`.
/// 3. Status line: bottom row when no overlay is active → `Zone::StatusLine`.
/// 4. Split border: `hit_test_border` → `Zone::SplitBorder`.
/// 5. Window hit-test:
///    - Gutter → `Zone::Gutter`.
///    - Text area → `Zone::Code`.
/// 6. Fallback → `Zone::None`.
pub fn hit_test_zone(app: &App, col: u16, row: u16) -> Zone {
    // ── 1. Picker is exclusive ────────────────────────────────────────────
    if app.picker.is_some() {
        return match hit_test_picker_row(app, col, row) {
            Some(row_idx) => Zone::PickerRow { row_idx },
            None => Zone::None,
        };
    }

    // Same counter as `render::draw` — see the note there.
    let show_top_bar = app.tabs.len() > 1 || app.real_slot_count() > 1;

    // ── 2. Unified top bar (row 0) ────────────────────────────────────────
    if show_top_bar && row == 0 {
        // The bar is as wide as the last frame drawn. Before the first render
        // take the widest window, or 80.
        let bar_width = app.last_frame_rect.map_or_else(
            || {
                app.windows
                    .iter()
                    .filter_map(|w| w.as_ref())
                    .filter_map(|w| w.last_rect)
                    .map(|r| r.w)
                    .max()
                    .unwrap_or(80)
            },
            |r| r.width,
        );
        return top_bar_zone(app, col, bar_width);
    }

    // ── 3. Status line (bottom row, no overlay) ───────────────────────────
    // The terminal height is the full screen rect height.
    let screen = app.screen_rect();
    let terminal_height = screen.height;
    let is_status_row = row + 1 == terminal_height; // row is 0-based
    if is_status_row && !app.overlay_active() {
        return Zone::StatusLine;
    }

    // ── 4. Split border ───────────────────────────────────────────────────
    if let Some(bh) = hit_test_border(app, col, row) {
        return Zone::SplitBorder {
            orientation: bh.orientation,
            border_cell: bh.border_cell,
            split_origin: bh.split_origin,
            split_total: bh.split_total,
        };
    }

    // ── 5. Window hit-test ────────────────────────────────────────────────
    window_zone(app, col, row)
}

/// The zone of column `col` on the unified top bar.
fn top_bar_zone(app: &App, col: u16, bar_width: u16) -> Zone {
    let (_, Some(hit)) = top_bar_line(app, bar_width, Some(col)) else {
        return Zone::None;
    };
    // The close glyph is at end-2 (layout: `… ✕ `, so end-1 = trailing space,
    // end-2 = glyph). Guard: entry must be ≥3 cols wide to avoid misfiring on
    // tiny entries.
    let close = hit.cols.len() >= 3 && usize::from(col) == hit.cols.end - 2;
    match hit.entry {
        BarEntry::Tab { tab_idx } if close => Zone::TabBarClose { tab_idx },
        BarEntry::Tab { tab_idx } => Zone::TabBar { tab_idx },
        BarEntry::Buffer { slot_idx } if close => Zone::BufferLineClose { slot_idx },
        BarEntry::Buffer { slot_idx } => Zone::BufferLine { slot_idx },
    }
}

/// The zone of a cell of a window: its gutter or its text.
fn window_zone(app: &App, col: u16, row: u16) -> Zone {
    let Some(win_id) = hit_test_window(app, col, row) else {
        return Zone::None;
    };

    let Some(Some(win)) = app.windows.get(win_id) else {
        return Zone::None;
    };
    let Some(rect) = win.last_rect else {
        return Zone::None;
    };

    let slot_idx = win.slot;
    let Some(slot) = app.slots().get(slot_idx) else {
        return Zone::None;
    };

    let line_count = slot.buffer().line_count() as usize;
    // Per-window viewport + blame view live on the window's own editor (#151
    // Phase D / Stage 2b — no slot-level fallback anymore).
    let (eff_top_row, wrap, win_is_blame) = {
        let we = app.window_editor(win_id);
        let vp = we.host().viewport();
        (vp.top_row, vp.wrap, we.is_blame())
    };

    // Same rendered gutter width as render_window / cell_to_doc.
    let gw = crate::render::rendered_gutter_width(app, win_id);

    let rel_x = col.saturating_sub(rect.x);
    let rel_y = row.saturating_sub(rect.y);

    // Box mode reserves a 1-col left frame; widen the gutter hit region by it.
    let box_mode = win_is_blame && matches!(wrap, hjkl_buffer::Wrap::None);
    let gw = gw + u16::from(box_mode);

    if rel_x < gw {
        // Click is in the gutter (or box frame) — compute doc_row only.
        let doc_row = if box_mode {
            match box_plan_doc_row(slot, eff_top_row, rect.h as usize, rel_y as usize) {
                Some(d) => d,
                None => return Zone::None, // border row
            }
        } else {
            // The row the text beside it shows: soft wrap puts more than one
            // screen row on a doc row.
            match cell_to_doc(app, win_id, rect.x + gw, row) {
                Some((d, _)) => d,
                None => return Zone::None,
            }
        };
        if doc_row < line_count {
            return Zone::Gutter { win_id, doc_row };
        }
        return Zone::None;
    }

    // Click is in the text area — delegate to cell_to_doc for the full translation.
    if let Some((doc_row, doc_col)) = cell_to_doc(app, win_id, col, row) {
        return Zone::Code {
            win_id,
            doc_row,
            doc_col,
        };
    }

    // cell_to_doc returned None (past EOF or outside rect).
    Zone::None
}
