//! Placing the focused window's cursor.

use super::{
    gutter::GutterWidths,
    pane::{
        Pane,
        PaneState,
    },
    text_view::RowPlan,
};
use crate::app::App;
use ratatui::{
    Frame,
    style::{
        Modifier,
        Style,
    },
};

/// Show the terminal cursor: a styled cell, or the hardware bar.
pub(super) fn emit_cursor(
    frame: &mut Frame,
    app: &mut App,
    pane: &Pane,
    rows: &RowPlan,
    state: &PaneState,
    target_top_row: usize,
) {
    let area = pane.area;
    let GutterWidths {
        sign: sign_w,
        fold: fold_w,
        lnum_pad,
        ..
    } = pane.gutter;
    // Emit the terminal cursor only for the focused window.
    // extra_gutter_width = sign_w + fold_w + lnum_pad. The engine computes the
    // cursor x from the buffer's OWN line-number width; `lnum_pad` accounts for
    // the extra cells when the number column is widened to the cross-buffer max.
    // Cursor rendering. The BLOCK (normal/visual) and UNDERLINE shapes are drawn
    // as a SOFTWARE cursor — a styled cell — because the terminal's hardware
    // cursor trails/flickers during scroll redraws (ratatui flushes the cell
    // diff BEFORE repositioning it), and held-`j`/`k` scrolling happens in those
    // modes. Both keep the underlying character visible (reversed / underlined).
    //
    // The BAR (insert) shape can't be a software cursor: a thin bar AND the
    // character can't share one cell, so painting `▏` would erase the char under
    // the cursor. Insert mode uses the real HARDWARE bar instead (positioned via
    // `set_cursor_position`), which renders between cells and leaves the char
    // intact. Insert mode has no held-scroll, so the hardware cursor doesn't
    // trail there. The command/search prompt likewise keeps the hardware cursor.
    if let Some((cx, cy)) = app.active_editor_mut().cursor_screen_pos(
        area.x,
        area.y,
        area.width,
        area.height,
        sign_w + fold_w + lnum_pad,
    ) {
        let pos = cursor_cell(app, pane, rows, target_top_row, state.w_cursor_row, cx, cy);
        if let Some((cx, cy)) = pos {
            let shape = app.active_editor().host().cursor_shape();
            draw_cursor_shape(frame, shape, cx, cy);
        }
    }
}

/// The screen cell of the cursor, from the engine's `(cx, cy)`; `None` when the
/// drawn rows do not show it.
fn cursor_cell(
    app: &App,
    pane: &Pane,
    rows: &RowPlan,
    target_top_row: usize,
    w_cursor_row: usize,
    cx: u16,
    cy: u16,
) -> Option<(u16, u16)> {
    let Pane { slot_idx, area, .. } = *pane;
    let viewport_ref = &pane.viewport;
    let vp_top = viewport_ref.top_row;
    let RowPlan {
        box_mode,
        ref blame_box_plan,
        ref diff_filler_plan,
    } = *rows;
    // Boxed-blame: the cursor's screen row comes from the plan (borders
    // shift content down); the column shifts right by the box frame.
    // `None` when the cursor row scrolled past the plan's last row.
    if box_mode {
        let cur = w_cursor_row;
        blame_box_plan
            .iter()
            .position(|r| matches!(r, hjkl_buffer_tui::render::BlameRow::Buffer(d) if *d == cur))
            .map(|idx| {
                (
                    cx + hjkl_buffer_tui::render::BLAME_BOX_FRAME_LEFT,
                    area.y + idx as u16,
                )
            })
    } else if let Some(p) = diff_filler_plan.as_ref() {
        // Diff filler rows above the cursor shift it down by that many rows.
        let cur = w_cursor_row;
        if cur >= vp_top {
            let off = p.screen_offset(vp_top, cur);
            if (off as u16) < area.height {
                Some((cx, area.y + off as u16))
            } else {
                None
            }
        } else {
            Some((cx, cy))
        }
    } else {
        // Plain case (no box mode, no diff filler): `cy` came from
        // `cursor_screen_pos`, which resolves the cursor's screen row
        // from the ENGINE's own (target-top) viewport — see the
        // `target_top_row` comment in `pane_viewport`. Re-derive it from
        // `vp_top` instead, using the same fold/wrap-aware row counting the
        // engine itself uses, so the cursor tracks the animated text
        // rather than the target it's about to reach. A no-op once the
        // anim settles (`vp_top == target_top_row`, shift = 0).
        let shift: i64 = match vp_top.cmp(&target_top_row) {
            std::cmp::Ordering::Equal => 0,
            std::cmp::Ordering::Less => app.slots()[slot_idx].buffer().screen_rows_between(
                viewport_ref,
                vp_top,
                target_top_row - 1,
            ) as i64,
            std::cmp::Ordering::Greater => {
                -(app.slots()[slot_idx].buffer().screen_rows_between(
                    viewport_ref,
                    target_top_row,
                    vp_top - 1,
                ) as i64)
            }
        };
        let adj_cy = cy as i64 + shift;
        if adj_cy >= area.y as i64 && adj_cy < (area.y as i64 + area.height as i64) {
            Some((cx, adj_cy as u16))
        } else {
            // Shifted row falls off the animated viewport mid-scroll —
            // skip drawing the cursor this frame rather than clamp it
            // to a misleading edge position.
            None
        }
    }
}

/// Draw the cursor at `(cx, cy)` in `shape`.
fn draw_cursor_shape(frame: &mut Frame, shape: hjkl_engine::CursorShape, cx: u16, cy: u16) {
    match shape {
        hjkl_engine::CursorShape::Bar => {
            // Hardware bar — keeps the char under the cursor visible.
            frame.set_cursor_position((cx, cy));
        }
        hjkl_engine::CursorShape::Block => {
            if let Some(cell) = frame.buffer_mut().cell_mut((cx, cy)) {
                cell.set_style(Style::default().add_modifier(Modifier::REVERSED));
            }
        }
        hjkl_engine::CursorShape::Underline => {
            if let Some(cell) = frame.buffer_mut().cell_mut((cx, cy)) {
                cell.set_style(Style::default().add_modifier(Modifier::UNDERLINED));
            }
        }
    }
}
