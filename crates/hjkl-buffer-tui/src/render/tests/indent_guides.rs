//! Indent guide rendering tests.

use super::*;
use ratatui::style::Color;

// ── Indent guide tests ──────────────────────────────────────────────────

/// Helper to build a BufferView with indent guides configured.
fn indent_guide_view<'a>(
    b: &'a View,
    viewport: &'a Viewport,
    shiftwidth: usize,
    guide_char: char,
    guide_fg: Color,
    active_fg: Color,
    active_col: Option<usize>,
) -> BufferView<'a, impl StyleResolver + 'a> {
    BufferView {
        buffer: b,
        viewport,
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
        indent_guides_enabled: true,
        indent_guide_char: guide_char,
        indent_guide_shiftwidth: shiftwidth,
        indent_guide_fg: guide_fg,
        indent_guide_active_fg: active_fg,
        indent_guide_active_col: active_col,
        eol_hints: &[],
        blame_plan: None,
        diff_filler: None,
        background: Style::default(),
    }
}

#[test]
fn indent_guides_disabled_paints_nothing() {
    // Even with indented content, flag=false → no guide chars.
    let b = View::from_str("    foo\n        bar");
    let v = vp(20, 2);
    let view = BufferView {
        buffer: &b,
        viewport: &v,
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
        indent_guide_char: '│',
        indent_guide_shiftwidth: 4,
        indent_guide_fg: Color::DarkGray,
        indent_guide_active_fg: Color::Gray,
        indent_guide_active_col: None,
        fold_line_bg: Style::default(),
        folds_override: None,
        eol_hints: &[],
        blame_plan: None,
        diff_filler: None,
        background: Style::default(),
    };
    let term = run_render(view, 20, 2);
    // No cell should contain '│' anywhere.
    for y in 0..2u16 {
        for x in 0..20u16 {
            assert_ne!(
                term.cell((x, y)).unwrap().symbol(),
                "│",
                "no guide expected at ({x}, {y}) when disabled"
            );
        }
    }
}

#[test]
fn indent_guides_basic_two_levels() {
    // fn() {\n    if foo {\n        bar();\n    }
    // shiftwidth=4: guides at col 4 on rows 1+2+3, col 8 on row 2.
    let b = View::from_str("fn() {\n    if foo {\n        bar();\n    }");
    let v = vp(20, 4);
    // Active col: None (just test inactive guides).
    let view = indent_guide_view(&b, &v, 4, '│', Color::DarkGray, Color::Gray, None);
    let term = run_render(view, 20, 4);
    // Row 0 "fn() {" — no indent, no guides.
    assert_ne!(term.cell((4, 0)).unwrap().symbol(), "│");
    // Row 1 "    if foo {" — leading 4 spaces → guide at col 4 NOT painted
    // (col 4 is first non-space). Actually guide is only at col 4 when
    // leading_vcols > 4. Here leading_vcols = 4, and guide_col = 4 which is
    // NOT < 4, so no guide on row 1... wait.
    // Per spec: paint at sw, 2*sw, 3*sw, ... while col < leading_vcols.
    // leading_vcols = 4 → guide_col = 4 → 4 < 4 is false → no guide on row 1.
    // Actually row 1 has 4 leading spaces. sw=4. First guide col = 4.
    // 4 < 4 = false → no guide at col 4 on row 1.
    // Row 2 "        bar();" — 8 leading spaces → guides at 4 and 8? 4 < 8 yes, 8 < 8 no.
    // So guide at col 4 only on row 2.
    // Row 3 "    }" — 4 spaces → same as row 1: no guide (4 < 4 = false).
    //
    // This test verifies the actual behavior: guide at col 4 on row 2 only.
    assert_ne!(
        term.cell((4, 1)).unwrap().symbol(),
        "│",
        "row1: no guide (leading_vcols=4, sw=4, 4<4=false)"
    );
    assert_eq!(
        term.cell((4, 2)).unwrap().symbol(),
        "│",
        "row2: guide at col 4 (leading_vcols=8)"
    );
    assert_ne!(
        term.cell((8, 2)).unwrap().symbol(),
        "│",
        "row2: no guide at col 8 (8<8=false)"
    );
    assert_ne!(
        term.cell((4, 3)).unwrap().symbol(),
        "│",
        "row3: no guide (leading_vcols=4, 4<4=false)"
    );
}

#[test]
fn indent_guides_skip_when_no_indent() {
    let b = View::from_str("no_indent\nstill_none");
    let v = vp(20, 2);
    let view = indent_guide_view(&b, &v, 4, '│', Color::DarkGray, Color::Gray, None);
    let term = run_render(view, 20, 2);
    for y in 0..2u16 {
        for x in 0..20u16 {
            assert_ne!(
                term.cell((x, y)).unwrap().symbol(),
                "│",
                "no guide expected on non-indented rows"
            );
        }
    }
}

#[test]
fn indent_guides_respects_tabs() {
    // shiftwidth=4 tabstop=4 line "\t\tfoo": visual cols 0..3=tab, 4..7=tab, 8='f'.
    // leading_vcols = 8 (two tabs each expanding to 4 cells).
    // Guide at sw=4 only (4 < 8 = true; 8 < 8 = false).
    let b = View::from_str("\t\tfoo");
    let mut v = vp(20, 1);
    v.tab_width = 4;
    let view = indent_guide_view(&b, &v, 4, '│', Color::DarkGray, Color::Gray, None);
    let term = run_render(view, 20, 1);
    // Col 4 should have '│' (tab expansion: first tab = cells 0-3, second tab = cells 4-7).
    // Cell at screen x=4 is inside the second tab expansion → space → guide painted.
    assert_eq!(
        term.cell((4, 0)).unwrap().symbol(),
        "│",
        "guide at visual col 4 inside second tab"
    );
    // Col 8 is 'f' — not a space, no guide (and 8 < 8 is false anyway).
    assert_eq!(term.cell((8, 0)).unwrap().symbol(), "f");
}

#[test]
fn indent_guides_active_col_uses_active_fg() {
    // 8 leading spaces, shiftwidth=4 → guide at col 4.
    // active_col = 4 → that guide gets active_fg (Gray), not inactive (DarkGray).
    let b = View::from_str("        code");
    let v = vp(20, 1);
    let active_col = Some(4usize);
    let view = indent_guide_view(&b, &v, 4, '│', Color::DarkGray, Color::Gray, active_col);
    let term = run_render(view, 20, 1);
    let cell = term.cell((4, 0)).unwrap();
    assert_eq!(cell.symbol(), "│", "guide painted at col 4");
    assert_eq!(cell.fg, Color::Gray, "active col uses active_fg (Gray)");
}

#[test]
fn indent_guides_inactive_col_uses_inactive_fg() {
    // 12 leading spaces, shiftwidth=4 → guides at col 4 and col 8.
    // active_col = 8 → col 4 is inactive (DarkGray), col 8 is active (Gray).
    let b = View::from_str("            code");
    let v = vp(20, 1);
    let view = indent_guide_view(&b, &v, 4, '│', Color::DarkGray, Color::Gray, Some(8));
    let term = run_render(view, 20, 1);
    // Col 4 inactive.
    let cell4 = term.cell((4, 0)).unwrap();
    assert_eq!(cell4.symbol(), "│", "guide at col 4");
    assert_eq!(cell4.fg, Color::DarkGray, "col 4 uses inactive fg");
    // Col 8 active.
    let cell8 = term.cell((8, 0)).unwrap();
    assert_eq!(cell8.symbol(), "│", "guide at col 8");
    assert_eq!(cell8.fg, Color::Gray, "col 8 uses active fg");
}

#[test]
fn indent_guides_custom_char_paints_that_char() {
    // Use ':' as guide character.
    let b = View::from_str("        code");
    let v = vp(20, 1);
    let view = indent_guide_view(&b, &v, 4, ':', Color::DarkGray, Color::Gray, None);
    let term = run_render(view, 20, 1);
    assert_eq!(
        term.cell((4, 0)).unwrap().symbol(),
        ":",
        "custom guide char ':' at col 4"
    );
}

#[test]
fn indent_guides_account_for_diff_filler_rows() {
    // DiffFiller paints 2 blank rows immediately above doc row 5, so doc
    // rows 5-6 (8 leading spaces, guide at col 4) land at screen rows 7-8
    // (rows 0-4 at 0-4, fillers at 5-6). Guides must follow the same
    // mapping — they used to paint 2 rows too high, onto the fillers.
    let b = View::from_str("a\nb\nc\nd\ne\n        f\n        g");
    let v = vp(20, 10);
    let df = DiffFiller {
        before: vec![(5, 2)],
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
        indent_guides_enabled: true,
        indent_guide_char: '│',
        indent_guide_shiftwidth: 4,
        indent_guide_fg: Color::DarkGray,
        indent_guide_active_fg: Color::Gray,
        indent_guide_active_col: None,
        eol_hints: &[],
        blame_plan: None,
        diff_filler: Some(&df),
        background: Style::default(),
    };
    let term = run_render(view, 20, 10);

    // Filler rows (screen 5-6) must NOT carry guides.
    for y in [5u16, 6u16] {
        assert_ne!(
            term.cell((4, y)).unwrap().symbol(),
            "│",
            "filler row {y} must not carry an indent guide"
        );
    }
    // Doc rows 5-6 paint below the fillers at screen rows 7-8 and must
    // carry a guide at col 4.
    for y in [7u16, 8u16] {
        assert_eq!(
            term.cell((4, y)).unwrap().symbol(),
            "│",
            "doc row at screen {y} must carry an indent guide"
        );
    }
}
