//! Inline blame and end-of-line hint rendering tests.

use super::*;
use ratatui::style::Color;

#[test]
fn eol_hint_paints_after_text() {
    // View with line "ab". EolHint{row:0, text:"BLAME"} must paint the
    // 5 chars "BLAME" somewhere to the right of "ab" on screen row 0.
    let b = View::from_str("ab");
    let v = vp(30, 1);
    let hint = EolHint {
        row: 0,
        text: "BLAME".into(),
        style: Style::default(),
    };
    let view = BufferView {
        buffer: &b,
        viewport: &v,
        selection: None,
        resolver: &(no_styles as fn(u32) -> Style),
        cursor_line_bg: Style::default(),
        cursor_line_row: None,
        fold_line_bg: Style::default(),
        folds_override: None,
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
        indent_guide_char: '│',
        indent_guide_shiftwidth: 4,
        indent_guide_fg: Color::Reset,
        indent_guide_active_fg: Color::Reset,
        indent_guide_active_col: None,
        eol_hints: &[hint],
        blame_plan: None,
        diff_filler: None,
        background: Style::default(),
    };
    let term = run_render(view, 30, 1);
    // "ab" is at x=0 and x=1; hint starts at x = 2 + 2 (gap) = 4.
    // Scan row 0 for the substring "BLAME".
    let row_text: String = (0..30u16)
        .map(|x| {
            term.cell((x, 0))
                .map_or(' ', |c| c.symbol().chars().next().unwrap_or(' '))
        })
        .collect();
    assert!(
        row_text.contains("BLAME"),
        "expected 'BLAME' to appear in row 0, got: {row_text:?}"
    );
}
