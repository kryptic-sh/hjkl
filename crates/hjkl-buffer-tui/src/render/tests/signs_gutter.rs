//! Line-number gutter and sign-column rendering tests.

use super::*;
use ratatui::style::{
    Color,
    Modifier,
};

#[test]
fn gutter_renders_right_aligned_line_numbers() {
    let b = View::from_str("a\nb\nc");
    let v = vp(10, 3);
    let view = BufferView {
        buffer: &b,
        viewport: &v,
        selection: None,
        resolver: &(no_styles as fn(u32) -> Style),
        cursor_line_bg: Style::default(),
        cursor_line_row: None,
        cursor_column: None,
        cursor_column_bg: Style::default(),
        selection_bg: Style::default().bg(Color::Blue),
        cursor_style: Style::default().add_modifier(Modifier::REVERSED),
        gutter: Some(Gutter {
            width: 4,
            style: Style::default().fg(Color::Yellow),
            line_offset: 0,
            ..Default::default()
        }),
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
        fold_line_bg: Style::default(),
        folds_override: None,
        eol_hints: &[],
        blame_plan: None,
        diff_filler: None,
        background: Style::default(),
    };
    let term = run_render(view, 10, 3);
    // Width 4 = 3 number cells + 1 spacer; right-aligned "  1".
    assert_eq!(term.cell((2, 0)).unwrap().symbol(), "1");
    assert_eq!(term.cell((2, 0)).unwrap().fg, Color::Yellow);
    assert_eq!(term.cell((2, 1)).unwrap().symbol(), "2");
    assert_eq!(term.cell((2, 2)).unwrap().symbol(), "3");
    // Text shifted right past the gutter.
    assert_eq!(term.cell((4, 0)).unwrap().symbol(), "a");
}

#[test]
fn gutter_renders_relative_with_cursor_at_zero() {
    // 5 rows, cursor on row 2 (0-based). Relative: row 2 → 0, row 0 → 2, row 4 → 2.
    let mut b = View::from_str("a\nb\nc\nd\ne");
    b.set_cursor(hjkl_buffer::Position::new(2, 0));
    let v = vp(10, 5);
    let view = BufferView {
        buffer: &b,
        viewport: &v,
        selection: None,
        resolver: &(no_styles as fn(u32) -> Style),
        cursor_line_bg: Style::default(),
        cursor_line_row: None,
        cursor_column: None,
        cursor_column_bg: Style::default(),
        selection_bg: Style::default().bg(Color::Blue),
        cursor_style: Style::default().add_modifier(Modifier::REVERSED),
        gutter: Some(Gutter {
            width: 4,
            style: Style::default().fg(Color::Yellow),
            line_offset: 0,
            numbers: GutterNumbers::Relative { cursor_row: 2 },
            sign_column_width: 0,
            fold_column_width: 0,
        }),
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
        fold_line_bg: Style::default(),
        folds_override: None,
        eol_hints: &[],
        blame_plan: None,
        diff_filler: None,
        background: Style::default(),
    };
    let term = run_render(view, 10, 5);
    // Width 4 = 3 number cells + 1 spacer.
    // Row 0 (doc 0): distance from cursor (2) = 2 → "  2"
    assert_eq!(term.cell((2, 0)).unwrap().symbol(), "2");
    // Row 1 (doc 1): distance = 1 → "  1"
    assert_eq!(term.cell((2, 1)).unwrap().symbol(), "1");
    // Row 2 (doc 2): cursor row → "  0"
    assert_eq!(term.cell((2, 2)).unwrap().symbol(), "0");
    // Row 3 (doc 3): distance = 1 → "  1"
    assert_eq!(term.cell((2, 3)).unwrap().symbol(), "1");
    // Row 4 (doc 4): distance = 2 → "  2"
    assert_eq!(term.cell((2, 4)).unwrap().symbol(), "2");
}

#[test]
fn gutter_renders_hybrid_cursor_row_absolute() {
    // 3 rows, cursor on row 1 (0-based). Hybrid: row 1 → absolute (2),
    // row 0 → offset 1, row 2 → offset 1.
    let mut b = View::from_str("a\nb\nc");
    b.set_cursor(hjkl_buffer::Position::new(1, 0));
    let v = vp(10, 3);
    let view = BufferView {
        buffer: &b,
        viewport: &v,
        selection: None,
        resolver: &(no_styles as fn(u32) -> Style),
        cursor_line_bg: Style::default(),
        cursor_line_row: None,
        cursor_column: None,
        cursor_column_bg: Style::default(),
        selection_bg: Style::default().bg(Color::Blue),
        cursor_style: Style::default().add_modifier(Modifier::REVERSED),
        gutter: Some(Gutter {
            width: 4,
            style: Style::default().fg(Color::Yellow),
            line_offset: 0,
            numbers: GutterNumbers::Hybrid { cursor_row: 1 },
            sign_column_width: 0,
            fold_column_width: 0,
        }),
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
        fold_line_bg: Style::default(),
        folds_override: None,
        eol_hints: &[],
        blame_plan: None,
        diff_filler: None,
        background: Style::default(),
    };
    let term = run_render(view, 10, 3);
    // Row 0 (doc 0): offset from cursor row 1 → 1
    assert_eq!(term.cell((2, 0)).unwrap().symbol(), "1");
    // Row 1 (doc 1): cursor row → absolute 2
    assert_eq!(term.cell((2, 1)).unwrap().symbol(), "2");
    // Row 2 (doc 2): offset from cursor row 1 → 1
    assert_eq!(term.cell((2, 2)).unwrap().symbol(), "1");
}

#[test]
fn gutter_none_paints_blank_cells() {
    let b = View::from_str("a\nb\nc");
    let v = vp(10, 3);
    let view = BufferView {
        buffer: &b,
        viewport: &v,
        selection: None,
        resolver: &(no_styles as fn(u32) -> Style),
        cursor_line_bg: Style::default(),
        cursor_line_row: None,
        cursor_column: None,
        cursor_column_bg: Style::default(),
        selection_bg: Style::default().bg(Color::Blue),
        cursor_style: Style::default().add_modifier(Modifier::REVERSED),
        gutter: Some(Gutter {
            width: 4,
            style: Style::default().fg(Color::Yellow),
            line_offset: 0,
            numbers: GutterNumbers::None,
            sign_column_width: 0,
            fold_column_width: 0,
        }),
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
        fold_line_bg: Style::default(),
        folds_override: None,
        eol_hints: &[],
        blame_plan: None,
        diff_filler: None,
        background: Style::default(),
    };
    let term = run_render(view, 10, 3);
    // All gutter cells (0..4) on every row should be blank spaces.
    for row in 0..3u16 {
        for x in 0..4u16 {
            assert_eq!(
                term.cell((x, row)).unwrap().symbol(),
                " ",
                "expected blank at ({x}, {row})"
            );
        }
    }
    // Text still appears shifted right past the gutter.
    assert_eq!(term.cell((4, 0)).unwrap().symbol(), "a");
}

#[test]
fn highest_priority_sign_wins_per_row_in_dedicated_sign_column() {
    // Layout: sign_column_width=1, width=3 → total gutter = 4 cells.
    // Sign column at x=0; number column at x=1..4; text at x=4.
    let b = View::from_str("a\nb\nc");
    let v = vp(10, 3);
    let signs = [
        Sign {
            row: 0,
            ch: 'W',
            style: Style::default().fg(Color::Yellow),
            priority: 1,
        },
        Sign {
            row: 0,
            ch: 'E',
            style: Style::default().fg(Color::Red),
            priority: 2,
        },
    ];
    let view = BufferView {
        buffer: &b,
        viewport: &v,
        selection: None,
        resolver: &(no_styles as fn(u32) -> Style),
        cursor_line_bg: Style::default(),
        cursor_line_row: None,
        cursor_column: None,
        cursor_column_bg: Style::default(),
        selection_bg: Style::default().bg(Color::Blue),
        cursor_style: Style::default().add_modifier(Modifier::REVERSED),
        gutter: Some(Gutter {
            width: 3,
            style: Style::default().fg(Color::DarkGray),
            line_offset: 0,
            sign_column_width: 1,
            fold_column_width: 0,
            ..Default::default()
        }),
        search_bg: Style::default(),
        signs: &signs,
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
        fold_line_bg: Style::default(),
        folds_override: None,
        eol_hints: &[],
        blame_plan: None,
        diff_filler: None,
        background: Style::default(),
    };
    let term = run_render(view, 10, 3);
    // Sign 'E' (higher priority) lands in the sign column at x=0.
    assert_eq!(term.cell((0, 0)).unwrap().symbol(), "E");
    assert_eq!(term.cell((0, 0)).unwrap().fg, Color::Red);
    // Number column at x=1 must NOT be the sign char.
    assert_ne!(term.cell((1, 0)).unwrap().symbol(), "E");
    // Row 1 has no sign — sign column cell stays blank.
    assert_eq!(term.cell((0, 1)).unwrap().symbol(), " ");
}

// ── T5: dedicated sign-column tests ──────────────────────────────────────

/// A sign on row 0 must render in the sign column (x=0) and NOT overwrite
/// any digit of the line-number column. With 5-digit line count (max 13109
/// lines), gutter.width=6 (5 digits + 1 spacer), sign_column_width=1:
///   x=0          → sign char (e.g. '~')
///   x=1..5       → digits "13109" right-aligned in 5 cells
///   x=6          → spacer ' '
///   x=7..        → text
#[test]
fn paint_signs_in_dedicated_column_does_not_overwrite_line_number() {
    // Build a buffer with enough lines that the max line number is 5 digits.
    // We don't need all 13109 lines — just enough rows to get a 5-digit
    // line_offset. We'll use line_offset to fake the large document.
    let b = View::from_str("a\nb");
    // num_w = 6 (5 digits + 1 spacer), sign_w = 1, total = 7
    let v = vp(20, 2);
    let sign = Sign {
        row: 0,
        ch: '~',
        style: Style::default().fg(Color::Red),
        priority: 10,
    };
    let view = BufferView {
        buffer: &b,
        viewport: &v,
        selection: None,
        resolver: &(no_styles as fn(u32) -> Style),
        cursor_line_bg: Style::default(),
        cursor_line_row: None,
        cursor_column: None,
        cursor_column_bg: Style::default(),
        selection_bg: Style::default().bg(Color::Blue),
        cursor_style: Style::default().add_modifier(Modifier::REVERSED),
        gutter: Some(Gutter {
            width: 6, // 5 digit cells + 1 spacer
            style: Style::default(),
            line_offset: 13108, // row 0 displays as 13109
            sign_column_width: 1,
            fold_column_width: 0,
            ..Default::default()
        }),
        search_bg: Style::default(),
        signs: &[sign],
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
        fold_line_bg: Style::default(),
        folds_override: None,
        eol_hints: &[],
        blame_plan: None,
        diff_filler: None,
        background: Style::default(),
    };
    let term = run_render(view, 20, 2);
    // Sign column (x=0) must contain the sign char '~'.
    assert_eq!(
        term.cell((0, 0)).unwrap().symbol(),
        "~",
        "sign column (x=0) must hold the sign char"
    );
    // Number column digits: right-aligned "13109" in 5 cells at x=1..5.
    assert_eq!(term.cell((1, 0)).unwrap().symbol(), "1", "x=1 must be '1'");
    assert_eq!(term.cell((2, 0)).unwrap().symbol(), "3", "x=2 must be '3'");
    assert_eq!(term.cell((3, 0)).unwrap().symbol(), "1", "x=3 must be '1'");
    assert_eq!(term.cell((4, 0)).unwrap().symbol(), "0", "x=4 must be '0'");
    assert_eq!(term.cell((5, 0)).unwrap().symbol(), "9", "x=5 must be '9'");
    // Spacer at x=6.
    assert_eq!(
        term.cell((6, 0)).unwrap().symbol(),
        " ",
        "x=6 must be spacer"
    );
    // Text 'a' at x=7.
    assert_eq!(
        term.cell((7, 0)).unwrap().symbol(),
        "a",
        "text must start at x=sign_w+num_w=7"
    );
}

/// When sign_column_width=0 (no sign column), signs Vec is ignored and the
/// layout collapses to [ number_padded | spacer | text ] as before.
#[test]
fn paint_signs_zero_sign_column_width_layout_collapses() {
    let b = View::from_str("abc");
    let v = vp(10, 1);
    let sign = Sign {
        row: 0,
        ch: 'E',
        style: Style::default().fg(Color::Red),
        priority: 10,
    };
    let view = BufferView {
        buffer: &b,
        viewport: &v,
        selection: None,
        resolver: &(no_styles as fn(u32) -> Style),
        cursor_line_bg: Style::default(),
        cursor_line_row: None,
        cursor_column: None,
        cursor_column_bg: Style::default(),
        selection_bg: Style::default().bg(Color::Blue),
        cursor_style: Style::default().add_modifier(Modifier::REVERSED),
        // gutter width=3, sign_column_width=0 → text at x=3
        gutter: Some(Gutter {
            width: 3,
            style: Style::default(),
            line_offset: 0,
            sign_column_width: 0,
            fold_column_width: 0,
            ..Default::default()
        }),
        search_bg: Style::default(),
        signs: &[sign],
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
        fold_line_bg: Style::default(),
        folds_override: None,
        eol_hints: &[],
        blame_plan: None,
        diff_filler: None,
        background: Style::default(),
    };
    let term = run_render(view, 10, 1);
    // No sign column: x=0 must be a number digit or space, NOT 'E'.
    assert_ne!(
        term.cell((0, 0)).unwrap().symbol(),
        "E",
        "with sign_column_width=0, sign char must not appear in the gutter"
    );
    // Text starts at x=3 (gutter.width).
    assert_eq!(
        term.cell((3, 0)).unwrap().symbol(),
        "a",
        "text must start at x=gutter.width when sign_column_width=0"
    );
}
