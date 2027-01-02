//! Split dividers under the mouse: their hit test and drag state.

use super::rect_contains;
use crate::app::{
    App,
    window,
};

/// Orientation of a split border — which axis the border divides.
///
/// `Vertical` means a VSplit (side-by-side panes; the border is a vertical
/// column of `│` characters). `Horizontal` means a HSplit (stacked panes;
/// the border is a horizontal row of `─` characters).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitOrientation {
    /// VSplit — border is a vertical column dividing columns.
    Vertical,
    /// HSplit — border is a horizontal row dividing rows.
    Horizontal,
}

/// A draggable split border identified by the screen cell that IS the border,
/// plus enough context to drive resize during a drag.
#[derive(Debug, Clone, Copy)]
pub struct BorderHit {
    /// Orientation of the split that owns this border.
    pub orientation: SplitOrientation,
    /// The border cell (col, row) in terminal coordinates.
    pub border_cell: (u16, u16),
    /// The origin (x for VSplit, y for HSplit) of the split's `last_rect`.
    /// Used to convert drag position → split_pos (cells from origin).
    pub split_origin: u16,
    /// Total size (width for VSplit, height for HSplit) of the split's
    /// `last_rect`. Needed in `resize_split_to` for ratio math.
    pub split_total: u16,
    /// `true` when this border belongs to a dock's fixed split rather than an
    /// ordinary ratio split. Dock resize is delta-based against config (see
    /// `App::resize_dock_width_by`), not ratio-based — the tree path refuses
    /// to move a fixed split at all — so `split_origin` / `split_total` are
    /// unused (zeroed) for a dock hit.
    pub dock: bool,
}

/// Minimum cell size for each side of a split when drag-resizing (Phase 9).
/// VSplit: each pane must be at least this many columns wide.
/// HSplit: each pane must be at least this many rows tall.
pub const SPLIT_MIN_SIZE_COLS: u16 = 10;
pub const SPLIT_MIN_SIZE_ROWS: u16 = 3;

/// Active split-border drag state (Phase 9). Populated on `Down(Left)` when
/// the click lands on a border; cleared on `Up(Left)`.
#[derive(Debug, Clone, Copy)]
pub struct BorderDrag {
    /// Orientation of the split being resized.
    pub orientation: SplitOrientation,
    /// Origin of the split's rect (x for VSplit, y for HSplit).
    pub split_origin: u16,
    /// Total size of the split's rect (width for VSplit, height for HSplit).
    pub split_total: u16,
    /// Most recent mouse position (column for VSplit, row for HSplit).
    pub last_pos: u16,
    /// `true` when dragging a dock's border rather than an ordinary tree
    /// split. Dock drags adjust `config.explorer.width` by the
    /// per-frame delta and persist once on release; tree drags call
    /// `resize_split_to` every frame (no persistence — ratios aren't config).
    pub dock: bool,
}

/// Walk the layout tree and find the 1-cell divider under `(col, row)`.
///
/// The divider geometry is not recomputed here: it comes from
/// [`hjkl_layout::split_geometry`] applied to the split's `last_rect` (written
/// by the renderer each frame), which is the same call `render::window_view::render_layout`
/// makes to place the separator — so ratio splits and `fixed` splits alike are
/// grabbable exactly where they are drawn.
///
/// Returns `None` before the first render or when not on any border.
pub fn hit_test_border(app: &App, col: u16, row: u16) -> Option<BorderHit> {
    // Dock borders are tested FIRST. A dock's border is now a real split
    // separator, so the generic tree walk below would find it too — but it
    // would report `dock: false`, and `resize_split_to` refuses to move a
    // fixed split (vim's `winfixwidth`). A dock's size belongs to config, so
    // its drag has to be routed to `resize_dock_width_by` /
    // `resize_dock_height_by`, which is what `dock: true` selects.
    if let Some(hit) =
        hit_test_dock_border(app, col, row).or_else(|| hit_test_bottom_dock_border(app, col, row))
    {
        return Some(hit);
    }
    hit_test_border_tree(app.layout(), col, row)
}

/// Left-dock right-border hit test. The dock's `last_rect` is written by the
/// same `render_window` call every tree leaf goes through, so the border sits
/// exactly one column past `rect.x + rect.w` — where
/// [`hjkl_layout::split_geometry`] puts the separator of the fixed vertical
/// split the dock is the `a` child of.
fn hit_test_dock_border(app: &App, col: u16, row: u16) -> Option<BorderHit> {
    let dock = app.tabs[app.active_tab].left_dock.as_ref()?;
    let win = app.windows.get(dock.win_id)?.as_ref()?;
    let rect = win.last_rect?;
    let border_col = rect.x + rect.w;
    if col == border_col && row >= rect.y && row < rect.y + rect.h {
        Some(BorderHit {
            orientation: SplitOrientation::Vertical,
            border_cell: (col, row),
            split_origin: 0,
            split_total: 0,
            dock: true,
        })
    } else {
        None
    }
}

/// Bottom-dock top-border hit test — twin of [`hit_test_dock_border`], along
/// the row axis instead of the column axis. The dock is the `b` child of a
/// fixed horizontal split, whose separator is the last row of `a`, so the
/// border sits exactly one row above `rect.y`.
fn hit_test_bottom_dock_border(app: &App, col: u16, row: u16) -> Option<BorderHit> {
    let dock = app.tabs[app.active_tab].bottom_dock.as_ref()?;
    let win = app.windows.get(dock.win_id)?.as_ref()?;
    let rect = win.last_rect?;
    let border_row = rect.y.checked_sub(1)?;
    if row == border_row && col >= rect.x && col < rect.x + rect.w {
        Some(BorderHit {
            orientation: SplitOrientation::Horizontal,
            border_cell: (col, row),
            split_origin: 0,
            split_total: 0,
            dock: true,
        })
    } else {
        None
    }
}

/// Recursive worker for [`hit_test_border`], outermost split first.
///
/// The separator rect comes from [`hjkl_layout::split_geometry`] — the very
/// function `render::window_view::render_layout` draws from — so a border is grabbable
/// exactly when (and where) it is drawn, `fixed` splits included. Deriving it
/// from `ratio` here instead is what would let a fixed split's visible divider
/// and its draggable divider drift apart.
fn hit_test_border_tree(layout: &window::LayoutTree, col: u16, row: u16) -> Option<BorderHit> {
    match layout {
        window::LayoutTree::Leaf(_) => None,
        window::LayoutTree::Split {
            dir,
            ratio,
            fixed,
            a,
            b,
            last_rect,
        } => {
            let area = (*last_rect)?;
            // Match on Axis (exhaustive) so future SplitDir variants cause a
            // compile error rather than a silent runtime no-op.
            use hjkl_layout::Axis;
            let sep = hjkl_layout::split_geometry(area, *dir, *ratio, *fixed).separator;
            let hit = sep.filter(|s| rect_contains(*s, col, row)).map(|_| {
                let (orientation, split_origin, split_total) = match dir.axis() {
                    Axis::Col => (SplitOrientation::Vertical, area.x, area.w),
                    Axis::Row => (SplitOrientation::Horizontal, area.y, area.h),
                };
                BorderHit {
                    orientation,
                    border_cell: (col, row),
                    split_origin,
                    split_total,
                    dock: false,
                }
            });
            // Return this split's hit if found; otherwise recurse into children.
            if hit.is_some() {
                hit
            } else {
                hit_test_border_tree(a, col, row).or_else(|| hit_test_border_tree(b, col, row))
            }
        }
        // `LayoutTree` is `#[non_exhaustive]`; unknown variant → no border hit.
        _ => None,
    }
}
