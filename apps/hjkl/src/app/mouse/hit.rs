//! The zones of the screen and which one a cell belongs to.

use hjkl_engine::{
    Host,
    Query,
};
use ratatui::layout::Rect;

use super::coords::{
    box_plan_doc_row,
    doc_row_at_screen_offset,
};
use super::{
    SplitOrientation,
    cell_to_doc,
    hit_test_border,
    hit_test_window,
    rect_contains,
};
use crate::app::{
    App,
    window,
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
    /// slot, left-aligned) — shown when `app.slots.len() > 1`. Always at
    /// row 0; shares the row with `TabBar` entries (right-aligned).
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
    /// Outside every known zone (e.g. the status line).
    None,
}

/// Compute the total cell width consumed by all tab labels in the unified top bar.
///
/// Tabs are right-aligned; this value is subtracted from the bar width to find
/// where the tab region begins (i.e. `start_x = bar_width - tabs_total_width()`).
pub fn tabs_total_width(app: &App) -> usize {
    let mut total = 0usize;
    for (i, tab) in app.tabs.iter().enumerate() {
        let slot_idx = app.windows[tab.focused_window]
            .as_ref()
            .map_or(0, |w| w.slot);
        let slot = &app.slots()[slot_idx];
        let base_name = slot
            .filename
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("[No Name]");
        let tab_dirty = tab.layout.leaves().iter().any(|&wid| {
            app.windows[wid]
                .as_ref()
                .is_some_and(|w| app.is_dirty(w.slot))
        });
        // Replicate the crate's rendered text exactly:
        // ` ● {n}: {name} ✕ ` (dirty) or ` {n}: {name} ✕ ` (clean).
        // hjkl_tabs_tui wraps each title as ` {display_label} ` where
        // display_label = `● {title}` when dirty or `{title}` when clean.
        let label = if tab_dirty {
            format!(
                " \u{25cf} {}: {} {} ",
                i + 1,
                base_name,
                crate::app::TAB_CLOSE_GLYPH
            )
        } else {
            format!(" {}: {} {} ", i + 1, base_name, crate::app::TAB_CLOSE_GLYPH)
        };
        let sep_len = if i == 0 { 0 } else { 1 }; // single space between tabs
        total += sep_len + label.chars().count();
    }
    total
}

/// Compute the x-position ranges for each tab label on the unified top bar.
///
/// Mirrors the layout logic in `render::top_bar::top_bar` (right-aligned tabs).
/// `start_x` is the column where tabs begin: `bar_width - tabs_total_width()`.
///
/// Each tab occupies `[start, end)` cells in absolute screen columns.
pub fn tab_x_ranges(app: &App, bar_width: u16) -> Vec<(u16, u16)> {
    let total_tabs = tabs_total_width(app);
    let start_x = (bar_width as usize).saturating_sub(total_tabs);
    let mut ranges = Vec::new();
    let mut used = start_x;

    for (i, tab) in app.tabs.iter().enumerate() {
        let slot_idx = app.windows[tab.focused_window]
            .as_ref()
            .map_or(0, |w| w.slot);
        let slot = &app.slots()[slot_idx];
        let base_name = slot
            .filename
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("[No Name]");
        let tab_dirty = tab.layout.leaves().iter().any(|&wid| {
            app.windows[wid]
                .as_ref()
                .is_some_and(|w| app.is_dirty(w.slot))
        });
        // Replicate the crate's rendered text exactly (same as tabs_total_width).
        let label = if tab_dirty {
            format!(
                " \u{25cf} {}: {} {} ",
                i + 1,
                base_name,
                crate::app::TAB_CLOSE_GLYPH
            )
        } else {
            format!(" {}: {} {} ", i + 1, base_name, crate::app::TAB_CLOSE_GLYPH)
        };
        let sep_len = if i == 0 { 0 } else { 1 }; // single space between entries
        let entry_width = sep_len + label.chars().count();

        let entry_start = (used + sep_len) as u16;
        let entry_end = (used + entry_width) as u16;
        ranges.push((entry_start, entry_end));
        used += entry_width;
    }

    ranges
}

/// Compute the x-position ranges for each entry on the buffer-line region of
/// the unified top bar. Buffers are left-aligned, starting at col 0.
///
/// `bar_width` is the full row width. `buf_budget` is the number of cells
/// available to buffers (`bar_width - tabs_total_width` when tabs are shown,
/// `bar_width` otherwise).
///
/// Mirrors `render::top_bar::buffer_entries` (separator `│` between entries,
/// label formatted as ` name ` or ` name+ ` when dirty).
pub fn buffer_line_x_ranges(app: &App, bar_width: u16) -> Vec<(u16, u16)> {
    let show_tabs = app.tabs.len() > 1;
    let tabs_len = if show_tabs { tabs_total_width(app) } else { 0 };
    let buf_budget = (bar_width as usize).saturating_sub(tabs_len);
    let mut ranges = Vec::new();
    let mut used = 0usize;
    let mut first = true;

    for (idx, slot) in app.slots().iter().enumerate() {
        // Special-pane buffers (explorer, bottom qf/loclist dock) are not
        // shown in the buffer line.
        if app.slot_is_special(idx) {
            continue;
        }
        let base_name = slot
            .filename
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("[No Name]");
        let label = if app.is_dirty(idx) {
            format!(" {}+ {} ", base_name, crate::app::TAB_CLOSE_GLYPH)
        } else {
            format!(" {} {} ", base_name, crate::app::TAB_CLOSE_GLYPH)
        };

        let sep_len = if first { 0 } else { 1 }; // single '│' between entries
        let entry_width = sep_len + label.chars().count();

        if used + entry_width > buf_budget {
            break;
        }

        let start = (used + sep_len) as u16;
        let end = (used + entry_width) as u16;
        ranges.push((start, end));
        used += entry_width;
        first = false;
    }

    ranges
}

/// Compute the picker overlay rect for the current viewport, mirroring the
/// geometry in `render::picker::picker_overlay` (80% width, 70% height, centered in
/// buf_area).
///
/// Returns `None` when no picker is open or the viewport has not been
/// initialised yet.
pub fn picker_overlay_rect(app: &App) -> Option<Rect> {
    app.picker.as_ref()?;
    let vp = app.active_editor().host().viewport();
    // Same counter as `render::frame` — see the note there.
    let show_top_bar = app.tabs.len() > 1 || app.real_slot_count() > 1;
    let top_bar_h = if show_top_bar {
        crate::app::TOP_BAR_HEIGHT
    } else {
        0
    };
    let buf_area = Rect {
        x: 0,
        y: top_bar_h,
        width: vp.width,
        height: vp.height,
    };
    // centered_rect(80, 70, buf_area)
    let width = buf_area.width.saturating_mul(80) / 100;
    let height = buf_area.height.saturating_mul(70) / 100;
    let x = buf_area.x + (buf_area.width.saturating_sub(width)) / 2;
    let y = buf_area.y + (buf_area.height.saturating_sub(height)) / 2;
    Some(Rect {
        x,
        y,
        width,
        height,
    })
}

/// Hit-test a terminal cell against the picker's result list, returning the
/// 0-based filtered-row index when the click lands on a list item.
///
/// Mirrors `render::picker::render_picker_input_and_list` geometry:
/// - The overlay area = `picker_overlay_rect`.
/// - When the source has a preview AND `area.width >= 80`, the left half is
///   the list side (split at 50%); otherwise the whole area is the list side.
/// - Inside the list side: the first 3 rows are the input block; the remainder
///   is the list block (with a 1-cell border on each side).
/// - List row `i` is at absolute terminal row `list_area.y + 1 + i`.
pub fn hit_test_picker_row(app: &App, col: u16, row: u16) -> Option<usize> {
    let area = picker_overlay_rect(app)?;

    let picker = app.picker.as_ref()?;
    let has_preview = picker.has_preview();

    // Determine the list side (left pane).
    const PREVIEW_MIN_WIDTH: u16 = 80;
    let left_area = if has_preview && area.width >= PREVIEW_MIN_WIDTH {
        Rect {
            x: area.x,
            y: area.y,
            width: area.width / 2,
            height: area.height,
        }
    } else {
        area
    };

    // Click must land in the left area.
    if !rect_contains(window::rect_to_layout(left_area), col, row) {
        return None;
    }

    // Input block occupies first 3 rows of left_area; list is the rest.
    let input_h: u16 = 3;
    if left_area.height <= input_h {
        return None;
    }
    let list_y = left_area.y + input_h;
    let list_h = left_area.height - input_h;

    // The list block has a 1-cell border; inner rows start at list_y + 1.
    if row <= list_y || row >= list_y + list_h {
        return None;
    }
    let item_idx = (row - list_y - 1) as usize;

    // Validate against the number of visible entries.
    let entry_count = picker.visible_entries().len();
    if item_idx >= entry_count {
        return None;
    }

    Some(item_idx)
}

/// Classify a terminal cell `(col, row)` into a [`Zone`].
///
/// Resolution order:
/// 1. **Picker exclusive**: when the picker is open, check `hit_test_picker_row`.
///    Returns `Zone::PickerRow` or `Zone::None`; no other zones are tested.
/// 2. If the unified top bar is visible (`app.tabs.len() > 1 ||
///    app.slots().len() > 1`) and `row == 0`:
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

    let show_tab_bar = app.tabs.len() > 1;
    // Same counter as `render::frame` — see the note there.
    let show_buffer_line = app.real_slot_count() > 1;
    let show_top_bar = show_tab_bar || show_buffer_line;

    // Terminal width fallback for bar-geometry math (windows publish their
    // last_rect every frame; before the first render we use 80 as a safe
    // default — the same value `render::frame` would compute from the area).
    let bar_width = app
        .windows
        .iter()
        .filter_map(|w| w.as_ref())
        .filter_map(|w| w.last_rect)
        .map(|r| r.w)
        .max()
        .unwrap_or(80);

    // ── 2. Unified top bar (row 0) ────────────────────────────────────────
    if show_top_bar && row == 0 {
        return top_bar_zone(app, col, bar_width, show_tab_bar, show_buffer_line);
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
fn top_bar_zone(
    app: &App,
    col: u16,
    bar_width: u16,
    show_tab_bar: bool,
    show_buffer_line: bool,
) -> Zone {
    // Check tab region first (right-aligned); tabs take priority over
    // the padding between left and right sides.
    if show_tab_bar {
        let tab_ranges = tab_x_ranges(app, bar_width);
        for (i, (start, end)) in tab_ranges.iter().enumerate() {
            if col >= *start && col < *end {
                // The close glyph is at end-2 (layout: `… ✕ `, so end-1 =
                // trailing space, end-2 = glyph). Guard: entry must be ≥3
                // cols wide to avoid misfiring on tiny truncated entries.
                if *end >= *start + 3 && col == end - 2 {
                    return Zone::TabBarClose { tab_idx: i };
                }
                return Zone::TabBar { tab_idx: i };
            }
        }
    }
    // Check buffer region (left-aligned).
    if show_buffer_line {
        let buf_ranges = buffer_line_x_ranges(app, bar_width);
        // The buffer line skips special-pane slots, so the i-th displayed
        // entry is NOT necessarily slot `i`. Map the display position to
        // the actual slot index of the i-th non-special slot.
        let real_indices: Vec<usize> = (0..app.slots().len())
            .filter(|&idx| !app.slot_is_special(idx))
            .collect();
        for (i, (start, end)) in buf_ranges.iter().enumerate() {
            if col >= *start && col < *end {
                let slot_idx = real_indices.get(i).copied().unwrap_or(i);
                // The close glyph is at end-2 (layout: `… ✕ `, so
                // end-1 = trailing space, end-2 = glyph). Guard: entry
                // must be ≥3 cols wide to avoid misfiring on tiny entries.
                if *end >= *start + 3 && col == end - 2 {
                    return Zone::BufferLineClose { slot_idx };
                }
                return Zone::BufferLine { slot_idx };
            }
        }
    }
    Zone::None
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
            doc_row_at_screen_offset(slot.buffer(), eff_top_row, rel_y as usize)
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
