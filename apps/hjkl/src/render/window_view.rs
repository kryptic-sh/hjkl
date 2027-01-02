//! Drawing the window tree, one pane per layout leaf.

use super::{
    cursor::emit_cursor,
    explorer_overlay::{
        explorer_render_data,
        paint_explorer,
    },
    frame_background_style,
    gutter::pane_gutter_widths,
    overlays::{
        paint_diff_bands,
        paint_hop_labels,
        paint_indent_flash,
        paint_matchparen,
        paint_substitute_match,
    },
    pane::{
        Pane,
        pane_state,
        pane_viewport,
        populate_search_rows,
        publish_viewport_size,
        refresh_colorcolumn_memo,
    },
    text_view::draw_text,
};
use crate::app::{
    App,
    window,
};
use ratatui::{
    Frame,
    layout::Rect,
    style::Style,
};

/// Draw a 1-cell-wide separator between sibling panes.
///
/// For `SplitDir::Vertical` (side-by-side panes) the separator is a column
/// of `│` characters. For `SplitDir::Horizontal` (stacked panes) it is a
/// row of `─` characters. The separator uses `theme.border` so it matches
/// the popup / picker border color without requiring a new theme field.
fn draw_separator(
    frame: &mut Frame,
    sep_rect: Rect,
    dir: window::SplitDir,
    border_color: ratatui::style::Color,
    background: Style,
) {
    use ratatui::buffer::Cell;
    // The cell is reset before the glyph goes down (so no window content bleeds
    // through a wide character), which also drops the frame's base background —
    // hence painting it back here rather than relying on what was underneath.
    let style = background.patch(Style::default().fg(border_color));
    let (glyph, glyph_width) = match dir.axis() {
        window::Axis::Col => ("│", 1u16),
        window::Axis::Row => ("─", 1u16),
    };
    let buf = frame.buffer_mut();
    match dir.axis() {
        window::Axis::Col => {
            // sep_rect is a single column; iterate rows.
            for row in sep_rect.y..sep_rect.y + sep_rect.height {
                if let Some(cell) = buf.cell_mut((sep_rect.x, row)) {
                    *cell = Cell::default();
                    cell.set_symbol(glyph);
                    cell.set_style(style);
                }
            }
        }
        window::Axis::Row => {
            // sep_rect is a single row; iterate columns.
            let mut col = sep_rect.x;
            while col < sep_rect.x + sep_rect.width {
                if let Some(cell) = buf.cell_mut((col, sep_rect.y)) {
                    *cell = Cell::default();
                    cell.set_symbol(glyph);
                    cell.set_style(style);
                    col += glyph_width;
                } else {
                    break;
                }
            }
        }
    }
}

/// Walk the layout tree and render each leaf window into its allocated rect.
/// Takes `&mut LayoutTree` so that Split nodes can record their `last_rect`
/// for use by resize commands in later phases.
///
/// The geometry itself — where each child goes, where the separator goes, and
/// how a [`hjkl_layout::Fixed`] allocation overrides `ratio` — comes from
/// [`hjkl_layout::split_geometry`], the same function
/// [`hjkl_layout::LayoutTree::window_rects`] and `mouse::hit_test_border` use.
/// The renderer descends the tree itself (rather than calling `window_rects`,
/// which returns a flat leaf list) because it has to draw the separator at
/// every internal node and record each split's `last_rect` on the way down.
pub(super) fn render_layout(
    frame: &mut Frame,
    app: &mut App,
    area: Rect,
    layout: &mut window::LayoutTree,
) {
    match layout {
        window::LayoutTree::Leaf(id) => render_window(frame, app, area, *id),
        window::LayoutTree::Split {
            dir,
            ratio,
            fixed,
            a,
            b,
            last_rect,
        } => {
            // Record the FULL rect (pre-separator) so that resize commands and
            // border drags can convert line/column deltas back to this split's
            // geometry — for fixed splits too, since `split_geometry` derives
            // both children from exactly this rect.
            *last_rect = Some(window::rect_to_layout(area));

            let border_color = app.theme.ui.border;
            let geo =
                hjkl_layout::split_geometry(window::rect_to_layout(area), *dir, *ratio, *fixed);
            let rect_a = window::layout_to_rect(geo.a);
            let rect_b = window::layout_to_rect(geo.b);
            let sep_rect = geo.separator.map(window::layout_to_rect);

            render_layout(frame, app, rect_a, a);
            render_layout(frame, app, rect_b, b);

            // Draw separator on top of both children after they render so
            // that no window content bleeds into the separator cell.
            if let Some(sep) = sep_rect {
                draw_separator(frame, sep, *dir, border_color, frame_background_style(app));
            }
        }
        // `LayoutTree` is `#[non_exhaustive]`; unknown variant → skip rendering.
        _ => {}
    }
}

/// Render a single window occupying `area`.
fn render_window(frame: &mut Frame, app: &mut App, area: Rect, win_id: window::WindowId) {
    // Record the rendered rect for Phase 2+ direction navigation.
    if let Some(win) = app.windows[win_id].as_mut() {
        win.last_rect = Some(window::rect_to_layout(area));
    }

    // Extract window metadata (then drop the borrow so we can access slots).
    let (slot_idx, is_focused) = {
        // Closed window — skip.
        let Some(win) = app.windows[win_id].as_ref() else {
            return;
        };
        (win.slot, win_id == app.focused_window())
    };

    // 1-col left/right padding for the file list so it isn't flush against
    // the pane edges.
    let mut area = area;
    if app.slots()[slot_idx].is_explorer() && area.width >= 2 {
        area.x += 1;
        area.width -= 2;
    }

    let state = pane_state(app, win_id, slot_idx);

    let is_explorer_slot = app.slots()[slot_idx].is_explorer();
    let widths = pane_gutter_widths(app, win_id, slot_idx, is_explorer_slot);
    let text_width = area
        .width
        .saturating_sub(widths.sign + widths.num + widths.fold);

    // For the focused window: publish viewport dims into the engine so
    // scrolloff math and cursor-screen-pos work correctly.
    if is_focused {
        publish_viewport_size(app, win_id, area, text_width, state.indent_guide_tabstop);
    }

    let explorer_render = explorer_render_data(app, slot_idx, is_explorer_slot);
    let search_rows = populate_search_rows(app, win_id, area);
    refresh_colorcolumn_memo(app, win_id, slot_idx);

    let (viewport_owned, target_top_row) = pane_viewport(app, win_id, area, text_width);

    let in_prompt = app.command_field.is_some()
        || app.filter_field.is_some()
        || app.search_field.is_some()
        || app.picker.is_some()
        || app.explorer_git_discard_confirm.is_some();

    // For non-focused windows, don't show cursor highlight or cursor position.
    let show_cursor = is_focused && !in_prompt;

    let pane = Pane {
        win_id,
        slot_idx,
        is_focused,
        is_explorer: is_explorer_slot,
        area,
        gutter: widths,
        viewport: viewport_owned,
    };
    let rows = draw_text(
        frame,
        app,
        &pane,
        &state,
        show_cursor,
        search_rows,
        explorer_render.as_ref(),
    );

    paint_explorer(frame, app, &pane, explorer_render.as_ref());
    paint_indent_flash(frame, app, &pane);
    paint_diff_bands(frame, app, &pane, &rows);
    paint_substitute_match(frame, app, &pane);
    paint_matchparen(frame, app, &pane, &rows, &state);
    paint_hop_labels(frame, app, &pane, &rows);

    if show_cursor {
        emit_cursor(frame, app, &pane, &rows, &state, target_top_row);
    }
}
