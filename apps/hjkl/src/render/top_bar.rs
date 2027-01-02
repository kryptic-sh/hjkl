//! The top bar of buffer and tab entries.

use hjkl_tabs::TabBar;
use hjkl_tabs_tui::{
    TabBarTheme,
    build_line as build_tab_line,
};
use ratatui::{
    Frame,
    layout::Rect,
    style::{
        Modifier,
        Style,
    },
    text::{
        Line,
        Span,
    },
    widgets::Paragraph,
};

use crate::app::App;

/// Render the unified top bar into a single row.
///
/// Left side: buffer-line entries (one per slot that is not a special pane),
/// only when there is more than one.
/// Format: ` name ✕ ` or ` name+ ✕ ` (dirty), separated by `│`.
///
/// Right side: tab entries (one per layout tab), only when `app.tabs.len() > 1`.
/// Rendered via [`hjkl_tabs_tui::build_line`] so tab-bar behaviour (active
/// highlight, dirty marker `●`, overflow `<`/`>`) is owned by `hjkl-tabs-tui`.
///
/// If both sides overflow the row width, the left (buffer) side is truncated
/// from the right with `…`. If buffers still don't fit even after truncation,
/// they are dropped entirely.
///
/// Show the row whenever EITHER side has content. When neither does, this
/// function is not called (see `render::draw`).
pub(super) fn top_bar(frame: &mut Frame, app: &App, area: Rect) {
    let show_tabs = app.tabs.len() > 1;
    // Count only real (non-special-pane) slots for the buffer-line visibility check.
    let real_slot_count = (0..app.slots().len())
        .filter(|&idx| !app.slot_is_special(idx))
        .count();
    let show_buffers = real_slot_count > 1;
    let total_width = area.width as usize;

    let tab_bar = if show_tabs {
        layout_tab_bar(app)
    } else {
        TabBar::new()
    };

    let tab_line = tab_bar_line(app, &tab_bar, show_tabs, area.width);
    let tabs_total_len: usize = tab_line
        .spans
        .iter()
        .map(|s| s.content.chars().count())
        .sum();

    // ── Left side: compute how much width buffers can use ────────────────────
    // Tabs are right-aligned and never truncated; buffers get the remainder.
    let buf_budget = if show_buffers {
        total_width.saturating_sub(tabs_total_len)
    } else {
        0
    };

    let BufferEntries {
        spans: buf_spans,
        used: buf_used,
    } = buffer_entries(app, show_buffers, buf_budget);

    // ── Assemble the full line ────────────────────────────────────────────────
    // Layout: [buf_spans ... padding ... tab_spans]
    // Padding fills the gap so tabs land flush-right.

    let mut all_spans: Vec<Span<'static>> = buf_spans;

    if show_tabs {
        // Pad between left and right sides.
        let used_left = buf_used;
        let pad_width = total_width.saturating_sub(used_left + tabs_total_len);
        if pad_width > 0 {
            all_spans.push(Span::raw(" ".repeat(pad_width)));
        }

        // Emit tab spans from hjkl-tabs-tui.
        all_spans.extend(tab_line.spans);
    }

    let paragraph = Paragraph::new(Line::from(all_spans));
    frame.render_widget(paragraph, area);
}

/// Right side: build a [`TabBar`] from the layout tabs.
///
/// Each `hjkl_layout::Tab` (a window-split tree tab) maps to one
/// `hjkl_tabs::Tab<usize>` where the id is the positional index.
/// The title is `"{n}: {filename} ✕"`.
/// Dirty = any leaf window in the layout has a dirty slot.
fn layout_tab_bar(app: &App) -> TabBar<usize> {
    let mut tab_bar: TabBar<usize> = TabBar::new();
    // `:set tabline_icons` (default on) — Nerd-Font filetype icon per tab.
    let tabline_icons = app.active_editor().settings().tabline_icons;
    for (i, layout_tab) in app.tabs.iter().enumerate() {
        let slot_idx = app.windows[layout_tab.focused_window]
            .as_ref()
            .map_or(0, |w| w.slot);
        let slot = &app.slots()[slot_idx];
        let base_name = slot
            .filename
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("[No Name]");
        let title = format!("{}: {} {}", i + 1, base_name, crate::app::TAB_CLOSE_GLYPH);
        tab_bar.open(i, title);
        let tab_dirty = layout_tab.layout.leaves().iter().any(|&wid| {
            app.windows[wid]
                .as_ref()
                .is_some_and(|w| app.is_dirty(w.slot))
        });
        if let Some(t) = tab_bar.tabs.last_mut() {
            t.dirty = tab_dirty;
            // Per-filetype icon as a separate colored span (#260). Generic
            // glyph when the buffer is unnamed / extension unknown; devicon
            // color via `file_color_for_path` (None → inherits tab fg).
            // Gated on the `tabline_icons` toggle.
            if tabline_icons {
                let glyph = match slot.filename.as_deref() {
                    Some(p) => hjkl_icons::file_icon_for_path(p, app.icon_mode),
                    None => hjkl_icons::file_icon(None, app.icon_mode),
                };
                t.icon = Some(glyph.to_string());
                t.icon_color = slot
                    .filename
                    .as_deref()
                    .and_then(hjkl_icons::file_color_for_path);
            }
        }
    }
    tab_bar.focus(&app.active_tab);
    tab_bar
}

/// Build the tab line via hjkl-tabs-tui so active/dirty/overflow logic
/// is owned by that crate.
fn tab_bar_line(app: &App, tab_bar: &TabBar<usize>, show_tabs: bool, width: u16) -> Line<'static> {
    let ui = &app.theme.ui;
    let tab_theme = TabBarTheme::new(
        ui.on_accent,
        ui.mode_normal_bg,
        ui.text_dim,
        ui.surface_bg,
        ui.border,
        ui.border,
    );
    if show_tabs {
        build_tab_line(width, tab_bar, &tab_theme)
    } else {
        hjkl_tabs_tui::build_line(0, tab_bar, &tab_theme)
    }
}

/// The left side of the top bar, and the columns its entries fill, without the
/// `…` of a list that is cut off.
struct BufferEntries {
    spans: Vec<Span<'static>>,
    used: usize,
}

/// Build buffer spans within the budget.
fn buffer_entries(app: &App, show_buffers: bool, buf_budget: usize) -> BufferEntries {
    let ui = &app.theme.ui;
    let active_style = Style::default()
        .fg(ui.on_accent)
        .bg(ui.mode_normal_bg)
        .add_modifier(Modifier::BOLD);
    let inactive_style = Style::default().fg(ui.text_dim).bg(ui.surface_bg);
    let sep_style = Style::default().fg(ui.border);

    let mut buf_spans: Vec<Span<'static>> = Vec::new();
    let mut buf_used = 0usize;

    if show_buffers && buf_budget > 0 {
        let mut first = true;
        for (i, slot) in app.slots().iter().enumerate() {
            // Skip special-pane scratch buffers (explorer, bottom qf/loclist
            // dock) — real windows, but not user-visible named buffers, so
            // they must not appear in the buffer line.
            if app.slot_is_special(i) {
                continue;
            }
            let base_name = slot
                .filename
                .as_ref()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                .unwrap_or("[No Name]");
            let label = if app.is_dirty(i) {
                format!(" {}+ {} ", base_name, crate::app::TAB_CLOSE_GLYPH)
            } else {
                format!(" {} {} ", base_name, crate::app::TAB_CLOSE_GLYPH)
            };
            let sep_len = if first { 0 } else { 1 };
            let entry_width = sep_len + label.chars().count();

            if buf_used + entry_width > buf_budget {
                // Truncate with ellipsis if space remains.
                if buf_used < buf_budget {
                    buf_spans.push(Span::styled("…".to_string(), sep_style));
                }
                break;
            }

            if !first {
                buf_spans.push(Span::styled("│".to_string(), sep_style));
            }
            let style = if i == app.active_index() {
                active_style
            } else {
                inactive_style
            };
            buf_spans.push(Span::styled(label, style));
            buf_used += entry_width;
            first = false;
        }
    }

    BufferEntries {
        spans: buf_spans,
        used: buf_used,
    }
}
