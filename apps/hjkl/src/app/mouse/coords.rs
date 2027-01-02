//! Screen cells to windows, rows and columns, and back.

use hjkl_engine::{
    Host,
    Query,
};

use super::rect_contains;
use crate::app::{
    App,
    window,
};

/// Walk the layout tree and find the `WindowId` whose `last_rect` contains
/// the given terminal cell `(col, row)`.
///
/// Uses `Window::last_rect` which the renderer writes every frame, so this is
/// always in sync with what the user sees. Returns `None` before the first
/// render (no `last_rect` yet) or when the click is outside all windows.
///
/// Docks need no separate pass: they are tree leaves too (#63 Phase 3), so
/// walking the leaves covers them.
pub fn hit_test_window(app: &App, col: u16, row: u16) -> Option<window::WindowId> {
    app.layout().leaves().into_iter().find(|&win_id| {
        matches!(app.windows.get(win_id), Some(Some(win))
            if win.last_rect.is_some_and(|rect| rect_contains(rect, col, row)))
    })
}

// ── doc_row_at_screen_offset ─────────────────────────────────────────────────

/// Map a screen-row offset (rows below the viewport top, as the renderer
/// draws them) to a document row, skipping rows hidden by closed folds —
/// the inverse of the renderer's fold-collapsing walk and the screen→doc
/// counterpart of `viewport_math::cursor_screen_row_from`. Without this,
/// clicks below a closed fold land on the wrong line.
pub fn doc_row_at_screen_offset(
    buffer: &hjkl_buffer::View,
    top_row: usize,
    screen_offset: usize,
) -> usize {
    let mut doc = top_row;
    for _ in 0..screen_offset {
        match buffer.next_visible_row(doc) {
            Some(r) => doc = r,
            None => break, // past last visible row — clamp
        }
    }
    doc
}

// ── cell_to_doc ───────────────────────────────────────────────────────────────

/// Translate a terminal cell `(cell_x, cell_y)` inside window `win_id` to a
/// doc-space `(row, col)` using the window's stored `last_rect` and viewport.
///
/// Returns `None` when:
/// - The cell is in the gutter (left of the text area).
/// - The cell is outside `last_rect`.
/// - The click lands past the last doc row (past EOF).
///
/// The `line_fn` callback looks up a line by 0-based doc row. Pass a closure
/// over `app.slots()[slot].buffer().line(row)` (or similar).
/// Resolve the document row shown at screen offset `rel_y` (rows from the
/// window top) in the boxed-blame view, via the render plan. Returns `None`
/// when that screen row is a box border (no doc row) or past the plan.
pub fn box_plan_doc_row(
    slot: &crate::app::BufferSlot,
    top_row: usize,
    height: usize,
    rel_y: usize,
) -> Option<usize> {
    use hjkl_buffer_tui::render::BlameRow;
    let buf = slot.buffer();
    let plan = crate::app::git_hunks::build_blame_box_plan(
        &slot.blame,
        buf.row_count(),
        |r| buf.is_row_hidden(r),
        top_row,
        height,
        0,
    );
    match plan.get(rel_y) {
        Some(BlameRow::Buffer(d)) => Some(*d),
        _ => None,
    }
}

/// Resolve the document row whose commit a hovered cell belongs to in the
/// BLAME view — including the virtual box border rows. The commit header
/// (`BorderTop`) maps to the run's first content line and the bottom border to
/// its last, so hovering the header shows that commit's message popup. Outside
/// box mode it falls back to the plain content row under the cell. Returns
/// `None` outside any window or past the plan / buffer.
pub fn blame_hover_doc_row(app: &App, col: u16, row: u16) -> Option<usize> {
    use hjkl_buffer_tui::render::BlameRow;
    let win_id = hit_test_window(app, col, row)?;
    let win = app.windows.get(win_id)?.as_ref()?;
    let rect = win.last_rect?;
    let slot = app.slots().get(win.slot)?;
    // Per-window viewport/is_blame read from the window editor (#151); blame
    // data is per-slot Document metadata.
    let ed = app.window_editor(win_id);
    let vp = ed.host().viewport();
    let rel_y = row.saturating_sub(rect.y) as usize;
    let buf = ed.buffer();
    let line_count = buf.line_count() as usize;

    // Non-box BLAME (soft-wrap): no virtual rows — use the plain content row.
    if !matches!(vp.wrap, hjkl_buffer::Wrap::None) {
        let d = doc_row_at_screen_offset(buf, vp.top_row, rel_y);
        return (d < line_count).then_some(d);
    }

    let plan = crate::app::git_hunks::build_blame_box_plan(
        &slot.blame,
        buf.row_count(),
        |r| buf.is_row_hidden(r),
        vp.top_row,
        rect.h as usize,
        0,
    );
    match plan.get(rel_y)? {
        BlameRow::Buffer(d) => Some(*d),
        // Commit header → the run's first content line below it.
        BlameRow::BorderTop(_) => plan.get(rel_y + 1..)?.iter().find_map(|r| match r {
            BlameRow::Buffer(d) => Some(*d),
            _ => None,
        }),
        // Bottom border → the run's last content line above it.
        BlameRow::BorderBottom => plan[..rel_y].iter().rev().find_map(|r| match r {
            BlameRow::Buffer(d) => Some(*d),
            _ => None,
        }),
    }
}

/// Inverse of the renderer's soft-wrap row expansion — mirrors
/// `hjkl_buffer::View::cursor_screen_row_from`'s forward walk (buffer.rs)
/// backward. Starting at `top_row`, walks VISIBLE doc rows (skipping
/// fold-hidden interiors exactly like [`doc_row_at_screen_offset`]),
/// expanding each into its wrap segments via the SAME `wrap_segments` the
/// renderer used, and counts screen rows until `target_screen_row` is
/// reached.
///
/// A closed fold's header row is a special case: like the renderer's
/// fold-marker branch (`render.rs` "Render the fold's first line exactly
/// like a normal line... Only the first screen segment... is needed since a
/// closed fold collapses to exactly one screen row") it always consumes
/// exactly ONE screen row regardless of wrap mode, and is mapped with the
/// plain `top_col`-relative `visual_col_to_char_col` — the same as
/// `Wrap::None` — because that's what the renderer paints it with
/// (`seg_start: top_col, seg_end: MAX`).
///
/// Clicking past the last visible row clamps to the last char of the last
/// row's last segment, matching `doc_row_at_screen_offset`'s
/// clamp-to-last-row behavior for `Wrap::None`. Returns `None` only when
/// the buffer has no rows at all.
#[allow(clippy::too_many_arguments)]
fn wrap_cell_to_doc(
    buf: &hjkl_buffer::View,
    top_row: usize,
    target_screen_row: usize,
    seg_rel_x: usize,
    fold_header_visual_col: usize,
    seg_width: u16,
    wrap: hjkl_buffer::Wrap,
    tab_width: usize,
    line_count: usize,
    line_at: &dyn Fn(usize) -> String,
) -> Option<(usize, usize)> {
    if line_count == 0 || top_row >= line_count {
        return None;
    }
    let mut row = top_row;
    let mut remaining = target_screen_row;
    loop {
        let line = line_at(row);
        let is_fold_header = buf
            .fold_at_row(row)
            .is_some_and(|f| f.closed && f.start_row == row);
        // `rows_here` = screen rows this doc row consumes. `resolve_at[i]` =
        // the char col landed on if `remaining == i`; its LAST entry also
        // doubles as the clamp target if the walk runs off the buffer end.
        let (rows_here, resolve_at): (usize, Vec<usize>) = if is_fold_header {
            (
                1,
                vec![hjkl_buffer::visual_col_to_char_col(
                    &line,
                    fold_header_visual_col,
                    tab_width,
                )],
            )
        } else {
            let segs = hjkl_buffer::wrap_segments(&line, seg_width, wrap);
            let cols = segs
                .iter()
                .map(|&seg| hjkl_buffer::char_col_for_visual_offset(&line, seg, seg_rel_x))
                .collect();
            (segs.len(), cols)
        };
        if remaining < rows_here {
            return Some((row, resolve_at[remaining]));
        }
        remaining -= rows_here;
        match buf.next_visible_row(row) {
            Some(r) => row = r,
            None => return Some((row, *resolve_at.last().unwrap())),
        }
    }
}

pub fn cell_to_doc(
    app: &App,
    win_id: window::WindowId,
    cell_x: u16,
    cell_y: u16,
) -> Option<(usize, usize)> {
    let win = app.windows.get(win_id)?.as_ref()?;
    let rect = win.last_rect?;

    if !rect_contains(rect, cell_x, cell_y) {
        return None;
    }

    let slot_idx = win.slot;
    let slot = app.slots().get(slot_idx)?;
    // Per-window viewport/is_blame from the window editor (#151); buffer content
    // is shared, blame is per-slot.
    let ed = app.window_editor(win_id);
    let buf = slot.buffer();
    let line_count = buf.line_count() as usize;
    let vp = ed.host().viewport();

    // Scroll origin MUST match what `render_window` drew with: the FOCUSED
    // window renders from the editor's live viewport (auto-scroll applied),
    // but an UNFOCUSED window renders from its own stored `top_row`/`top_col`
    // (it doesn't chase the focused editor). Using the editor viewport for an
    // unfocused window (e.g. clicking the explorer while the editor is focused)
    // maps the click off by the scroll difference — so a fold toggle hits the
    // wrong row. Mirror the renderer's choice here.
    // Scroll origin comes from this window's own editor (#151 Phase D), which is
    // exactly what render_window draws from — focused or not.
    let (eff_top_row, eff_top_col) = app.window_scroll(win_id);

    // Boxed-blame view reserves a 1-col left frame and inserts virtual border
    // rows; map clicks through the box plan and account for the frame.
    let box_mode = ed.is_blame() && matches!(vp.wrap, hjkl_buffer::Wrap::None);
    let frame = u16::from(box_mode);

    // Use the SAME rendered gutter width as `render_window` (stable cross-buffer
    // number column + reserved sign/fold) so clicks map to the correct column
    // even when the gutter is widened beyond this buffer's own line-count width.
    let gw = crate::render::rendered_gutter_width(app, win_id) + frame;

    // Relative cell offset from the window's top-left corner.
    let rel_x = cell_x.saturating_sub(rect.x);
    let rel_y = cell_y.saturating_sub(rect.y);

    // Click is inside the gutter (or box frame) → not a text click.
    if rel_x < gw {
        return None;
    }

    // Visual column inside the text area (already accounting for viewport horizontal scroll).
    let text_rel_x = rel_x - gw; // cells from text-area left edge
    let visual_col = eff_top_col.saturating_add(text_rel_x as usize);
    let tab_width = vp.effective_tab_width();

    let line_at = |row: usize| -> String {
        let rope = buf.rope();
        if row < rope.len_lines() {
            hjkl_buffer::rope_line_str(&rope, row)
        } else {
            String::new()
        }
    };

    // Soft wrap (`:set wrap`) turns each doc row into potentially several
    // screen rows via `wrap_segments`; the plain screen-row-per-doc-row walk
    // below can't invert that, so it gets its own branch. Box-blame is
    // exclusive with wrap (`box_mode` already requires `Wrap::None`).
    let wrap_active = !box_mode && !matches!(vp.wrap, hjkl_buffer::Wrap::None);

    let (doc_row, char_col) = if box_mode {
        // `None` (border row / past the plan) propagates as "not a text click".
        let doc_row = box_plan_doc_row(slot, eff_top_row, rect.h as usize, rel_y as usize)?;
        if doc_row >= line_count {
            return None; // past EOF
        }
        let char_col =
            hjkl_buffer::visual_col_to_char_col(&line_at(doc_row), visual_col, tab_width);
        (doc_row, char_col)
    } else if wrap_active {
        let seg_width = if vp.text_width > 0 {
            vp.text_width
        } else {
            rect.w.saturating_sub(gw)
        };
        wrap_cell_to_doc(
            buf,
            eff_top_row,
            rel_y as usize,
            text_rel_x as usize,
            visual_col,
            seg_width,
            vp.wrap,
            tab_width,
            line_count,
            &line_at,
        )?
    } else {
        let doc_row = doc_row_at_screen_offset(buf, eff_top_row, rel_y as usize);
        if doc_row >= line_count {
            return None; // past EOF
        }
        let char_col =
            hjkl_buffer::visual_col_to_char_col(&line_at(doc_row), visual_col, tab_width);
        (doc_row, char_col)
    };

    Some((doc_row, char_col))
}

// ── doc_to_cell ─────────────────────────────────────────────────────────────────

/// Inverse of [`cell_to_doc`]: translate a doc-space `(doc_row, char_col)` in
/// window `win_id` to the terminal cell `(cell_x, cell_y)` where that character
/// is drawn, using the window's stored `last_rect`, viewport, and gutter
/// geometry. Used to anchor the K-key hover popup at the cursor cell so it
/// reuses the same compact, content-sized popup as mouse hover.
///
/// Returns `None` when the doc row is outside the visible viewport, hidden by
/// a closed fold, or the resolved cell would fall outside the window's text
/// area.
pub fn doc_to_cell(
    app: &App,
    win_id: window::WindowId,
    doc_row: usize,
    char_col: usize,
) -> Option<(u16, u16)> {
    let win = app.windows.get(win_id)?.as_ref()?;
    let rect = win.last_rect?;

    let slot_idx = win.slot;
    let slot = app.slots().get(slot_idx)?;
    // Per-window viewport/is_blame from the window editor (#151).
    let ed = app.window_editor(win_id);
    let vp = ed.host().viewport();
    let buf = slot.buffer();

    // Row must be at or after the viewport top. Folds can only pull rows
    // BELOW vp_top onto screen (never above it), so this stays a valid
    // pre-filter even though a fold-aware screen row no longer equals
    // `doc_row - vp_top` (see the fold-aware walks below).
    let vp_top = vp.top_row;
    if doc_row < vp_top {
        return None;
    }

    let gw = crate::render::rendered_gutter_width(app, win_id);
    let tab_width = vp.effective_tab_width();
    let line_at = |row: usize| -> String {
        let rope = buf.rope();
        if row < rope.len_lines() {
            hjkl_buffer::rope_line_str(&rope, row)
        } else {
            String::new()
        }
    };

    // Box mode (BLAME, no soft-wrap) inserts virtual border rows and reserves a
    // 1-col left frame, so the screen row is the doc row's index in the render
    // plan (not `doc_row - vp_top`) and the text shifts right by the frame.
    let box_mode = ed.is_blame() && matches!(vp.wrap, hjkl_buffer::Wrap::None);
    // Soft wrap needs the full per-row `wrap_segments` expansion (Fix 3's
    // forward-mapping counterpart) since each doc row can be several screen
    // rows; box mode is exclusive with wrap already.
    let wrap_active = !box_mode && !matches!(vp.wrap, hjkl_buffer::Wrap::None);

    // `(screen_row_offset_from_vp_top, visual_x_offset_from_text_area_left)`.
    let (row_offset, rel_x) = if box_mode {
        use hjkl_buffer_tui::render::BlameRow;
        let plan = crate::app::git_hunks::build_blame_box_plan(
            &slot.blame,
            buf.row_count(),
            |r| buf.is_row_hidden(r),
            vp_top,
            rect.h as usize,
            0,
        );
        let idx = plan
            .iter()
            .position(|r| matches!(r, BlameRow::Buffer(d) if *d == doc_row))?;
        let visual_col =
            hjkl_buffer::char_col_to_visual_col(&line_at(doc_row), char_col, tab_width);
        (idx, visual_col.saturating_sub(vp.top_col))
    } else if wrap_active {
        let seg_width = if vp.text_width > 0 {
            vp.text_width
        } else {
            rect.w.saturating_sub(gw)
        };
        let mut row = vp_top;
        let mut screen_offset = 0usize;
        loop {
            if row > doc_row {
                return None; // doc_row is hidden by a closed fold
            }
            let line = line_at(row);
            let is_fold_header = buf
                .fold_at_row(row)
                .is_some_and(|f| f.closed && f.start_row == row);
            if row == doc_row {
                break if is_fold_header {
                    // Fold headers always render as ONE screen row,
                    // top_col-relative — mirrors the renderer's fold-marker
                    // branch (`seg_start: top_col, seg_end: MAX`), same as
                    // `Wrap::None`.
                    let visual_col =
                        hjkl_buffer::char_col_to_visual_col(&line, char_col, tab_width);
                    (screen_offset, visual_col.saturating_sub(vp.top_col))
                } else {
                    let segs = hjkl_buffer::wrap_segments(&line, seg_width, vp.wrap);
                    let seg_idx = hjkl_buffer::wrap::segment_for_col(&segs, char_col);
                    let rel_x =
                        hjkl_buffer::visual_offset_for_char_col(&line, segs[seg_idx].0, char_col);
                    (screen_offset + seg_idx, rel_x)
                };
            }
            let rows_here = if is_fold_header {
                1
            } else {
                hjkl_buffer::wrap_segments(&line, seg_width, vp.wrap).len()
            };
            screen_offset += rows_here;
            row = buf.next_visible_row(row)?;
        }
    } else {
        // Fold-aware, non-wrap: count only VISIBLE rows between vp_top and
        // doc_row — the exact inverse of `doc_row_at_screen_offset`. A naive
        // `doc_row - vp_top` (the pre-fix math) overcounts by however many
        // rows a closed fold above the target swallows, anchoring popups
        // too low (Fix 4).
        let mut row = vp_top;
        let mut screen_offset = 0usize;
        while row < doc_row {
            row = buf.next_visible_row(row)?;
            screen_offset += 1;
        }
        if row != doc_row {
            return None; // doc_row itself is hidden by a closed fold
        }
        let visual_col =
            hjkl_buffer::char_col_to_visual_col(&line_at(doc_row), char_col, tab_width);
        (screen_offset, visual_col.saturating_sub(vp.top_col))
    };

    if row_offset >= rect.h as usize {
        return None; // resolved screen row falls past the window's bottom
    }
    let cell_y = rect.y + row_offset as u16;
    let cell_x = rect.x + gw + u16::from(box_mode) + rel_x as u16;

    if cell_x >= rect.x + rect.w {
        return None;
    }
    Some((cell_x, cell_y))
}
