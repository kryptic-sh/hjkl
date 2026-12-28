//! Fold header, fold index, fold column, and nested fold rendering tests.

use super::*;
use ratatui::style::{
    Color,
    Modifier,
};

/// Closed fold header renders the first line's real content (no summary
/// text), and the `fold_line_bg` is overlaid across that row.
#[test]
fn closed_fold_renders_first_line_content_with_fold_bg() {
    let mut b = View::from_str("a\nb\nc\nd\ne");
    let v = vp(30, 5);
    // Fold rows 1-3 closed. Visible should be: 'a', fold-header, 'e'.
    b.add_fold(1, 3, true);
    let fold_bg = Color::Rgb(0x3a, 0x4a, 0x5a);
    let view = BufferView {
        buffer: &b,
        viewport: &v,
        selection: None,
        resolver: &(no_styles as fn(u32) -> Style),
        cursor_line_bg: Style::default(),
        cursor_line_row: None,
        fold_line_bg: Style::default().bg(fold_bg),
        folds_override: None,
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
        eol_hints: &[],
        blame_plan: None,
        diff_filler: None,
        background: Style::default(),
    };
    let term = run_render(view, 30, 5);
    // Row 0: "a" — normal line, no fold bg.
    assert_eq!(term.cell((0, 0)).unwrap().symbol(), "a");
    assert_ne!(
        term.cell((0, 0)).unwrap().bg,
        fold_bg,
        "row 0 is not a fold header and must NOT carry fold_bg"
    );
    // Row 1: closed fold header — renders doc row 1's real content ('b'),
    // no summary text. The fold_line_bg must be applied.
    assert_eq!(
        term.cell((0, 1)).unwrap().symbol(),
        "b",
        "fold header row must show the first line's real content, not summary text"
    );
    assert_eq!(
        term.cell((0, 1)).unwrap().bg,
        fold_bg,
        "fold header row must carry fold_line_bg"
    );
    // Row 2: "e" (the 5th doc row, after the collapsed range).
    assert_eq!(term.cell((0, 2)).unwrap().symbol(), "e");
}

#[test]
fn mix_colors_averages_rgb_channels() {
    use ratatui::style::Color;
    assert_eq!(
        super::mix_colors(Color::Rgb(0x10, 0x20, 0x30), Color::Rgb(0x30, 0x40, 0x50)),
        Color::Rgb(0x20, 0x30, 0x40),
    );
    // Non-RGB → falls back to the first color (can't average named/indexed).
    assert_eq!(
        super::mix_colors(Color::Rgb(0x10, 0x20, 0x30), Color::Blue),
        Color::Rgb(0x10, 0x20, 0x30),
    );
}

/// When the cursorline lands on a closed fold header, the row bg is the
/// BLEND of `fold_line_bg` and `cursor_line_bg`, not either one alone.
#[test]
fn fold_header_on_cursor_row_blends_bgs() {
    let mut b = View::from_str("a\nb\nc\nd\ne");
    let v = vp(30, 5);
    b.add_fold(1, 3, true);
    let fold_bg = Color::Rgb(0x40, 0x20, 0x60);
    let cursor_bg = Color::Rgb(0x20, 0x30, 0x40);
    let blended = Color::Rgb(0x30, 0x28, 0x50); // channel-wise average
    let view = BufferView {
        buffer: &b,
        viewport: &v,
        selection: None,
        resolver: &(no_styles as fn(u32) -> Style),
        cursor_line_bg: Style::default().bg(cursor_bg),
        // Cursor is on doc row 1 — the fold header row.
        cursor_line_row: Some(1),
        fold_line_bg: Style::default().bg(fold_bg),
        folds_override: None,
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
        eol_hints: &[],
        blame_plan: None,
        diff_filler: None,
        background: Style::default(),
    };
    let term = run_render(view, 30, 5);
    // Row 1 is the fold header AND the cursor row → blended bg.
    assert_eq!(
        term.cell((0, 1)).unwrap().bg,
        blended,
        "fold header on the cursor row must blend fold + cursorline bg"
    );
}

#[test]
fn open_fold_renders_normally() {
    let mut b = View::from_str("a\nb\nc");
    let v = vp(5, 3);
    b.add_fold(0, 2, false); // open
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
    let term = run_render(view, 5, 3);
    assert_eq!(term.cell((0, 0)).unwrap().symbol(), "a");
    assert_eq!(term.cell((0, 1)).unwrap().symbol(), "b");
    assert_eq!(term.cell((0, 2)).unwrap().symbol(), "c");
}

// ── FoldIndex: per-frame hidden-set / marker precompute ────────────────

/// `FoldIndex` must answer exactly what the old per-row scans did —
/// `folds.iter().any(|f| f.hides(row))` and
/// `folds.iter().find(|f| f.closed && f.start_row == row)` — including
/// nested and degenerate closed folds, which a naive "last start <= row"
/// binary search gets wrong (a nested fold can end before an enclosing
/// one while still covering the query row).
#[test]
fn fold_index_matches_naive_fold_scans() {
    use hjkl_buffer::Fold;
    let folds = [
        Fold {
            start_row: 1,
            end_row: 4,
            closed: true,
            auto_generated: false,
        },
        Fold {
            start_row: 2,
            end_row: 3,
            closed: true,
            auto_generated: false, // nested inside [1,4]
        },
        Fold {
            start_row: 6,
            end_row: 6,
            closed: true,
            auto_generated: false, // degenerate: hides nothing
        },
        Fold {
            start_row: 8,
            end_row: 10,
            closed: false,
            auto_generated: false, // open: hides nothing
        },
        Fold {
            start_row: 12,
            end_row: 14,
            closed: true,
            auto_generated: false,
        },
    ];
    let idx = FoldIndex::new(&folds);
    for row in 0..20 {
        let naive_hidden = folds.iter().any(|f| f.hides(row));
        assert_eq!(idx.hidden_at(row), naive_hidden, "hidden_at({row})");
        let naive_marker = folds
            .iter()
            .find(|f| f.closed && f.start_row == row)
            .copied();
        assert_eq!(idx.marker_at(row), naive_marker, "marker_at({row})");
    }
}

/// End-to-end: after the hidden-set precompute, a folded buffer still
/// renders each closed fold's marker at the same collapsed screen row —
/// rows inside a fold are skipped, the marker shows the fold's first
/// line, and content past the fold follows at the collapsed position.
#[test]
fn folded_buffer_renders_markers_at_collapsed_screen_rows() {
    let mut b = View::from_str("a\nb\nc\nd\ne\nf");
    let v = vp(30, 6);
    b.add_fold(1, 2, true); // rows 1-2 collapse to a marker
    b.add_fold(4, 4, true); // single-row closed fold → marker row too
    let view = base_view(&b, &v);
    let term = run_render(view, 30, 6);
    // Screen rows: 0:'a', 1:'b' (fold 1-2 marker), 2:'d' (row 3, past
    // the fold), 3:'e' (fold 4-4 marker), 4:'f', 5:'~' (past EOB).
    assert_eq!(term.cell((0, 0)).unwrap().symbol(), "a");
    assert_eq!(
        term.cell((0, 1)).unwrap().symbol(),
        "b",
        "closed fold 1-2 must render its marker on screen row 1"
    );
    assert_eq!(
        term.cell((0, 2)).unwrap().symbol(),
        "d",
        "row 3 must follow the collapsed fold on screen row 2"
    );
    assert_eq!(
        term.cell((0, 3)).unwrap().symbol(),
        "e",
        "single-row closed fold 4 must render its marker on screen row 3"
    );
    assert_eq!(term.cell((0, 4)).unwrap().symbol(), "f");
    assert_eq!(term.cell((0, 5)).unwrap().symbol(), "~");
}

#[test]
fn same_start_nested_folds_render_closed_widest_extent() {
    use hjkl_buffer::Fold;

    let b = View::from_str("one\ntwo\nthree\nfour\nfive\nsix");
    let v = vp(20, 6);
    let gutter = Gutter {
        fold_column_width: 1,
        ..Default::default()
    };
    let row_text = |term: &TermBuffer, y| {
        (1..20)
            .map(|x| term.cell((x, y)).unwrap().symbol())
            .collect::<String>()
            .trim_end()
            .to_owned()
    };

    // The inner closed fold masks rows 1-2 although its outer peer is open.
    // Host-supplied overrides can arrive inner-first.
    let outer_open_inner_closed = [
        Fold {
            start_row: 0,
            end_row: 2,
            closed: true,
            auto_generated: false,
        },
        Fold {
            start_row: 0,
            end_row: 4,
            closed: false,
            auto_generated: false,
        },
    ];
    let view = BufferView {
        gutter: Some(gutter),
        folds_override: Some(&outer_open_inner_closed),
        ..base_view(&b, &v)
    };
    let term = run_render(view, 20, 6);
    assert_eq!(term.cell((0, 0)).unwrap().symbol(), "▸");
    assert_eq!(
        (0..4).map(|y| row_text(&term, y)).collect::<Vec<_>>(),
        ["one", "four", "five", "six"]
    );

    // A closed outer fold masks through its own end regardless of its inner
    // peer's state.
    for inner_closed in [false, true] {
        let outer_closed = [
            Fold {
                start_row: 0,
                end_row: 4,
                closed: true,
                auto_generated: false,
            },
            Fold {
                start_row: 0,
                end_row: 2,
                closed: inner_closed,
                auto_generated: false,
            },
        ];
        let view = BufferView {
            gutter: Some(gutter),
            folds_override: Some(&outer_closed),
            ..base_view(&b, &v)
        };
        let term = run_render(view, 20, 6);
        assert_eq!(term.cell((0, 0)).unwrap().symbol(), "▸");
        assert_eq!(
            (0..2).map(|y| row_text(&term, y)).collect::<Vec<_>>(),
            ["one", "six"]
        );
    }

    let both_open = [
        Fold {
            start_row: 0,
            end_row: 4,
            closed: false,
            auto_generated: false,
        },
        Fold {
            start_row: 0,
            end_row: 2,
            closed: false,
            auto_generated: false,
        },
    ];
    let view = BufferView {
        gutter: Some(gutter),
        folds_override: Some(&both_open),
        ..base_view(&b, &v)
    };
    let term = run_render(view, 20, 6);
    assert_eq!(term.cell((0, 0)).unwrap().symbol(), "▾");
    assert_eq!(
        (0..6).map(|y| row_text(&term, y)).collect::<Vec<_>>(),
        ["one", "two", "three", "four", "five", "six"]
    );
}

#[test]
fn fold_column_glyph_open_closed_body() {
    // Outer fold rows 1..=4 OPEN, with a CLOSED fold rows 2..=3 inside.
    let mut b = hjkl_buffer::View::from_str("a\nb\nc\nd\ne\nf");
    b.add_fold(1, 4, false); // open outer
    b.add_fold(2, 3, true); // closed inner
    let folds = b.folds();
    assert_eq!(super::fold_column_glyph(&folds, 0), ' ', "row 0: no fold");
    assert_eq!(
        super::fold_column_glyph(&folds, 1),
        '\u{25be}',
        "row 1: open fold start = \u{25be}"
    );
    assert_eq!(
        super::fold_column_glyph(&folds, 2),
        '\u{25b8}',
        "row 2: closed fold start = \u{25b8}"
    );
    // row 4 is inside the open outer fold body (and not a start) → bar.
    assert_eq!(
        super::fold_column_glyph(&folds, 4),
        '\u{2502}',
        "row 4: open fold body = \u{2502}"
    );
    assert_eq!(
        super::fold_column_glyph(&folds, 5),
        ' ',
        "row 5: outside all folds"
    );
}
