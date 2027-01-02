//! TUI mouse support for `apps/hjkl` — Phase 1 + Phase 2 (issue #114).
//!
//! This module owns:
//!
//! - [`cell_to_doc`] — cell-space → doc-space translator using the window's
//!   stored `last_rect`, viewport, and gutter geometry.
//! - [`hit_test_window`] — map a terminal cell to a `WindowId`.
//! - [`hit_test_zone`] — classify a click into [`Zone`] (Code / Gutter / TabBar / None).
//! - [`hit_test_border`] — detect clicks on split dividers (Phase 9).
//! - [`MouseClickTracker`] — double/triple-click state machine.
//!
//! The engine receives only doc-space coordinates via the host-agnostic
//! primitives added in `hjkl-engine` 0.8.0 (`mouse_click_doc`,
//! `mouse_extend_drag_doc`, etc.). All cell-geometry knowledge lives here.
//!
//! **Wide-char note**: `hjkl_buffer::visual_col_to_char_col` /
//! `char_col_to_visual_col` measure each char with the same rule the buffer
//! renderer's `paint_row` uses — `unicode-width` per char, tab stops from the
//! visual column, zero-width combining marks folded into the preceding cell.
//! Clicking either cell of a double-width glyph therefore lands on that glyph,
//! as in vim. See the `hjkl_buffer::geom` module docs for the two deliberate
//! divergences from vim (control chars, emoji presentation sequences).

mod border;
mod click;
mod coords;
mod hit;
#[cfg(test)]
mod tests;

use super::window;

pub use border::{
    BorderDrag,
    SPLIT_MIN_SIZE_COLS,
    SPLIT_MIN_SIZE_ROWS,
    SplitOrientation,
    hit_test_border,
};
pub use click::{
    MouseClickTracker,
    word_bounds,
};
pub use coords::{
    blame_hover_doc_row,
    cell_to_doc,
    doc_to_cell,
    hit_test_window,
};
pub use hit::{
    Zone,
    hit_test_zone,
};
// For the tests outside this module.
#[cfg(test)]
pub use hit::{
    buffer_line_x_ranges,
    tab_x_ranges,
};

fn rect_contains(rect: window::LayoutRect, col: u16, row: u16) -> bool {
    col >= rect.x && col < rect.x + rect.w && row >= rect.y && row < rect.y + rect.h
}
