//! Screen-line and soft-wrap geometry helpers.

use hjkl_engine::Editor;
use hjkl_engine::buf_helpers::buf_line;

/// The text area's width in cells, `0` before a host has published one.
pub(super) fn screen_text_width<H: hjkl_engine::types::Host>(
    ed: &Editor<hjkl_buffer::View, H>,
) -> u16 {
    let v = ed.host().viewport();
    if v.text_width > 0 {
        v.text_width
    } else {
        v.width
    }
}

/// Whether the viewport soft-wraps, the test `move_screen_vertical` makes
/// before `gj` / `gk` walk screen lines instead of buffer rows.
pub fn screen_wraps<H: hjkl_engine::types::Host>(ed: &Editor<hjkl_buffer::View, H>) -> bool {
    let v = ed.host().viewport();
    !matches!(v.wrap, hjkl_buffer::Wrap::None) && v.text_width > 0
}

/// The screen line holding the cursor as `[start, end)` char columns of its
/// row, for `gm` / `g0` / `g^` / `g$`: the wrap segment under wrap, and without
/// it the columns from `Viewport::top_col` on that fit the text width. Cells
/// are measured as `wrap_segments` measures them, as `gj` / `gk` do.
pub(super) fn screen_line_span<H: hjkl_engine::types::Host>(
    ed: &Editor<hjkl_buffer::View, H>,
) -> (usize, usize) {
    use hjkl_buffer::{
        Wrap,
        wrap_segments,
    };
    let (row, col) = ed.cursor();
    let line = buf_line(ed.buffer(), row).unwrap_or_default();
    let v = *ed.host().viewport();
    if screen_wraps(ed) {
        let segs = wrap_segments(&line, v.text_width, v.wrap);
        return segs[hjkl_buffer::wrap::segment_for_col(&segs, col)];
    }
    let start = v.top_col.min(line.chars().count());
    let rest: String = line.chars().skip(start).collect();
    (
        start,
        start + wrap_segments(&rest, screen_text_width(ed), Wrap::Char)[0].1,
    )
}
