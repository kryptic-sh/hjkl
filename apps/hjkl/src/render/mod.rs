//! Per-frame render functions.
//!
//! [`frame`] is the top-level entry point called from the event loop.
//! It splits the terminal area into a buffer pane + status line row and
//! delegates to [`render_layout`] and [`status_line()`].

mod annotations;
mod cursor;
mod explorer_overlay;
mod gutter;
mod overlays;
mod pane;
mod picker;
mod popups;
mod status_line;
#[cfg(test)]
mod tests;
mod text_view;
mod top_bar;
mod window_view;

use hjkl_statusline::Color as SlColor;
use ratatui::{
    Frame,
    buffer::Buffer,
    layout::{
        Constraint,
        Direction,
        Layout,
        Rect,
    },
    style::{
        Color,
        Style,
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

pub use gutter::{
    max_lnum_width,
    rendered_gutter_width,
    stable_gutter_extra,
};
use picker::picker_overlay;
pub use picker::{
    open_picker_areas,
    picker_rows,
};
use popups::{
    command_completion_popup,
    completion_popup,
    info_popup_overlay,
    which_key_popup,
};
pub use status_line::SearchCountCache;
use status_line::status_line;
#[cfg(test)]
pub use status_line::{
    search_count,
    status_line_text,
};
use top_bar::top_bar;
pub use top_bar::{
    BarEntry,
    top_bar_line,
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

/// Bg painted across the cursor row in both the editor pane and the
/// picker preview pane. Subtle blue-grey — visible enough to track the
/// cursor at a glance without competing with the syntax foreground.
fn cursor_line_bg(theme: &crate::theme::UiTheme) -> Style {
    Style::default().bg(theme.cursor_line_bg)
}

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

/// Base background painted behind the editor text area + gutter (#303).
///
/// Returns `Style::default()` (no fill — the terminal's own background shows
/// through, vim's transparent behaviour) when `app.theme_transparent` is set;
/// otherwise a `bg`-only style using the theme's editor background. Threaded
/// into [`hjkl_buffer_tui::BufferView::background`], which layers it under
/// syntax / cursorline / selection styling.
pub fn buffer_background_style(app: &App) -> Style {
    if app.theme_transparent {
        Style::default()
    } else {
        Style::default().bg(app.theme.ui.background)
    }
}

pub fn frame(frame: &mut Frame, app: &mut App) {
    draw(frame, app);
    finish_frame(frame.buffer_mut(), app.glyphs);
}

/// Last step of every frame, the splash screen's early return included.
///
/// The backend prints each cell's symbol as it is, so a control character
/// left in any cell is shown as a symbol here, whoever wrote it. No cell of
/// the editor carries an escape sequence on purpose. Then, in ASCII mode, map
/// every cell — chrome and buffer text alike — so nothing outside ASCII
/// reaches the terminal. Both preserve width, so the cell grid and the cursor
/// stay in step.
fn finish_frame(buf: &mut Buffer, glyphs: capr::Glyphs) {
    for cell in &mut buf.content {
        if let Some(control) = cell.symbol().chars().find(|ch| ch.is_control()) {
            cell.set_char(hjkl_buffer::sanitize_cell(control));
        }
    }
    capr::sanitize_glyphs(buf, glyphs, &[]);
}

/// The screen cut into the rows of a frame.
struct FrameRows {
    /// `None` while the top bar is hidden.
    top_bar_area: Option<Rect>,
    buf_area: Rect,
    status_area: Rect,
}

fn frame_rows(area: Rect, show_top_bar: bool) -> FrameRows {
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
    FrameRows {
        top_bar_area: tb_area,
        buf_area: buf,
        status_area: stat,
    }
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
    let FrameRows {
        top_bar_area,
        buf_area,
        status_area,
    } = frame_rows(area, show_top_bar);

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

    // Quickfix / location-list is now a real bottom-dock window/buffer
    // (#63 Phase B), carved and rendered via `render_window` above alongside
    // the left dock — no overlay draw needed here anymore.

    popup_overlays(frame, app, status_area, buf_area);

    screen_overlays(frame, app, area);
}

/// The popups placed over the buffer pane or the status line, in paint order.
fn popup_overlays(frame: &mut Frame, app: &mut App, status_area: Rect, buf_area: Rect) {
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

    // Info popup (`:reg`, `:marks`, `:jumps`, `:changes`) renders on top of
    // the picker overlay so it always shows.
    if app.info_popup.is_some() {
        info_popup_overlay(frame, app, buf_area);
    }
}

/// What floats over the whole screen: context menu, hover popup and toasts.
fn screen_overlays(frame: &mut Frame, app: &mut App, area: Rect) {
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
