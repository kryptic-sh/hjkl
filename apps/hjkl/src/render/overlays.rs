//! The highlights painted over a window's drawn text.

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
        Color,
        Modifier,
        Style,
    },
};

/// Tint the text of the rows auto-indent just changed.
pub(super) fn paint_indent_flash(frame: &mut Frame, app: &mut App, pane: &Pane) {
    let Pane {
        is_focused, area, ..
    } = *pane;
    let GutterWidths {
        sign: sign_w,
        fold: fold_w,
        num: num_gw,
        ..
    } = pane.gutter;
    let vp_top = pane.viewport.top_row;
    // ── Auto-indent flash overlay ─────────────────────────────────────────
    //
    // Approach: post-render ratatui buffer walk. After `BufferView` has painted
    // all cells, we overwrite the bg of every cell on flash rows that are
    // currently visible. Instant on, instant off — no fade (per UX spec).
    // The overlay is painted only on the focused window to avoid a visually
    // confusing multi-pane flash.
    //
    // We call `indent_flash_active` on the shared App state here rather than
    // passing a pre-computed value so the expiry check happens at render time
    // (the same instant the user sees the frame).
    if area.height > 0
        && is_focused
        && let Some((flash_top, flash_bot)) = app.indent_flash_active()
    {
        let flash_bg = app.theme.ui.indent_flash_bg;
        let flash_style = Style::default().bg(flash_bg);
        let buf = frame.buffer_mut();
        let screen_top = area.y;
        let screen_height = area.height;
        // Constrain to the TEXT area only — the flash overlay must not bleed
        // into the gutter. The buffer renderer paints text starting at
        // `area.x + sign_w + num_gw` (dedicated sign column + number column).
        // Without this, the gutter and text area share the same flash bg
        // and the cursor visually appears to sit "in the gutter".
        let text_x = area.x + sign_w + num_gw + fold_w;
        let text_right = area.x + area.width;
        // Clamp flash range to visible rows.
        let vis_start = flash_top.max(vp_top);
        let vis_end = flash_bot.min(vp_top + screen_height as usize - 1);
        for buf_row in vis_start..=vis_end {
            let screen_row = screen_top + (buf_row - vp_top) as u16;
            if screen_row >= screen_top + screen_height {
                break;
            }
            for col in text_x..text_right {
                let cell = buf.cell_mut((col, screen_row));
                if let Some(c) = cell {
                    c.set_style(c.style().patch(flash_style));
                }
            }
        }
    }
}

/// Tint the changed lines and characters of a window in a diff pair.
pub(super) fn paint_diff_bands(frame: &mut Frame, app: &App, pane: &Pane, rows: &RowPlan) {
    let Pane {
        win_id,
        slot_idx,
        area,
        ..
    } = *pane;
    let GutterWidths {
        sign: sign_w,
        fold: fold_w,
        num: num_gw,
        ..
    } = pane.gutter;
    let vp_top = pane.viewport.top_row;
    let diff_filler_plan = &rows.diff_filler_plan;
    // ── Diff-mode overlay (#208 Phase 2) ──────────────────────────────────
    // Post-render pass: tint changed/added lines (DiffChange/DiffAdd) and the
    // changed character ranges within them (DiffText), for both windows of an
    // active diff pair. Colors are hardcoded (vim-like dark palette) pending a
    // theme promotion. Filler-line alignment is a separate concern.
    if app.is_diff_window(win_id) {
        // Classify only the lines this frame can actually paint. Filler rows
        // only ever push a line *down* the screen (`screen_offset` adds the
        // filler count above it), so a line at or past `vp_top + height` can
        // never land on-screen — clipping here drops exactly the rows the loop
        // below used to `continue` past, after paying for their rope reads and
        // char-level diff.
        let classes = app.diff_line_classes(win_id, vp_top..vp_top + area.height as usize);
        if !classes.is_empty() {
            // Vim-like dark diff palette (bg only; syntax fg is preserved).
            let add_bg = Color::Rgb(32, 51, 32); // DiffAdd
            let change_bg = Color::Rgb(32, 42, 60); // DiffChange
            let text_bg = Color::Rgb(48, 78, 110); // DiffText (stronger)
            let text_x = area.x + sign_w + num_gw + fold_w;
            let text_right = area.x + area.width;
            let screen_top = area.y;
            let screen_height = area.height as usize;
            // One O(1) rope snapshot for the whole DiffText pass instead of a
            // fresh lock + Arc-clone per changed row.
            let rope = hjkl_engine::Query::rope(app.slots()[slot_idx].buffer());
            let buf = frame.buffer_mut();
            for (&line, class) in &classes {
                if line < vp_top {
                    continue;
                }
                // Account for filler rows inserted above this line so the band
                // lands on the same screen row the renderer painted it.
                let off = match diff_filler_plan.as_ref() {
                    Some(p) => p.screen_offset(vp_top, line),
                    None => line - vp_top,
                };
                if off >= screen_height {
                    continue;
                }
                let screen_row = screen_top + off as u16;
                let band_bg = match class.band {
                    crate::app::diff_mode::DiffBand::Add => add_bg,
                    crate::app::diff_mode::DiffBand::Change => change_bg,
                };
                for col in text_x..text_right {
                    if let Some(c) = buf.cell_mut((col, screen_row)) {
                        c.set_style(c.style().patch(Style::default().bg(band_bg)));
                    }
                }
                // Char-level DiffText over the changed byte ranges.
                if !class.text_ranges.is_empty() {
                    let lt = hjkl_buffer::rope_line_str(&rope, line);
                    let lt = lt.trim_end_matches('\n');
                    let len = lt.len();
                    for r in &class.text_ranges {
                        let start = r.start.min(len);
                        let end = r.end.min(len);
                        let cs = lt[..start].chars().count();
                        let ce = lt[..end].chars().count();
                        for ci in cs..ce {
                            let scol = text_x + ci as u16;
                            if scol >= text_right {
                                break;
                            }
                            if let Some(c) = buf.cell_mut((scol, screen_row)) {
                                c.set_style(c.style().patch(Style::default().bg(text_bg)));
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Highlight the match a confirming substitute is asking about.
pub(super) fn paint_substitute_match(frame: &mut Frame, app: &App, pane: &Pane) {
    let Pane {
        slot_idx,
        is_focused,
        area,
        ..
    } = *pane;
    let GutterWidths {
        sign: sign_w,
        fold: fold_w,
        num: num_gw,
        ..
    } = pane.gutter;
    let vp_top = pane.viewport.top_row;
    // ── Confirm-substitute active-match highlight ─────────────────────────
    // Paint inverse-video (search highlight) over the cell range of the
    // match currently being prompted. Only for the focused window so
    // inactive splits don't flash confusingly.
    if is_focused
        && let Some(cs) = app.confirming_substitute.as_ref()
        && cs.idx < cs.matches.len()
    {
        let m = &cs.matches[cs.idx];
        let match_row = m.row as usize;
        // Only paint when the row is visible in this window.
        let vp_bot = vp_top + area.height as usize;
        if match_row >= vp_top && match_row < vp_bot {
            let screen_row = area.y + (match_row - vp_top) as u16;
            // Convert byte offsets to char columns for rendering. `row` /
            // `byte_start` / `byte_end` were recorded when the match set was
            // collected and can be stale if the buffer was reloaded
            // mid-confirm: clamp the row, and fall back to the line's char
            // count when an offset no longer names a real prefix. Skipping or
            // overpainting the highlight is acceptable; panicking is not.
            let rope = hjkl_engine::Query::rope(app.slots()[slot_idx].buffer());
            let match_row = match_row.min(rope.len_lines().saturating_sub(1));
            let line = hjkl_buffer::rope_line_str(&rope, match_row);
            let line_no_nl = line.trim_end_matches('\n');
            let char_start = line_no_nl
                .get(..m.byte_start as usize)
                .map_or_else(|| line_no_nl.chars().count(), |p| p.chars().count());
            let char_end = line_no_nl
                .get(..m.byte_end as usize)
                .map_or_else(|| line_no_nl.chars().count(), |p| p.chars().count());
            let text_x = area.x + sign_w + num_gw + fold_w;
            let highlight_style = app
                .theme
                .ui
                .search_match_style()
                .add_modifier(Modifier::REVERSED);
            let buf = frame.buffer_mut();
            for ch_idx in char_start..char_end {
                let screen_col = text_x + ch_idx as u16;
                if screen_col >= area.x + area.width {
                    break;
                }
                if let Some(cell) = buf.cell_mut((screen_col, screen_row)) {
                    cell.set_style(cell.style().patch(highlight_style));
                }
            }
        }
    }
}

/// Map a doc `(row, col)` to a terminal cell for post-render overlays,
/// box-aware: the boxed-blame layout shifts the screen row (virtual border
/// rows) and the column (+1 box frame). `None` when the row isn't visible.
fn map_doc_to_screen(
    pane: &Pane,
    rows: &RowPlan,
    pair_row: usize,
    pair_col: usize,
) -> Option<(u16, u16)> {
    let area = pane.area;
    let GutterWidths {
        sign: sign_w,
        fold: fold_w,
        num: num_gw,
        ..
    } = pane.gutter;
    let vp_top = pane.viewport.top_row;
    let RowPlan {
        box_mode,
        ref blame_box_plan,
        ..
    } = *rows;
    let base_text_x = area.x + sign_w + num_gw + fold_w;
    let vp_bot_overlay = vp_top + area.height as usize;
    if box_mode {
        let idx = blame_box_plan.iter().position(
            |r| matches!(r, hjkl_buffer_tui::render::BlameRow::Buffer(d) if *d == pair_row),
        )?;
        Some((
            base_text_x + hjkl_buffer_tui::render::BLAME_BOX_FRAME_LEFT + pair_col as u16,
            area.y + idx as u16,
        ))
    } else if pair_row >= vp_top && pair_row < vp_bot_overlay {
        Some((
            base_text_x + pair_col as u16,
            area.y + (pair_row - vp_top) as u16,
        ))
    } else {
        None
    }
}

/// Highlight the partner of the bracket or tag name under the cursor.
pub(super) fn paint_matchparen(
    frame: &mut Frame,
    app: &App,
    pane: &Pane,
    rows: &RowPlan,
    state: &PaneState,
) {
    let Pane {
        is_focused, area, ..
    } = *pane;
    let PaneState {
        w_cursor_row,
        w_cursor_col,
        ..
    } = *state;
    // Matchparen partner style: the matchparen bg, BOLD, and deliberately NOT
    // `REVERSED`. Reversed video is what paints the cursor cell, so a reversed
    // partner rendered as a second cursor block — with `%` jumping between two
    // identical blocks, there was no way to see which one you were on. Keeping
    // the cell's own fg over the muted bg reads as "related to the cursor",
    // one step quieter than the cursor itself.
    let match_paren_style = Style::default()
        .bg(app.theme.ui.match_paren_bg)
        .add_modifier(Modifier::BOLD);

    // ── matchparen bracket highlight (focused window only) ─────────────────
    if is_focused && let Some(pairs) = app.matchparen_cells() {
        let right = area.x + area.width;
        let buf = frame.buffer_mut();
        for (pair_row, pair_col) in pairs {
            // Skip the cursor's own cell so it keeps the cursor block. The
            // partner is the one that has to look different.
            if (pair_row, pair_col) == (w_cursor_row, w_cursor_col) {
                continue;
            }
            if let Some((screen_col, screen_row)) =
                map_doc_to_screen(pane, rows, pair_row, pair_col)
                && screen_col < right
                && let Some(cell) = buf.cell_mut((screen_col, screen_row))
            {
                cell.set_style(cell.style().patch(match_paren_style));
            }
        }
    }

    // ── matchparen tag highlight ──────────────────────────────────────────
    if is_focused && let Some(tag_cells) = app.matchparen_tag_cells() {
        let right = area.x + area.width;
        let buf = frame.buffer_mut();
        for (pair_row, pair_col) in tag_cells {
            // Same rule as the bracket pair: the cursor cell keeps its block,
            // every other cell of both tag names gets the muted highlight.
            if (pair_row, pair_col) == (w_cursor_row, w_cursor_col) {
                continue;
            }
            if let Some((screen_col, screen_row)) =
                map_doc_to_screen(pane, rows, pair_row, pair_col)
                && screen_col < right
                && let Some(cell) = buf.cell_mut((screen_col, screen_row))
            {
                cell.set_style(cell.style().patch(match_paren_style));
            }
        }
    }
}

/// Paint the hop labels of the window that owns the hop.
pub(super) fn paint_hop_labels(frame: &mut Frame, app: &App, pane: &Pane, rows: &RowPlan) {
    let Pane { win_id, area, .. } = *pane;
    // ── Hop / easymotion label overlay (#197) ────────────────────────────
    // Paint each hop target's label string starting at the target's screen cell.
    // Only rendered for the window that owns the active hop state.
    if let Some(hop) = app.hop.as_ref()
        && hop.win_id == win_id
    {
        let label_style = Style::default()
            .fg(app.theme.ui.hop_label_fg)
            .bg(app.theme.ui.hop_label_bg)
            .add_modifier(Modifier::BOLD);
        let right = area.x + area.width;
        let bottom = area.y + area.height;
        // Clone the snapshot so we can call frame.buffer_mut() below.
        let targets: Vec<(usize, usize, String)> = hop
            .targets
            .iter()
            .map(|t| (t.row, t.col, t.label.clone()))
            .collect();
        let buf = frame.buffer_mut();
        for (doc_row, doc_col, label) in &targets {
            if let Some((screen_col, screen_row)) =
                map_doc_to_screen(pane, rows, *doc_row, *doc_col)
                && screen_col < right
                && screen_row < bottom
            {
                // Paint each char of the label into consecutive cells.
                for (i, ch) in label.chars().enumerate() {
                    let x = screen_col + i as u16;
                    if x >= right {
                        break;
                    }
                    if let Some(cell) = buf.cell_mut((x, screen_row)) {
                        cell.set_char(ch);
                        cell.set_style(label_style);
                    }
                }
            }
        }
    }
}
