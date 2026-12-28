//! Viewport-relative cursor motions.

use hjkl_buffer::Position;

use crate::types::{
    Cursor,
    Query,
};

use super::horizontal::move_first_non_blank;
use super::{
    content_row_count,
    write_cursor,
};

/// `H` — top of the visible viewport plus `offset` rows
/// (0-based; vim uses 1-based count where bare `H` = 0). Lands
/// on the first non-blank of the resolved row.
///
/// 0.0.34 (Patch C-δ.1): viewport reads route through the host.
pub fn move_viewport_top<B: Cursor + Query>(
    buf: &mut B,
    viewport: &hjkl_buffer::Viewport,
    offset: usize,
) {
    let last = content_row_count(buf).saturating_sub(1);
    let target = viewport.top_row.saturating_add(offset).min(last);
    write_cursor(buf, Position::new(target, 0));
    move_first_non_blank(buf);
}

/// `M` — middle row of the visible viewport.
pub fn move_viewport_middle<B: Cursor + Query>(buf: &mut B, viewport: &hjkl_buffer::Viewport) {
    let last = content_row_count(buf).saturating_sub(1);
    let height = viewport.height as usize;
    let visible_bot = viewport
        .top_row
        .saturating_add(height.saturating_sub(1))
        .min(last);
    let mid = (viewport.top_row + visible_bot.saturating_sub(viewport.top_row) / 2).min(last);
    write_cursor(buf, Position::new(mid, 0));
    move_first_non_blank(buf);
}

/// `L` — bottom of the visible viewport, minus `offset` rows.
pub fn move_viewport_bottom<B: Cursor + Query>(
    buf: &mut B,
    viewport: &hjkl_buffer::Viewport,
    offset: usize,
) {
    let last = content_row_count(buf).saturating_sub(1);
    let height = viewport.height as usize;
    let visible_bot = viewport
        .top_row
        .saturating_add(height.saturating_sub(1))
        .min(last);
    let target = visible_bot
        .saturating_sub(offset)
        .max(viewport.top_row)
        .min(last);
    write_cursor(buf, Position::new(target, 0));
    move_first_non_blank(buf);
}

#[cfg(test)]
mod tests {
    use hjkl_buffer::{
        Position,
        View,
    };

    use super::super::tests::at;
    use super::*;

    #[test]
    fn move_viewport_top_with_offset() {
        let mut b = View::from_str("a\nb\nc\nd\ne\nf");
        let v = hjkl_buffer::Viewport {
            top_row: 1,
            height: 4,
            ..Default::default()
        };
        move_viewport_top(&mut b, &v, 2);
        assert_eq!(at(&b), Position::new(3, 0));
    }

    #[test]
    fn move_viewport_middle_picks_center_of_visible() {
        let mut b = View::from_str("a\nb\nc\nd\ne");
        let v = hjkl_buffer::Viewport {
            top_row: 0,
            height: 5,
            ..Default::default()
        };
        move_viewport_middle(&mut b, &v);
        assert_eq!(at(&b), Position::new(2, 0));
    }

    #[test]
    fn move_viewport_bottom_with_offset() {
        let mut b = View::from_str("a\nb\nc\nd\ne");
        let v = hjkl_buffer::Viewport {
            top_row: 0,
            height: 5,
            ..Default::default()
        };
        move_viewport_bottom(&mut b, &v, 1);
        assert_eq!(at(&b), Position::new(3, 0));
    }

    #[test]
    fn move_viewport_middle_clamps_when_top_row_past_end() {
        // Simulates a stale viewport (e.g. right after a bulk delete
        // shrinks the buffer, before the viewport re-clamps): top_row
        // is past the buffer's last row. The computed middle must still
        // clamp to the last row instead of going out of bounds.
        let mut b = View::from_str("a\nb\nc");
        let v = hjkl_buffer::Viewport {
            top_row: 10,
            height: 4,
            ..Default::default()
        };
        move_viewport_middle(&mut b, &v);
        assert_eq!(at(&b), Position::new(2, 0));
    }

    #[test]
    fn move_viewport_bottom_clamps_when_top_row_past_end() {
        let mut b = View::from_str("a\nb\nc");
        let v = hjkl_buffer::Viewport {
            top_row: 10,
            height: 4,
            ..Default::default()
        };
        move_viewport_bottom(&mut b, &v, 0);
        assert_eq!(at(&b), Position::new(2, 0));
    }
}
