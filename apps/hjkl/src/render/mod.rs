//! Per-frame render functions.
//!
//! [`frame`] is the top-level entry point called from the event loop.
//! It splits the terminal area into a buffer pane + status line row and
//! delegates to [`buffer_pane`] and [`status_line()`].

mod gutter;
mod status_line;
#[cfg(test)]
mod tests;
mod window_view;

use hjkl_engine::Host;
use hjkl_statusline::Color as SlColor;
use ratatui::{
    Frame,
    layout::{
        Constraint,
        Direction,
        Layout,
        Rect,
    },
    style::{
        Color,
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

use crate::app::{
    App,
    STATUS_LINE_HEIGHT,
    TOP_BAR_HEIGHT,
};
use hjkl_holler_tui::{
    HollerLayout,
    render_active,
};
use hjkl_tabs::TabBar;
use hjkl_tabs_tui::{
    TabBarTheme,
    build_line as build_tab_line,
};

pub use gutter::{
    max_lnum_width,
    rendered_gutter_width,
    stable_gutter_extra,
};
pub use status_line::SearchCountCache;
use status_line::status_line;
#[cfg(test)]
pub use status_line::{
    search_count,
    status_line_text,
};
use window_view::render_layout;

/// Convert a `ratatui::style::Color::Rgb` to `hjkl_statusline::Color`.
/// Named/indexed colors fall back to white.
fn ratatui_rgb_to_sl(c: Color) -> SlColor {
    match c {
        Color::Rgb(r, g, b) => SlColor::rgb(r, g, b),
        _ => SlColor::rgb(0xff, 0xff, 0xff),
    }
}

/// Convert a `ratatui::style::Color::Rgb` to `hjkl_theme::Color`.
/// Named/indexed colors fall back to white.
fn to_hjkl_color(c: Color) -> hjkl_theme::Color {
    match c {
        Color::Rgb(r, g, b) => hjkl_theme::Color::rgb(r, g, b),
        _ => hjkl_theme::Color::rgb(0xff, 0xff, 0xff),
    }
}

/// Bg painted across the cursor row in both the editor pane and the
/// picker preview pane. Subtle blue-grey — visible enough to track the
/// cursor at a glance without competing with the syntax foreground.
fn cursor_line_bg(theme: &crate::theme::UiTheme) -> Style {
    Style::default().bg(theme.cursor_line_bg)
}

/// Base background painted behind the editor text area + gutter (#303).
///
/// Returns `Style::default()` (no fill — the terminal's own background shows
/// through, vim's transparent behaviour) when `app.theme_transparent` is set;
/// otherwise a `bg`-only style using the theme's editor background. Threaded
/// into [`hjkl_buffer_tui::BufferView::background`], which layers it under
/// syntax / cursorline / selection styling.
/// Base background for the whole terminal, not just the editor pane.
///
/// Same rule as [`buffer_background_style`] — `Style::default()` (transparent)
/// under `theme.transparent`, else the theme's editor background — but applied
/// frame-wide so chrome that paints no background of its own (the splash
/// screen, gaps beside the tabline and explorer rows, separator cells) shows
/// the theme instead of the terminal's own colour.
pub fn frame_background_style(app: &App) -> Style {
    buffer_background_style(app)
}

pub fn buffer_background_style(app: &App) -> Style {
    if app.theme_transparent {
        Style::default()
    } else {
        Style::default().bg(app.theme.ui.background)
    }
}

/// Render the completion popup, floating below the cursor position.
///
/// Only called when `app.completion.is_some()`.
fn completion_popup(frame: &mut Frame, app: &App, buf_area: Rect) {
    let Some(completion) = app.completion.as_ref() else {
        return;
    };

    // Convert buffer coordinates to screen coordinates. Anchor relative to the
    // FOCUSED window's rect (not `buf_area`) so the popup lands correctly when
    // the window is offset — e.g. the editor sits right of the explorer sidebar.
    let fw = app.focused_window();
    let win_rect = app.windows[fw].as_ref().and_then(|w| w.last_rect);
    let (base_x, base_y) = win_rect.map_or((buf_area.x, buf_area.y), |r| (r.x, r.y));
    // Per-window viewport lives on the window's own editor (#151 Phase D) —
    // per-window editors own scroll, but the SLOT bridge editor's viewport
    // stays pinned at its creation top_row. Reading the slot viewport here
    // (as this used to) anchored the popup using a stale top_row once the
    // window had scrolled independently of the slot (mouse.rs's
    // `hit_test_window` reads the window editor first for the same reason).
    let focused_editor = app.window_editor(fw);
    let vp = focused_editor.host().viewport();
    let vp_top = vp.top_row;
    // Stable cross-buffer gutter width (matches render_window) so the popup
    // anchors under the cursor even when the number/sign/fold columns are
    // widened to the open-buffer max.
    let own_lnum = focused_editor.lnum_width();
    let eff_lnum = if own_lnum > 0 { max_lnum_width(app) } else { 0 };
    let (sign_w, fold_w) = stable_gutter_extra(app);
    let gw = eff_lnum + sign_w + fold_w;

    // Cursor cell in absolute screen coordinates (0-based row relative to viewport top).
    let cursor_row = completion.anchor_row.saturating_sub(vp_top) as u16;
    let cursor_col = completion.anchor_col as u16 + gw;
    let anchor = Rect {
        x: base_x + cursor_col,
        y: base_y + cursor_row,
        width: 1,
        height: 1,
    };

    let ui = &app.theme.ui;
    let theme = hjkl_completion_tui::CompletionTheme::new(
        to_hjkl_color(ui.border_active),
        to_hjkl_color(ui.picker_selection_bg),
        to_hjkl_color(ui.text),
        to_hjkl_color(ui.text_dim),
    );
    hjkl_completion_tui::popup(frame, completion, &theme, anchor, buf_area);
}

pub fn frame(frame: &mut Frame, app: &mut App) {
    draw(frame, app);
    // Last step of every frame, the splash screen's early return included: in
    // ASCII mode map every cell — chrome and buffer text alike — so nothing
    // outside ASCII reaches the terminal. Width is preserved, so the cell
    // grid and the cursor stay in step.
    capr::sanitize_glyphs(frame.buffer_mut(), app.glyphs, &[]);
}

fn draw(frame: &mut Frame, app: &mut App) {
    let area = frame.area();
    // Record the real terminal rect for `App::screen_rect` (fix: screen_rect
    // used to be derived from the focused window's viewport, which the
    // renderer sets to the pane's dims — wrong with any split open). This is
    // the one place that unconditionally sees the full frame every draw.
    app.last_frame_rect = Some(area);

    // Base background for the WHOLE terminal (#303 follow-up). Every widget
    // that paints its own bg covers this; what it fixes is everything that
    // does NOT — the splash screen, the gaps around the tabline and explorer
    // rows, and popup interiors — which otherwise showed the terminal's own
    // background and read as holes in the theme. Skipped under
    // `theme.transparent`, where showing the terminal through IS the point.
    let base = frame_background_style(app);
    if base != Style::default() {
        frame.buffer_mut().set_style(area, base);
    }

    // Special-pane slots (explorer, bottom qf/loclist dock, cmdline history)
    // don't count as additional user buffers for the top-bar visibility
    // decision — otherwise opening the explorer or `:copen` alone would show
    // the bar. `App::screen_rect` and `mouse::hit_test_zone` must reach the
    // same verdict from the same counter, or the geometry they derive from it
    // disagrees with what is drawn here.
    let show_top_bar = app.tabs.len() > 1 || app.real_slot_count() > 1;
    let (buf_area, status_area, top_bar_area) = {
        // Build constraint list dynamically based on what rows are visible.
        let mut constraints = Vec::new();
        if show_top_bar {
            constraints.push(Constraint::Length(TOP_BAR_HEIGHT));
        }
        constraints.push(Constraint::Min(1));
        constraints.push(Constraint::Length(STATUS_LINE_HEIGHT));

        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints(constraints)
            .split(area);

        let mut idx = 0usize;
        let tb_area = if show_top_bar {
            let a = Some(chunks[idx]);
            idx += 1;
            a
        } else {
            None
        };
        let buf = chunks[idx];
        idx += 1;
        let stat = chunks[idx];
        (buf, stat, tb_area)
    };

    // Splash screen path — skip all buffer rendering while active, and take
    // the WHOLE terminal: the start screen is a title card, so a tabline or
    // status line poking out under it reads as a half-drawn editor. `area`,
    // not `buf_area`, is what makes it full-bleed (and re-centres the art on
    // the true middle of the screen).
    if let Some(ref screen) = app.start_screen {
        crate::start_screen::render(frame, area, screen, &app.theme);
        return;
    }

    // Spans are kept current by the event loop's end-of-drain flush
    // (`pending_recompute` → `recompute_and_install`). App::new seeds
    // `pending_recompute = true` so the first frame's flush handles the
    // initial parse. Calling recompute here every frame meant TWO sync
    // tree-sitter parses per draw — visible as ~half of per-keystroke
    // CPU on huge files.

    if let Some(tb) = top_bar_area {
        top_bar(frame, app, tb);
    }

    // Docks are ordinary pinned, fixed-size leaves of the tab tree (#63
    // Phase 3), so there is nothing to carve off the frame here:
    // `render_layout` places them, draws their separators and records their
    // rects exactly like any other window. All that's needed first is to
    // re-project the configured dock sizes onto the tree, since they are
    // clamped against the live frame recorded at the top of this function.
    app.sync_dock_fixed_sizes();

    // Walk the window tree and render each pane. Use take_layout /
    // restore_layout so we can pass `&mut LayoutTree` to render_layout
    // (which writes last_rect on Split nodes) while also holding
    // `&mut App` for render_window.
    let mut layout = app.take_layout();
    render_layout(frame, app, buf_area, &mut layout);
    app.restore_layout(layout);

    status_line(frame, app, status_area);

    // Picker overlay sits on top of the buffer pane. Renders last so
    // its `Clear` widget masks the editor content beneath it.
    if app.picker.is_some() {
        picker_overlay(frame, app, buf_area);
    }

    // Completion popup: command-bar popup anchored above the status line;
    // LSP/buffer popup anchored at the buffer cursor.
    if app.completion.is_some() {
        if app.command_field.is_some() {
            command_completion_popup(frame, app, status_area, buf_area);
        } else {
            completion_popup(frame, app, buf_area);
        }
    }

    // Which-key popup: shown after a prefix key idles past the configured delay.
    if app.which_key_active {
        which_key_popup(frame, app, buf_area);
    }

    // Quickfix / location-list is now a real bottom-dock window/buffer
    // (#63 Phase B), carved and rendered via `render_window` above alongside
    // the left dock — no overlay draw needed here anymore.

    // Info popup (`:reg`, `:marks`, `:jumps`, `:changes`) renders on top of
    // the picker overlay so it always shows.
    if app.info_popup.is_some() {
        info_popup_overlay(frame, app, buf_area);
    }

    // Context menu (right-click, Phase 2 Round A) — floats above everything.
    if let Some(ref menu) = app.context_menu {
        crate::menu::render(frame, menu, area, &crate::menu::MenuTheme::default());
    }

    // Hover popup (Phase 5 mouse support) — renders above all other content.
    if let Some(ref popup) = app.hover_popup {
        let hover_theme = hjkl_hover_tui::HoverTheme::new(
            app.theme.ui.border_active,
            app.theme.ui.panel_bg,
            hjkl_markdown_tui::MdTheme::default(),
        );
        hjkl_hover_tui::render(
            frame,
            popup,
            &hover_theme,
            frame.area(),
            &mut app.hover_render_cache,
        );
    }

    // Toast notifications — float top-right, newest on top. They clear their
    // rect before drawing, so without an explicit background they punch a
    // terminal-coloured hole in the theme.
    let mut holler_layout = HollerLayout::default();
    if !app.theme_transparent {
        holler_layout = holler_layout.with_bg(app.theme.ui.panel_bg);
    }
    render_active(
        frame,
        area,
        &app.bus,
        &holler_layout,
        std::time::SystemTime::now(),
    );
}

/// Render the unified top bar into a single row.
///
/// Left side: buffer-line entries (one per slot), only when `app.slots().len() > 1`.
/// Format: ` name ` or ` name+ ` (dirty), separated by `│`.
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
/// function is not called (see `render::frame`).
fn top_bar(frame: &mut Frame, app: &App, area: Rect) {
    let ui = &app.theme.ui;
    let active_style = Style::default()
        .fg(ui.on_accent)
        .bg(ui.mode_normal_bg)
        .add_modifier(Modifier::BOLD);
    let inactive_style = Style::default().fg(ui.text_dim).bg(ui.surface_bg);
    let sep_style = Style::default().fg(ui.border);

    let show_tabs = app.tabs.len() > 1;
    // Count only real (non-special-pane) slots for the buffer-line visibility check.
    let real_slot_count = (0..app.slots().len())
        .filter(|&idx| !app.slot_is_special(idx))
        .count();
    let show_buffers = real_slot_count > 1;
    let total_width = area.width as usize;

    // ── Right side: build a hjkl_tabs::TabBar from the layout tabs ──────────
    //
    // Each `hjkl_layout::Tab` (a window-split tree tab) maps to one
    // `hjkl_tabs::Tab<usize>` where the id is the positional index.
    // The title is `"{n}: {filename}"` matching the pre-migration format.
    // Dirty = any leaf window in the layout has a dirty slot.
    let mut tab_bar: TabBar<usize> = TabBar::new();
    if show_tabs {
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
    }

    // Build the tab line via hjkl-tabs-tui so active/dirty/overflow logic
    // is owned by that crate.
    let tab_theme = TabBarTheme::new(
        ui.on_accent,
        ui.mode_normal_bg,
        ui.text_dim,
        ui.surface_bg,
        ui.border,
        ui.border,
    );
    let tab_line = if show_tabs {
        build_tab_line(area.width, &tab_bar, &tab_theme)
    } else {
        hjkl_tabs_tui::build_line(0, &tab_bar, &tab_theme)
    };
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

    // Build buffer spans within the budget.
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

/// Render the completion popup anchored above the command-line row.
/// Called when both `app.command_field` and `app.completion` are `Some`.
/// The anchor rect is placed at `status_area.y` so the popup flips above it.
fn command_completion_popup(frame: &mut Frame, app: &App, status_area: Rect, viewport: Rect) {
    let Some(completion) = app.completion.as_ref() else {
        return;
    };
    // Anchor at the cursor column in the status line. The cursor column is
    // 1 (for the `:` prefix) + field cursor col.
    let cursor_col: u16 = if let Some(ref field) = app.command_field {
        let (_, col) = field.cursor();
        1u16 + col as u16
    } else {
        1
    };
    let anchor = Rect {
        x: status_area.x + cursor_col.min(status_area.width.saturating_sub(1)),
        y: status_area.y,
        width: 1,
        height: 1,
    };
    let ui = &app.theme.ui;
    let theme = hjkl_completion_tui::CompletionTheme::new(
        to_hjkl_color(ui.border_active),
        to_hjkl_color(ui.picker_selection_bg),
        to_hjkl_color(ui.text),
        to_hjkl_color(ui.text_dim),
    );
    // Use full frame area as viewport so popup can extend into buf_area above.
    hjkl_completion_tui::popup(frame, completion, &theme, anchor, viewport);
}

/// Centered popup containing the picker's query input + scrollable
/// result list. Drawn on top of the buffer pane via `Clear` so the
/// editor content beneath is masked.
fn picker_overlay(frame: &mut Frame, app: &mut App, buf_area: Rect) {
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

/// Centered popup for multi-line `:reg` / `:marks` / `:jumps` / `:changes`
/// output and the K-key LSP hover info path. Delegates to
/// `hjkl_info_popup_tui::render` (thin shim, ≤10 LOC).
fn info_popup_overlay(frame: &mut Frame, app: &mut App, buf_area: Rect) {
    let Some(popup) = app.info_popup.as_ref() else {
        return;
    };
    let theme = hjkl_info_popup_tui::InfoPopupTheme::new(app.theme.ui.border_active);
    hjkl_info_popup_tui::render(frame, popup, &theme, buf_area, &mut app.info_render_cache);
}

/// Render the which-key popup anchored at the bottom of `buf_area`.
///
/// Only called when `app.which_key_active` is `true` and a prefix is pending.
fn which_key_popup(frame: &mut Frame, app: &App, buf_area: Rect) {
    if !app.which_key_active {
        return;
    }
    let pending = app.active_which_key_prefix();
    if pending.is_empty() && !app.which_key_sticky {
        return;
    }

    let leader = app.config.editor.leader;
    // The popup is Normal-mode only by design: `entries_for` is called with a
    // hardcoded `Mode::Normal` regardless of the current vim mode.
    // Non-Normal modes (Visual, Insert, etc.) suppress the popup implicitly
    // because `active_which_key_prefix` reads the Normal pending buffer of the
    // context keymap, which is always empty when the mode is not Normal.
    // When the explorer sidebar is focused, `ctx_keymap()` returns
    // `explorer_keymap` so the popup lists explorer-specific bindings.
    let entries =
        hjkl_which_key::entries_for(app.ctx_keymap(), hjkl_vim::Mode::Normal, &pending, leader);
    if entries.is_empty() {
        return;
    }

    let ui = &app.theme.ui;
    let popup_layout = hjkl_which_key::layout(&entries, buf_area.width);

    let header_label = if pending.is_empty() {
        "root".to_string()
    } else {
        hjkl_keymap::chord_to_notation(&pending, leader)
    };

    let theme = hjkl_which_key_tui::PopupTheme::new(
        ratatui_rgb_to_sl(ui.border_active),
        ratatui_rgb_to_sl(ui.text_dim),
    );

    hjkl_which_key_tui::render(frame, &popup_layout, &header_label, &theme, buf_area);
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
