//! The picker overlay.

use ratatui::{
    Frame,
    layout::{
        Constraint,
        Direction,
        Layout,
        Rect,
    },
    style::{
        Modifier,
        Style,
    },
    text::{
        Line,
        Span,
    },
    widgets::{
        Block,
        Borders,
        Clear,
        List,
        ListItem,
        ListState,
        Paragraph,
    },
};

use super::cursor_line_bg;
use crate::app::App;

/// Centered popup containing the picker's query input + scrollable
/// result list. Drawn on top of the buffer pane via `Clear` so the
/// editor content beneath is masked.
pub(super) fn picker_overlay(frame: &mut Frame, app: &mut App, buf_area: Rect) {
    let area = centered_rect(80, 70, buf_area);
    frame.render_widget(Clear, area);

    let Some(p) = app.picker.as_mut() else { return };

    // Tick debounce for Spawn sources.
    p.tick(std::time::Instant::now());

    p.refresh();
    p.refresh_preview();

    const PREVIEW_MIN_WIDTH: u16 = 80;
    let with_preview = p.has_preview() && area.width >= PREVIEW_MIN_WIDTH;

    let (left_area, preview_area) = if with_preview {
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
            .split(area);
        (cols[0], Some(cols[1]))
    } else {
        (area, None)
    };

    render_picker_input_and_list(frame, p, &app.theme.ui, left_area);
    // p (mut borrow on app.picker) ends here; below re-borrows app immutably
    // both as the picker handle and as the `PreviewHighlighter` impl.

    if let Some(right) = preview_area {
        let ui = &app.theme.ui;
        let theme = hjkl_picker_tui::PreviewTheme {
            border: Style::default().fg(ui.border),
            gutter: Style::default().fg(ui.gutter),
            non_text: Style::default().fg(ui.non_text),
            cursor_line: cursor_line_bg(ui),
        };
        // Re-borrow the picker immutably (the earlier `as_mut` borrow ended
        // above). Use `if let` rather than `expect` so a cleared picker skips
        // the preview instead of panicking the render path.
        if let Some(picker) = app.picker.as_ref() {
            hjkl_picker_tui::preview_pane(frame, picker, app, &theme, right);
        }
    }
}

/// Shared input + list rendering for the non-generic `Picker`.
fn render_picker_input_and_list(
    frame: &mut Frame,
    picker: &mut crate::picker::Picker,
    theme: &crate::theme::UiTheme,
    left_area: Rect,
) {
    let layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Min(1)])
        .split(left_area);
    let input_area = layout[0];
    let list_area = layout[1];

    let total = picker.total();
    let matched = picker.matched();
    let scan_tag = if picker.scan_done() {
        "".to_string()
    } else {
        format!(" {} scanning", hjkl_editor_tui::spinner::frame())
    };
    let kind = picker.title();
    let title = format!(" picker — {kind} — {matched}/{total}{scan_tag} ");

    let query_text = picker.query.text();
    let display: String = query_text.lines().next().unwrap_or("").to_string();
    let input_block = Block::default()
        .borders(Borders::ALL)
        .title(title)
        .border_style(Style::default().fg(theme.border_active));
    let input_inner = input_block.inner(input_area);
    frame.render_widget(input_block, input_area);
    let input_para = Paragraph::new(format!("/ {display}"));
    frame.render_widget(input_para, input_inner);

    let (_, ccol) = picker.query.cursor();
    let cx = input_inner.x + 2 + ccol as u16;
    let cy = input_inner.y;
    if cx < input_inner.x + input_inner.width && cy < input_inner.y + input_inner.height {
        frame.set_cursor_position((cx, cy));
    }

    // Match-position highlight inside picker rows — uses the same orange
    // as search match highlighting.
    let match_style = Style::default()
        .fg(theme.search_bg)
        .add_modifier(Modifier::BOLD);
    // The ratatui `List` only paints the rows its scroll window shows, so
    // only those rows need `ListItem`s. Every row here is a single `Line`
    // (height 1), so the window is exactly the `list_height` rows ending at
    // `selected` — or the top rows while the selection is still among them —
    // matching the widget's own `get_items_bounds` for unit-height items.
    // `visible_rows` fetches each visible label once, instead of
    // `visible_entries` + `visible_entry_styles` fetching every label twice
    // for all 500 filtered rows on every draw.
    let filtered_count = picker.matched();
    let list_height = list_area.height.saturating_sub(2) as usize; // block borders
    let selected = picker.selected.min(filtered_count.saturating_sub(1));
    let (first, last) = if filtered_count == 0 || list_height == 0 {
        (0, 0)
    } else if selected >= list_height.min(filtered_count) {
        (selected + 1 - list_height, selected + 1)
    } else {
        (0, list_height.min(filtered_count))
    };
    let rows = picker.visible_rows(first..last);
    let items: Vec<ListItem> = rows
        .iter()
        .map(|(label, matches, styles)| {
            if matches.is_empty() && styles.is_empty() {
                return ListItem::new(label.as_str());
            }
            ListItem::new(Line::from(picker_row_spans(
                label,
                matches,
                styles,
                match_style,
            )))
        })
        .collect();
    // Keep labels for length check below.
    let label_count = items.len();
    let list_block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme.border));
    let list = List::new(items).block(list_block).highlight_style(
        Style::default()
            .bg(theme.picker_selection_bg)
            .add_modifier(Modifier::BOLD),
    );
    let mut state = ListState::default();
    if label_count > 0 {
        state.select(Some(selected - first));
    }
    frame.render_stateful_widget(list, list_area, &mut state);
}

/// Build the styled spans for one picker row. Produces the exact per-char
/// rendering the picker always had — each char's style is `base.patch(match_style)`
/// when matched, `base` when the source styles it, default otherwise — but
/// adjacent chars with an identical applied style are merged into one span
/// over a borrowed slice of `label`, so no per-char `String` is allocated.
fn picker_row_spans<'a>(
    label: &'a str,
    matches: &[usize],
    styles: &[(std::ops::Range<usize>, hjkl_engine::types::Style)],
    match_style: Style,
) -> Vec<Span<'a>> {
    let mut spans: Vec<Span<'a>> = Vec::new();
    let mut run_byte_start = 0usize;
    let mut run_style: Option<Style> = None;
    for (ci, (byte_idx, _)) in label.char_indices().enumerate() {
        let base_engine = styles
            .iter()
            .find(|(r, _)| r.contains(&ci))
            .map(|(_, st)| *st)
            .unwrap_or_default();
        let base = hjkl_engine_tui::style_to_ratatui(base_engine);
        let applied = if matches.contains(&ci) {
            base.patch(match_style)
        } else {
            base
        };
        if run_style.is_some_and(|rs| rs == applied) {
            continue; // extend the current run
        }
        if let Some(rs) = run_style.take() {
            spans.push(picker_row_span(label, run_byte_start, byte_idx, rs));
        }
        run_byte_start = byte_idx;
        run_style = Some(applied);
    }
    if let Some(rs) = run_style {
        spans.push(picker_row_span(label, run_byte_start, label.len(), rs));
    }
    spans
}

/// One span for a run of identically-styled chars, borrowing `label` instead
/// of allocating a `String` per char.
fn picker_row_span<'a>(label: &'a str, start: usize, end: usize, style: Style) -> Span<'a> {
    let text = &label[start..end];
    if style == Style::default() {
        Span::raw(text)
    } else {
        Span::styled(text, style)
    }
}

/// Compute a centered Rect of `pct_x`% × `pct_y`% of `area`.
fn centered_rect(pct_x: u16, pct_y: u16, area: Rect) -> Rect {
    let width = area.width.saturating_mul(pct_x) / 100;
    let height = area.height.saturating_mul(pct_y) / 100;
    let x = area.x + (area.width.saturating_sub(width)) / 2;
    let y = area.y + (area.height.saturating_sub(height)) / 2;
    Rect {
        x,
        y,
        width,
        height,
    }
}
