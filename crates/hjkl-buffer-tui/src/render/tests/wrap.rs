//! Character and word line-wrapping tests.

use super::*;
use ratatui::style::{
    Color,
    Modifier,
};

fn make_wrap_view<'a>(
    b: &'a View,
    viewport: &'a Viewport,
    resolver: &'a (impl StyleResolver + 'a),
    gutter: Option<Gutter>,
) -> BufferView<'a, impl StyleResolver + 'a> {
    BufferView {
        buffer: b,
        viewport,
        selection: None,
        resolver,
        cursor_line_bg: Style::default(),
        cursor_line_row: None,
        fold_line_bg: Style::default(),
        folds_override: None,
        cursor_column: None,
        cursor_column_bg: Style::default(),
        selection_bg: Style::default().bg(Color::Blue),
        cursor_style: Style::default().add_modifier(Modifier::REVERSED),
        gutter,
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
        indent_guide_char: '│',
        indent_guide_shiftwidth: 4,
        indent_guide_fg: Color::Reset,
        indent_guide_active_fg: Color::Reset,
        indent_guide_active_col: None,
        eol_hints: &[],
        blame_plan: None,
        diff_filler: None,
        background: Style::default(),
    }
}

#[test]
fn wrap_segments_char_breaks_at_width() {
    let segs = wrap_segments("abcdefghij", 4, Wrap::Char);
    assert_eq!(segs, vec![(0, 4), (4, 8), (8, 10)]);
}

#[test]
fn wrap_segments_word_backs_up_to_whitespace() {
    let segs = wrap_segments("alpha beta gamma", 8, Wrap::Word);
    // First segment "alpha " ends after the space at idx 5.
    assert_eq!(segs[0], (0, 6));
    // Second segment "beta " ends after the space at idx 10.
    assert_eq!(segs[1], (6, 11));
    assert_eq!(segs[2], (11, 16));
}

#[test]
fn wrap_segments_word_falls_back_to_char_for_long_runs() {
    let segs = wrap_segments("supercalifragilistic", 5, Wrap::Word);
    // No whitespace anywhere — degrades to a hard char break.
    assert_eq!(segs, vec![(0, 5), (5, 10), (10, 15), (15, 20)]);
}

#[test]
fn wrap_char_paints_continuation_rows() {
    let b = View::from_str("abcdefghij");
    let v = Viewport {
        top_row: 0,
        top_col: 0,
        width: 4,
        height: 3,
        wrap: Wrap::Char,
        text_width: 4,
        tab_width: 0,
    };
    let r = no_styles as fn(u32) -> Style;
    let view = make_wrap_view(&b, &v, &r, None);
    let term = run_render(view, 4, 3);
    // Row 0: "abcd"
    assert_eq!(term.cell((0, 0)).unwrap().symbol(), "a");
    assert_eq!(term.cell((3, 0)).unwrap().symbol(), "d");
    // Row 1: "efgh"
    assert_eq!(term.cell((0, 1)).unwrap().symbol(), "e");
    assert_eq!(term.cell((3, 1)).unwrap().symbol(), "h");
    // Row 2: "ij"
    assert_eq!(term.cell((0, 2)).unwrap().symbol(), "i");
    assert_eq!(term.cell((1, 2)).unwrap().symbol(), "j");
}

#[test]
fn wrap_char_gutter_blank_on_continuation() {
    let b = View::from_str("abcdefgh");
    let v = Viewport {
        top_row: 0,
        top_col: 0,
        width: 6,
        height: 3,
        wrap: Wrap::Char,
        // Text area = 6 - 3 (gutter width) = 3.
        text_width: 3,
        tab_width: 0,
    };
    let r = no_styles as fn(u32) -> Style;
    let gutter = Gutter {
        width: 3,
        style: Style::default().fg(Color::Yellow),
        line_offset: 0,
        ..Default::default()
    };
    let view = make_wrap_view(&b, &v, &r, Some(gutter));
    let term = run_render(view, 6, 3);
    // Row 0: "  1" + "abc"
    assert_eq!(term.cell((1, 0)).unwrap().symbol(), "1");
    assert_eq!(term.cell((3, 0)).unwrap().symbol(), "a");
    // Row 1: blank gutter + "def"
    for x in 0..2 {
        assert_eq!(term.cell((x, 1)).unwrap().symbol(), " ");
    }
    assert_eq!(term.cell((3, 1)).unwrap().symbol(), "d");
    assert_eq!(term.cell((5, 1)).unwrap().symbol(), "f");
}

#[test]
fn wrap_char_cursor_lands_on_correct_segment() {
    let mut b = View::from_str("abcdefghij");
    let v = Viewport {
        top_row: 0,
        top_col: 0,
        width: 4,
        height: 3,
        wrap: Wrap::Char,
        text_width: 4,
        tab_width: 0,
    };
    // Cursor on 'g' (col 6) should land on row 1, col 2.
    b.set_cursor(hjkl_buffer::Position::new(0, 6));
    let r = no_styles as fn(u32) -> Style;
    let mut view = make_wrap_view(&b, &v, &r, None);
    view.cursor_style = Style::default().add_modifier(Modifier::REVERSED);
    let term = run_render(view, 4, 3);
    assert!(
        term.cell((2, 1))
            .unwrap()
            .modifier
            .contains(Modifier::REVERSED)
    );
}

#[test]
fn wrap_char_eol_cursor_placeholder_on_last_segment() {
    let mut b = View::from_str("abcdef");
    let v = Viewport {
        top_row: 0,
        top_col: 0,
        width: 4,
        height: 3,
        wrap: Wrap::Char,
        text_width: 4,
        tab_width: 0,
    };
    // Past-end cursor at col 6.
    b.set_cursor(hjkl_buffer::Position::new(0, 6));
    let r = no_styles as fn(u32) -> Style;
    let mut view = make_wrap_view(&b, &v, &r, None);
    view.cursor_style = Style::default().add_modifier(Modifier::REVERSED);
    let term = run_render(view, 4, 3);
    // Last segment is row 1 ("ef"), placeholder at x = 6 - 4 = 2.
    assert!(
        term.cell((2, 1))
            .unwrap()
            .modifier
            .contains(Modifier::REVERSED)
    );
}

/// Regression: the past-EOL placeholder offset is a CHAR index but the
/// cell is measured in screen cells. On "你x" the cursor at char col 2
/// must paint the reversed placeholder at cell 3 (one past the 2-cell 你
/// and the 1-cell x) — the old `cursor_col - seg_start` math put it on
/// cell 2, covering the 'x'.
#[test]
fn wide_char_past_eol_cursor_placeholder_lands_one_cell_past_text() {
    let mut b = View::from_str("你x");
    b.set_cursor(hjkl_buffer::Position::new(0, 2));
    let v = vp(10, 1);
    let mut view = base_view(&b, &v);
    view.cursor_style = Style::default().add_modifier(Modifier::REVERSED);
    let term = run_render(view, 10, 1);

    // The text paints 你 at cells 0-1 and x at cell 2.
    assert_eq!(term.cell((0, 0)).unwrap().symbol(), "你");
    assert_eq!(term.cell((1, 0)).unwrap().symbol(), " ");
    assert_eq!(term.cell((2, 0)).unwrap().symbol(), "x");
    // The placeholder sits one cell past the text, NOT on the 'x'.
    assert!(
        term.cell((3, 0))
            .unwrap()
            .modifier
            .contains(Modifier::REVERSED),
        "placeholder must land at cell 3 (one past the text)"
    );
    assert!(
        !term
            .cell((2, 0))
            .unwrap()
            .modifier
            .contains(Modifier::REVERSED),
        "placeholder must not cover the last character at cell 2"
    );
}

#[test]
fn wrap_word_breaks_at_whitespace() {
    let b = View::from_str("alpha beta gamma");
    let v = Viewport {
        top_row: 0,
        top_col: 0,
        width: 8,
        height: 3,
        wrap: Wrap::Word,
        text_width: 8,
        tab_width: 0,
    };
    let r = no_styles as fn(u32) -> Style;
    let view = make_wrap_view(&b, &v, &r, None);
    let term = run_render(view, 8, 3);
    // Row 0: "alpha "
    assert_eq!(term.cell((0, 0)).unwrap().symbol(), "a");
    assert_eq!(term.cell((4, 0)).unwrap().symbol(), "a");
    // Row 1: "beta "
    assert_eq!(term.cell((0, 1)).unwrap().symbol(), "b");
    assert_eq!(term.cell((3, 1)).unwrap().symbol(), "a");
    // Row 2: "gamma"
    assert_eq!(term.cell((0, 2)).unwrap().symbol(), "g");
    assert_eq!(term.cell((4, 2)).unwrap().symbol(), "a");
}
