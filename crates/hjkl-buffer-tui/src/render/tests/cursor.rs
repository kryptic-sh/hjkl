//! Cursor, selection, and cursorcolumn rendering tests.

use super::*;
use ratatui::style::{
    Color,
    Modifier,
};

/// Regression: the past-EOL cursor placeholder cast
/// `cursor_col - seg_start` to u16 before bounds-checking. On a >64K-char
/// line the cast truncated — overflowing `area.x + …` in debug builds and
/// painting a phantom cursor cell mid-row in release builds.
#[test]
fn cursor_past_end_on_very_long_line_does_not_overflow() {
    let line = "a".repeat(65_530);
    let mut b = View::from_str(&line);
    b.set_cursor(hjkl_buffer::Position::new(0, 65_530));
    let v = vp(20, 1);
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
    // Non-zero area.x so the old `area.x + truncated_dx` overflowed u16.
    let area = Rect::new(100, 0, 20, 1);
    let mut term = TermBuffer::empty(area);
    view.render(area, &mut term);
    // Cursor is far right of the un-scrolled viewport: no cell on the
    // visible row may carry the REVERSED phantom-cursor modifier.
    for x in 100..120 {
        assert!(
            !term
                .cell((x, 0))
                .unwrap()
                .modifier
                .contains(Modifier::REVERSED),
            "phantom cursor cell painted at x={x}"
        );
    }
}

#[test]
fn cursor_cell_gets_reversed_style() {
    let mut b = View::from_str("abc");
    let v = vp(10, 1);
    b.set_cursor(hjkl_buffer::Position::new(0, 1));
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
    let cursor_cell = term.cell((1, 0)).unwrap();
    assert!(cursor_cell.modifier.contains(Modifier::REVERSED));
}

#[test]
fn selection_bg_applies_only_to_selected_cells() {
    use hjkl_buffer::{
        Position,
        Selection,
    };
    let b = View::from_str("abcdef");
    let v = vp(10, 1);
    let view = BufferView {
        buffer: &b,
        viewport: &v,
        selection: Some(Selection::Char {
            anchor: Position::new(0, 1),
            head: Position::new(0, 3),
        }),
        resolver: &(no_styles as fn(u32) -> Style),
        cursor_line_bg: Style::default(),
        cursor_line_row: None,
        cursor_column: None,
        cursor_column_bg: Style::default(),
        selection_bg: Style::default().bg(Color::Blue),
        cursor_style: Style::default().add_modifier(Modifier::REVERSED),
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
    assert!(term.cell((0, 0)).unwrap().bg != Color::Blue);
    for x in 1..=3 {
        assert_eq!(term.cell((x, 0)).unwrap().bg, Color::Blue);
    }
    assert!(term.cell((4, 0)).unwrap().bg != Color::Blue);
}

#[test]
fn selection_paints_placeholder_on_empty_line_charwise() {
    // Char selection spanning two lines, middle empty row must show
    // a selection cell at col 0 so the user can see the row is in range.
    use hjkl_buffer::{
        Position,
        Selection,
    };
    let b = View::from_str("abc\n\nxyz");
    let v = vp(10, 3);
    let view = BufferView {
        buffer: &b,
        viewport: &v,
        selection: Some(Selection::Char {
            anchor: Position::new(0, 0),
            head: Position::new(2, 2),
        }),
        resolver: &(no_styles as fn(u32) -> Style),
        cursor_line_bg: Style::default(),
        cursor_line_row: None,
        cursor_column: None,
        cursor_column_bg: Style::default(),
        selection_bg: Style::default().bg(Color::Blue),
        cursor_style: Style::default().add_modifier(Modifier::REVERSED),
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
    // Empty middle row (y=1) — col 0 must carry the selection bg.
    assert_eq!(term.cell((0, 1)).unwrap().bg, Color::Blue);
}

#[test]
fn selection_paints_placeholder_on_empty_line_linewise() {
    use hjkl_buffer::Selection;
    let b = View::from_str("abc\n\nxyz");
    let v = vp(10, 3);
    let view = BufferView {
        buffer: &b,
        viewport: &v,
        selection: Some(Selection::Line {
            anchor_row: 0,
            head_row: 2,
        }),
        resolver: &(no_styles as fn(u32) -> Style),
        cursor_line_bg: Style::default(),
        cursor_line_row: None,
        cursor_column: None,
        cursor_column_bg: Style::default(),
        selection_bg: Style::default().bg(Color::Blue),
        cursor_style: Style::default().add_modifier(Modifier::REVERSED),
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
    assert_eq!(term.cell((0, 1)).unwrap().bg, Color::Blue);
}

#[test]
fn selection_paints_placeholder_on_empty_line_blockwise() {
    // Block selection at cols 2..=5 over rows 0..=2 with empty middle.
    // The empty row must paint cols 2..=5 (the block's full width),
    // NOT just col 0 — otherwise the block looks broken at empty
    // rows. Matches Neovim's rectangular block highlight.
    use hjkl_buffer::{
        Position,
        Selection,
    };
    let b = View::from_str("abcdef\n\nuvwxyz");
    let v = vp(10, 3);
    let view = BufferView {
        buffer: &b,
        viewport: &v,
        selection: Some(Selection::Block {
            anchor: Position::new(0, 2),
            head: Position::new(2, 5),
        }),
        resolver: &(no_styles as fn(u32) -> Style),
        cursor_line_bg: Style::default(),
        cursor_line_row: None,
        cursor_column: None,
        cursor_column_bg: Style::default(),
        selection_bg: Style::default().bg(Color::Blue),
        cursor_style: Style::default().add_modifier(Modifier::REVERSED),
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
    // Empty row (y=1): cols 2..=5 carry selection bg (block width).
    for x in 2u16..=5 {
        assert_eq!(
            term.cell((x, 1)).unwrap().bg,
            Color::Blue,
            "empty row col {x} should carry block selection bg"
        );
    }
    // Col 0 and 1 on empty row MUST NOT carry selection bg — block
    // starts at col 2.
    assert!(term.cell((0, 1)).unwrap().bg != Color::Blue);
    assert!(term.cell((1, 1)).unwrap().bg != Color::Blue);
    // Col 6 (just past block right edge) also clear.
    assert!(term.cell((6, 1)).unwrap().bg != Color::Blue);
    // Non-empty rows still highlight cols 2..=5.
    for x in 2u16..=5 {
        assert_eq!(term.cell((x, 0)).unwrap().bg, Color::Blue);
    }
}

#[test]
fn selection_block_placeholder_clips_to_row_width() {
    // Block right edge past row width must stop at row_end_x.
    use hjkl_buffer::{
        Position,
        Selection,
    };
    let b = View::from_str("abc\n\nxyz");
    let v = vp(5, 3);
    let view = BufferView {
        buffer: &b,
        viewport: &v,
        selection: Some(Selection::Block {
            anchor: Position::new(0, 1),
            head: Position::new(2, 20),
        }),
        resolver: &(no_styles as fn(u32) -> Style),
        cursor_line_bg: Style::default(),
        cursor_line_row: None,
        cursor_column: None,
        cursor_column_bg: Style::default(),
        selection_bg: Style::default().bg(Color::Blue),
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
    // 5-wide area; block lo=1, hi=20 → paint cols 1..=4 (rest clipped).
    let term = run_render(view, 5, 3);
    for x in 1u16..=4 {
        assert_eq!(
            term.cell((x, 1)).unwrap().bg,
            Color::Blue,
            "col {x} clipped block placeholder"
        );
    }
    // No panic from pad_x past row_end_x is the main thing.
}

/// Regression: the bar painted column 0 for the whole session.
///
/// `buffer` is the SHARED slot buffer; a host with per-window cursors
/// moves its window editor, not that. With no override the pass read the
/// slot cursor, which nothing ever moves — so `:set cursorcolumn` marked
/// column 0 regardless of where the cursor actually was. The `cursorline`
/// row had been given an override for exactly this reason; the column had
/// not.
#[test]
fn cursor_column_override_wins_over_the_buffer_cursor() {
    let mut b = View::from_str("abcdefgh");
    let v = vp(20, 1);
    // The shared buffer's cursor stays at 0, like a real slot buffer's.
    b.set_cursor(hjkl_buffer::Position::new(0, 0));
    let view = BufferView {
        cursor_column: Some(5),
        cursor_column_bg: Style::default().bg(Color::DarkGray),
        ..base_view(&b, &v)
    };
    let term = run_render(view, 20, 1);
    assert_eq!(
        term.cell((5, 0)).unwrap().bg,
        Color::DarkGray,
        "the bar must follow the override, not the slot buffer's cursor"
    );
    assert_ne!(
        term.cell((0, 0)).unwrap().bg,
        Color::DarkGray,
        "column 0 is where the bug parked it"
    );
}

/// The column is a CHAR index but the screen is cells, so a tab on the
/// cursor's line has to expand the same way `paint_row` expands it or the
/// bar drifts left of the cursor.
#[test]
fn cursorcolumn_follows_tab_expansion() {
    let mut b = View::from_str("\tabc");
    let mut v = vp(20, 1);
    v.tab_width = 4;
    b.set_cursor(hjkl_buffer::Position::new(0, 0));
    let view = BufferView {
        // Char column 1 = the `a`, which a 4-wide tab pushes to cell 4.
        cursor_column: Some(1),
        cursor_column_bg: Style::default().bg(Color::DarkGray),
        ..base_view(&b, &v)
    };
    let term = run_render(view, 20, 1);
    assert_eq!(
        term.cell((4, 0)).unwrap().bg,
        Color::DarkGray,
        "char col 1 after a 4-wide tab is screen cell 4"
    );
    assert_ne!(
        term.cell((1, 0)).unwrap().bg,
        Color::DarkGray,
        "cell 1 is inside the tab, not under the cursor"
    );
}

/// Same requirement for double-width chars: `paint_row` advances by
/// `ch.width()`, so the cursorcolumn bar has to as well or it drifts one
/// cell left per wide char before the cursor. `ab世界cd` paints as
/// `a b 世 世 界 界 c d`, so char index 4 (`c`) is screen cell 6.
#[test]
fn cursorcolumn_follows_wide_char_width() {
    let mut b = View::from_str("ab世界cd");
    let v = vp(20, 1);
    b.set_cursor(hjkl_buffer::Position::new(0, 0));
    let view = BufferView {
        cursor_column: Some(4), // the `c`
        cursor_column_bg: Style::default().bg(Color::DarkGray),
        ..base_view(&b, &v)
    };
    let term = run_render(view, 20, 1);
    assert_eq!(
        term.cell((6, 0)).unwrap().bg,
        Color::DarkGray,
        "char col 4 sits at cell 6 once 世 and 界 take two cells each"
    );
    assert_eq!(
        term.cell((6, 0)).unwrap().symbol(),
        "c",
        "cell 6 IS the `c`"
    );
    assert_ne!(
        term.cell((4, 0)).unwrap().bg,
        Color::DarkGray,
        "cell 4 is the leading cell of 界, not the cursor"
    );
}

#[test]
fn search_bg_survives_cursorcolumn_overlay() {
    use regex::Regex;
    // Cursor sits on a `/foo` match. The cursorcolumn pass would
    // otherwise overwrite the search bg with column bg — verify
    // the match cells keep their search colour.
    let mut b = View::from_str("foo bar foo");
    let v = vp(20, 1);
    let pat = Regex::new("foo").unwrap();
    // Cursor on column 1 (inside first `foo` match).
    b.set_cursor(hjkl_buffer::Position::new(0, 1));
    let view = BufferView {
        buffer: &b,
        viewport: &v,
        selection: None,
        resolver: &(no_styles as fn(u32) -> Style),
        cursor_line_bg: Style::default(),
        cursor_line_row: None,
        cursor_column: None,
        cursor_column_bg: Style::default().bg(Color::DarkGray),
        selection_bg: Style::default().bg(Color::Blue),
        cursor_style: Style::default().add_modifier(Modifier::REVERSED),
        gutter: None,
        search_bg: Style::default().bg(Color::Magenta),
        signs: &[],
        conceals: &[],
        spans: &[],
        search_pattern: Some(&pat),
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
    let term = run_render(view, 20, 1);
    // Cursor cell at (1, 0) is in the search match. Search wins.
    assert_eq!(term.cell((1, 0)).unwrap().bg, Color::Magenta);
}
