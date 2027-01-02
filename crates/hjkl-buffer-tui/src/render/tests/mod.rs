//! Shared test helpers and submodules for buffer TUI rendering tests.

use super::*;
use ratatui::style::Color;
use ratatui::widgets::Widget;

mod blame;
mod control_chars;
mod cursor;
mod folds;
mod indent_guides;
mod signs_gutter;
mod text_styles;
mod wrap;

fn run_render<R: StyleResolver>(view: BufferView<'_, R>, w: u16, h: u16) -> TermBuffer {
    let area = Rect::new(0, 0, w, h);
    let mut buf = TermBuffer::empty(area);
    view.render(area, &mut buf);
    buf
}

fn no_styles(_id: u32) -> Style {
    Style::default()
}

/// Build a default viewport for plain (no-wrap) tests.
/// A `BufferView` with every knob off, for tests that care about one of
/// them. Spread it and override just that field.
fn base_view<'a>(b: &'a View, v: &'a Viewport) -> BufferView<'a, fn(u32) -> Style> {
    BufferView {
        buffer: b,
        viewport: v,
        selection: None,
        resolver: &(no_styles as fn(u32) -> Style),
        cursor_line_bg: Style::default(),
        cursor_line_row: None,
        cursor_column: None,
        cursor_column_bg: Style::default(),
        selection_bg: Style::default(),
        cursor_style: Style::default(),
        gutter: None,
        search_bg: Style::default(),
        signs: &[],
        conceals: &[],
        spans: &[],
        search_pattern: None,
        search_ranges: None,
        non_text_style: Style::default(),
        show_eob: true,
        diag_overlays: &[],
        colorcolumn_cols: &[],
        colorcolumn_style: Style::default(),
        listchars: None,
        indent_guides_enabled: false,
        indent_guide_char: '\u{2502}',
        indent_guide_shiftwidth: 4,
        indent_guide_fg: Color::Reset,
        indent_guide_active_fg: Color::Reset,
        indent_guide_active_col: None,
        fold_line_bg: Style::default(),
        folds_override: None,
        eol_hints: &[],
        blame_plan: None,
        diff_filler: None,
        background: Style::default(),
    }
}

fn vp(width: u16, height: u16) -> Viewport {
    Viewport {
        top_row: 0,
        top_col: 0,
        width,
        height,
        wrap: Wrap::None,
        text_width: width,
        tab_width: 0,
    }
}
