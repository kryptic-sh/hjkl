//! Plain text, background, syntax spans, search, conceal, EOB, and diagnostic overlay tests.

use super::*;
use ratatui::style::{
    Color,
    Modifier,
};

#[test]
fn sanitize_control_neutralizes_escape_sequences() {
    // ESC and other C0 controls must never render verbatim (OSC 52
    // clipboard hijack, title spoofing). They map to width-1 Control
    // Pictures glyphs.
    assert_eq!(sanitize_control('\u{1b}'), '\u{241b}'); // ESC → ␛
    assert_eq!(sanitize_control('\0'), '\u{2400}'); // NUL → ␀
    assert_eq!(sanitize_control('\u{07}'), '\u{2407}'); // BEL → ␇
    assert_eq!(sanitize_control('\u{7f}'), '\u{2421}'); // DEL → ␡
    assert_eq!(sanitize_control('\u{9b}'), '\u{fffd}'); // C1 CSI → replacement
    // Tab is handled by the caller and passes through.
    assert_eq!(sanitize_control('\t'), '\t');
    // Printable text is untouched, including wide/unicode.
    for ch in ['a', 'Z', '9', ' ', 'é', '世', '🦀'] {
        assert_eq!(sanitize_control(ch), ch);
    }
    // Every replacement is single-width, matching the width calculation.
    for c in ['\u{1b}', '\0', '\u{7f}', '\u{9b}'] {
        assert_eq!(sanitize_control(c).width().unwrap_or(1), 1);
    }
}

#[test]
fn diff_filler_screen_offset_accounts_for_inserted_rows() {
    // Two filler rows: one before line 2, one before line 5.
    let df = DiffFiller {
        before: vec![(2, 1), (5, 1)],
        style: Style::default(),
    };
    // From top_row 0: line 0 has no filler above it.
    assert_eq!(df.screen_offset(0, 0), 0);
    assert_eq!(df.screen_offset(0, 1), 1);
    // Line 2 sits below its own leading filler → +1.
    assert_eq!(df.screen_offset(0, 2), 3);
    assert_eq!(df.screen_offset(0, 4), 5);
    // Past the second filler (before line 5) → +2 total.
    assert_eq!(df.screen_offset(0, 5), 7);
    // Filler above the viewport top is not counted.
    assert_eq!(df.screen_offset(3, 4), 1);
    assert_eq!(df.screen_offset(3, 5), 3);
    // count_before is the per-line leading filler count.
    assert_eq!(df.count_before(2), 1);
    assert_eq!(df.count_before(3), 0);
}

#[test]
fn renders_plain_chars_into_terminal_buffer() {
    let b = View::from_str("hello\nworld");
    let v = vp(20, 5);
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
    let term = run_render(view, 20, 5);
    assert_eq!(term.cell((0, 0)).unwrap().symbol(), "h");
    assert_eq!(term.cell((4, 0)).unwrap().symbol(), "o");
    assert_eq!(term.cell((0, 1)).unwrap().symbol(), "w");
    assert_eq!(term.cell((4, 1)).unwrap().symbol(), "d");
}

/// #303: a non-default `background` fills the WHOLE area — including cells
/// past a line's text and blank rows past EOB — while syntax fg still layers
/// on top. `Style::default()` (transparent) leaves cell backgrounds unset so
/// the terminal's own bg shows through.
#[test]
fn background_fills_area_and_transparent_leaves_it_unset() {
    let bg = Color::Rgb(0x1a, 0x1b, 0x26);
    // Opaque: every cell — the text cell, the trailing empty cell on the
    // same row, and a blank row past the single line — carries the bg.
    let b = View::from_str("hi");
    let v = vp(6, 3);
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
        background: Style::default().bg(bg),
    };
    let term = run_render(view, 6, 3);
    assert_eq!(term.cell((0, 0)).unwrap().symbol(), "h");
    assert_eq!(term.cell((0, 0)).unwrap().bg, bg, "text cell carries bg");
    assert_eq!(
        term.cell((4, 0)).unwrap().bg,
        bg,
        "trailing empty cell past text carries bg"
    );
    assert_eq!(
        term.cell((3, 2)).unwrap().bg,
        bg,
        "blank row past EOB carries bg"
    );

    // Transparent: identical geometry, default background → no fill.
    let b2 = View::from_str("hi");
    let view2 = BufferView {
        buffer: &b2,
        viewport: &v,
        selection: None,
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
    let term2 = run_render(view2, 6, 3);
    assert_eq!(
        term2.cell((4, 0)).unwrap().bg,
        Color::Reset,
        "transparent leaves trailing cell bg unset (terminal shows through)"
    );
    assert_eq!(term2.cell((3, 2)).unwrap().bg, Color::Reset);
}

#[test]
fn layered_spans_blend_broad_bg_with_narrow_fg() {
    // Regression: a wide `@markup.raw.block`-style span carrying only
    // `bg = ...` must shine through a narrow `@keyword`-style span
    // carrying only `fg = ...`. Pre-0.6.1 the narrow span won outright
    // and dropped the broad bg, which made markdown code-block tinting
    // impossible without bloating every injected language's captures.
    use hjkl_buffer::Span;
    let b = View::from_str("fn main() {}");
    let v = vp(20, 1);
    // id=1 = broad code-block bg, id=2 = narrow keyword fg.
    let spans = vec![vec![
        Span::new(0, 12, 1), // bg-only, whole line
        Span::new(0, 2, 2),  // fg-only, just "fn"
    ]];
    let resolver = |id: u32| -> Style {
        match id {
            1 => Style::default().bg(Color::DarkGray),
            2 => Style::default().fg(Color::Magenta),
            _ => Style::default(),
        }
    };
    let view = BufferView {
        buffer: &b,
        viewport: &v,
        selection: None,
        resolver: &resolver,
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
        spans: &spans,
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
    let term = run_render(view, 20, 1);
    // Cols 0-1 ("fn"): narrow fg + broad bg.
    for x in 0u16..2 {
        let cell = term.cell((x, 0)).unwrap();
        assert_eq!(cell.fg, Color::Magenta, "col {x}: fg from narrow span");
        assert_eq!(cell.bg, Color::DarkGray, "col {x}: bg from broad span");
    }
    // Cols 2-11 (" main() {}"): broad bg only, no fg set.
    for x in 2u16..12 {
        let cell = term.cell((x, 0)).unwrap();
        assert_eq!(cell.bg, Color::DarkGray, "col {x}: bg from broad span");
        assert_eq!(
            cell.fg,
            Color::Reset,
            "col {x}: no fg set (broad span is bg-only)"
        );
    }
}

#[test]
fn narrow_span_with_explicit_bg_still_overrides_broad_bg() {
    // Regression: a narrow span that DOES set bg must override the
    // broader span's bg. Earlier "narrowest-wins-completely" behaviour
    // had this trivially; the new layered logic relies on
    // `Style::patch` overriding only set fields, so we pin it.
    use hjkl_buffer::Span;
    let b = View::from_str("hello world");
    let v = vp(20, 1);
    let spans = vec![vec![
        Span::new(0, 11, 1), // broad bg = DarkGray
        Span::new(6, 11, 2), // narrow bg = Red (overrides)
    ]];
    let resolver = |id: u32| -> Style {
        match id {
            1 => Style::default().bg(Color::DarkGray),
            2 => Style::default().bg(Color::Red),
            _ => Style::default(),
        }
    };
    let view = BufferView {
        buffer: &b,
        viewport: &v,
        selection: None,
        resolver: &resolver,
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
        spans: &spans,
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
    let term = run_render(view, 20, 1);
    // Cols 0-5 ("hello "): broad bg only.
    for x in 0u16..6 {
        assert_eq!(term.cell((x, 0)).unwrap().bg, Color::DarkGray);
    }
    // Cols 6-10 ("world"): narrow bg wins.
    for x in 6u16..11 {
        assert_eq!(
            term.cell((x, 0)).unwrap().bg,
            Color::Red,
            "col {x}: narrow span's bg overrides broad bg"
        );
    }
}

/// Style table for the block-bg tests: id 1 = block tint (the
/// `@markup.raw.block` shape), id 2 = a narrow bg (hex-colour swatch).
fn block_bg_styles(id: u32) -> Style {
    match id {
        1 => Style::default().bg(Color::DarkGray),
        2 => Style::default().bg(Color::Red),
        _ => Style::default(),
    }
}

#[test]
fn block_bg_span_fills_the_rest_of_the_row() {
    // A block span (a multi-row span covering the row's end, recorded as
    // one byte past the content — see `hjkl_syntax::row_local_end`) tints
    // the whole row, not just the text. Without this a markdown code block's
    // bg is a ragged shape ending at each line's last character.
    use hjkl_buffer::Span;
    let b = View::from_str("ls -la\n\necho hi\n");
    let v = vp(20, 4);
    // Row 0 and row 2 have text; row 1 is blank INSIDE the block, so its
    // only span is the zero-content `0..1` marker.
    let spans = vec![
        vec![Span::new(0, 7, 1)], // "ls -la" is 6 bytes → 7 crosses eol
        vec![Span::new(0, 1, 1)], // blank row inside the block
        vec![Span::new(0, 8, 1)], // "echo hi" is 7 bytes → 8 crosses eol
    ];
    let resolver = block_bg_styles as fn(u32) -> Style;
    let view = BufferView {
        resolver: &resolver,
        spans: &spans,
        ..base_view(&b, &v)
    };
    let term = run_render(view, 20, 4);
    for y in 0u16..3 {
        for x in 0u16..20 {
            assert_eq!(
                term.cell((x, y)).unwrap().bg,
                Color::DarkGray,
                "row {y} col {x}: block tint must span the full row"
            );
        }
    }
    // Row 3 is past the block — untouched.
    assert_eq!(term.cell((0, 3)).unwrap().bg, Color::Reset);
}

#[test]
fn span_ending_at_the_last_char_does_not_fill_the_row() {
    // The counterpart: a single-row bg span (a hex-colour swatch, a TODO
    // marker) ends AT the content and must not bleed past the text.
    use hjkl_buffer::Span;
    let b = View::from_str("ls -la\n");
    let v = vp(20, 2);
    let spans = vec![vec![Span::new(0, 6, 1)]]; // exactly the 6 content bytes
    let resolver = block_bg_styles as fn(u32) -> Style;
    let view = BufferView {
        resolver: &resolver,
        spans: &spans,
        ..base_view(&b, &v)
    };
    let term = run_render(view, 20, 2);
    for x in 0u16..6 {
        assert_eq!(term.cell((x, 0)).unwrap().bg, Color::DarkGray, "col {x}");
    }
    for x in 6u16..20 {
        assert_eq!(
            term.cell((x, 0)).unwrap().bg,
            Color::Reset,
            "col {x}: a span ending at the last char must not fill past it"
        );
    }
}

#[test]
fn cursorline_bg_wins_over_a_block_bg_span() {
    // The cursor row's highlight must stay visible inside a code block:
    // the block tint is suppressed there, across text AND trailing cells.
    use hjkl_buffer::Span;
    let b = View::from_str("ls -la\necho hi\n");
    let v = vp(20, 3);
    let spans = vec![vec![Span::new(0, 7, 1)], vec![Span::new(0, 8, 1)]];
    let resolver = block_bg_styles as fn(u32) -> Style;
    let view = BufferView {
        resolver: &resolver,
        spans: &spans,
        cursor_line_bg: Style::default().bg(Color::Blue),
        cursor_line_row: Some(1),
        ..base_view(&b, &v)
    };
    let term = run_render(view, 20, 3);
    // Row 0: block tint, full row.
    for x in 0u16..20 {
        assert_eq!(term.cell((x, 0)).unwrap().bg, Color::DarkGray, "col {x}");
    }
    // Row 1 (cursor row): cursorline bg over text and trailing cells.
    for x in 0u16..20 {
        assert_eq!(
            term.cell((x, 1)).unwrap().bg,
            Color::Blue,
            "col {x}: cursorline bg must override the block tint"
        );
    }
}

#[test]
fn cursorline_keeps_a_bg_span_in_another_colour_on_the_cursor_row() {
    // Only the block's own colour yields to the cursorline. A bg span in
    // a different colour inside the row — a hex-colour swatch — still
    // paints, so the swatch does not vanish when the cursor lands on it.
    use hjkl_buffer::Span;
    let b = View::from_str("bg: #ff0000\n");
    let v = vp(20, 2);
    let spans = vec![vec![
        Span::new(0, 12, 1), // block span (crosses eol), DarkGray
        Span::new(4, 11, 2), // "#ff0000" swatch, Red
    ]];
    let resolver = block_bg_styles as fn(u32) -> Style;
    let view = BufferView {
        resolver: &resolver,
        spans: &spans,
        cursor_line_bg: Style::default().bg(Color::Blue),
        cursor_line_row: Some(0),
        ..base_view(&b, &v)
    };
    let term = run_render(view, 20, 2);
    for x in 0u16..4 {
        assert_eq!(term.cell((x, 0)).unwrap().bg, Color::Blue, "col {x}");
    }
    for x in 4u16..11 {
        assert_eq!(
            term.cell((x, 0)).unwrap().bg,
            Color::Red,
            "col {x}: a bg span in another colour keeps it on the cursor row"
        );
    }
    for x in 11u16..20 {
        assert_eq!(term.cell((x, 0)).unwrap().bg, Color::Blue, "col {x}");
    }
}

#[test]
fn cursorline_also_drops_a_narrow_span_carrying_the_block_colour() {
    // Regression: a fence line. markdown captures the ``` as
    // `@markup.raw.block` a SECOND time, as a narrow span covering just
    // those three characters, on top of the wide block span. Suppressing
    // only the wide one left the ``` glyphs painting the block tint over
    // the cursorline — the cursor row read as three tinted cells followed
    // by cursorline.
    use hjkl_buffer::Span;
    let b = View::from_str("```bash\nls -la\n");
    let v = vp(20, 2);
    let spans = vec![vec![
        Span::new(0, 8, 1), // wide block span, crosses eol
        Span::new(0, 3, 1), // the fence's ```, same style, single row
    ]];
    let resolver = block_bg_styles as fn(u32) -> Style;
    let view = BufferView {
        resolver: &resolver,
        spans: &spans,
        cursor_line_bg: Style::default().bg(Color::Blue),
        cursor_line_row: Some(0),
        ..base_view(&b, &v)
    };
    let term = run_render(view, 20, 2);
    for x in 0u16..20 {
        assert_eq!(
            term.cell((x, 0)).unwrap().bg,
            Color::Blue,
            "col {x}: the ``` cells must yield to the cursorline too"
        );
    }
}

#[test]
fn syntax_span_fg_resolves_via_table() {
    use hjkl_buffer::Span;
    let b = View::from_str("SELECT foo");
    let v = vp(20, 1);
    let spans = vec![vec![Span::new(0, 6, 7)]];
    let resolver = |id: u32| -> Style {
        if id == 7 {
            Style::default().fg(Color::Red)
        } else {
            Style::default()
        }
    };
    let view = BufferView {
        buffer: &b,
        viewport: &v,
        selection: None,
        resolver: &resolver,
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
        spans: &spans,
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
    let term = run_render(view, 20, 1);
    for x in 0..6 {
        assert_eq!(term.cell((x, 0)).unwrap().fg, Color::Red);
    }
}

#[test]
fn search_bg_paints_match_cells() {
    use regex::Regex;
    let b = View::from_str("foo bar foo");
    let v = vp(20, 1);
    let pat = Regex::new("foo").unwrap();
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
    for x in 0..3 {
        assert_eq!(term.cell((x, 0)).unwrap().bg, Color::Magenta);
    }
    // " bar " between matches stays default bg.
    assert_ne!(term.cell((3, 0)).unwrap().bg, Color::Magenta);
    for x in 8..11 {
        assert_eq!(term.cell((x, 0)).unwrap().bg, Color::Magenta);
    }
}

#[test]
fn conceal_replaces_byte_range() {
    let b = View::from_str("see https://example.com end");
    let v = vp(30, 1);
    let conceals = vec![Conceal {
        row: 0,
        start_byte: 4,                             // start of "https"
        end_byte: 4 + "https://example.com".len(), // end of URL
        replacement: "🔗".to_string(),
    }];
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
        conceals: &conceals,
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
    let term = run_render(view, 30, 1);
    // Cells 0..=3: "see "
    assert_eq!(term.cell((0, 0)).unwrap().symbol(), "s");
    assert_eq!(term.cell((3, 0)).unwrap().symbol(), " ");
    // Cell 4: the link emoji (a wide char takes 2 cells; we just
    // assert the first cell holds the replacement char).
    assert_eq!(term.cell((4, 0)).unwrap().symbol(), "🔗");
}

#[test]
fn horizontal_scroll_clips_left_chars() {
    let b = View::from_str("abcdefgh");
    let mut v = vp(4, 1);
    v.top_col = 3;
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
    let term = run_render(view, 4, 1);
    assert_eq!(term.cell((0, 0)).unwrap().symbol(), "d");
    assert_eq!(term.cell((3, 0)).unwrap().symbol(), "g");
}

// 0.0.37 — `BufferView` lost `View::spans` / `View::search_pattern`
// and now takes them as parameters. The tests below cover the new
// shape: empty/missing parameters, multi-row spans, regex hlsearch,
// and the interaction with cursor / selection / wrap.

fn view_with<'a>(
    b: &'a View,
    viewport: &'a Viewport,
    resolver: &'a (impl StyleResolver + 'a),
    spans: &'a [Vec<Span>],
    search_pattern: Option<&'a regex::Regex>,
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
        gutter: None,
        search_bg: Style::default().bg(Color::Magenta),
        signs: &[],
        conceals: &[],
        spans,
        search_pattern,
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
fn empty_spans_param_renders_default_style() {
    let b = View::from_str("hello");
    let v = vp(10, 1);
    let r = no_styles as fn(u32) -> Style;
    let view = view_with(&b, &v, &r, &[], None);
    let term = run_render(view, 10, 1);
    assert_eq!(term.cell((0, 0)).unwrap().symbol(), "h");
    assert_eq!(term.cell((0, 0)).unwrap().fg, Color::Reset);
}

#[test]
fn spans_param_paints_styled_byte_range() {
    let b = View::from_str("abcdef");
    let v = vp(10, 1);
    let resolver = |id: u32| -> Style {
        if id == 3 {
            Style::default().fg(Color::Green)
        } else {
            Style::default()
        }
    };
    let spans = vec![vec![Span::new(0, 3, 3)]];
    let view = view_with(&b, &v, &resolver, &spans, None);
    let term = run_render(view, 10, 1);
    for x in 0..3 {
        assert_eq!(term.cell((x, 0)).unwrap().fg, Color::Green);
    }
    assert_ne!(term.cell((3, 0)).unwrap().fg, Color::Green);
}

#[test]
fn spans_param_handles_per_row_overlay() {
    let b = View::from_str("abc\ndef");
    let v = vp(10, 2);
    let resolver = |id: u32| -> Style {
        if id == 1 {
            Style::default().fg(Color::Red)
        } else {
            Style::default().fg(Color::Green)
        }
    };
    let spans = vec![vec![Span::new(0, 3, 1)], vec![Span::new(0, 3, 2)]];
    let view = view_with(&b, &v, &resolver, &spans, None);
    let term = run_render(view, 10, 2);
    assert_eq!(term.cell((0, 0)).unwrap().fg, Color::Red);
    assert_eq!(term.cell((0, 1)).unwrap().fg, Color::Green);
}

#[test]
fn spans_param_rows_beyond_get_no_styling() {
    let b = View::from_str("abc\ndef\nghi");
    let v = vp(10, 3);
    let resolver = |_: u32| -> Style { Style::default().fg(Color::Red) };
    // Only row 0 carries spans; rows 1 and 2 inherit default.
    let spans = vec![vec![Span::new(0, 3, 0)]];
    let view = view_with(&b, &v, &resolver, &spans, None);
    let term = run_render(view, 10, 3);
    assert_eq!(term.cell((0, 0)).unwrap().fg, Color::Red);
    assert_ne!(term.cell((0, 1)).unwrap().fg, Color::Red);
    assert_ne!(term.cell((0, 2)).unwrap().fg, Color::Red);
}

#[test]
fn search_pattern_none_disables_hlsearch() {
    let b = View::from_str("foo bar foo");
    let v = vp(20, 1);
    let r = no_styles as fn(u32) -> Style;
    // No regex → no Magenta bg anywhere even though `search_bg` is set.
    let view = view_with(&b, &v, &r, &[], None);
    let term = run_render(view, 20, 1);
    for x in 0..11 {
        assert_ne!(term.cell((x, 0)).unwrap().bg, Color::Magenta);
    }
}

#[test]
fn search_pattern_regex_paints_match_bg() {
    use regex::Regex;
    let b = View::from_str("xyz foo xyz");
    let v = vp(20, 1);
    let r = no_styles as fn(u32) -> Style;
    let pat = Regex::new("foo").unwrap();
    let view = view_with(&b, &v, &r, &[], Some(&pat));
    let term = run_render(view, 20, 1);
    // "foo" is at chars 4..7; bg is Magenta there only.
    assert_ne!(term.cell((3, 0)).unwrap().bg, Color::Magenta);
    for x in 4..7 {
        assert_eq!(term.cell((x, 0)).unwrap().bg, Color::Magenta);
    }
    assert_ne!(term.cell((7, 0)).unwrap().bg, Color::Magenta);
}

#[test]
fn search_pattern_unicode_columns_are_charwise() {
    use regex::Regex;
    // "tablé foo" — match "foo" must land on char column 6, not byte.
    let b = View::from_str("tablé foo");
    let v = vp(20, 1);
    let r = no_styles as fn(u32) -> Style;
    let pat = Regex::new("foo").unwrap();
    let view = view_with(&b, &v, &r, &[], Some(&pat));
    let term = run_render(view, 20, 1);
    // "tablé" is 5 chars + space = 6, then "foo" at 6..9.
    assert_eq!(term.cell((6, 0)).unwrap().bg, Color::Magenta);
    assert_eq!(term.cell((8, 0)).unwrap().bg, Color::Magenta);
    assert_ne!(term.cell((5, 0)).unwrap().bg, Color::Magenta);
}

#[test]
fn spans_param_clamps_short_row_overlay() {
    // Row 0 has 3 chars; span past end shouldn't crash or smear.
    let b = View::from_str("abc");
    let v = vp(10, 1);
    let resolver = |_: u32| -> Style { Style::default().fg(Color::Red) };
    let spans = vec![vec![Span::new(0, 100, 0)]];
    let view = view_with(&b, &v, &resolver, &spans, None);
    let term = run_render(view, 10, 1);
    for x in 0..3 {
        assert_eq!(term.cell((x, 0)).unwrap().fg, Color::Red);
    }
}

#[test]
fn spans_and_search_pattern_compose() {
    // hlsearch bg layers on top of the syntax span fg.
    use regex::Regex;
    let b = View::from_str("foo");
    let v = vp(10, 1);
    let resolver = |_: u32| -> Style { Style::default().fg(Color::Green) };
    let spans = vec![vec![Span::new(0, 3, 0)]];
    let pat = Regex::new("foo").unwrap();
    let view = view_with(&b, &v, &resolver, &spans, Some(&pat));
    let term = run_render(view, 10, 1);
    let cell = term.cell((1, 0)).unwrap();
    assert_eq!(cell.fg, Color::Green);
    assert_eq!(cell.bg, Color::Magenta);
}

/// Rows past the last buffer line paint `~` at the first text column
/// (vim's NonText marker). The `non_text_style` fg is applied to those
/// cells; all other cells on those rows stay default.
#[test]
fn tilde_marker_painted_past_eof() {
    // 5-line buffer rendered in a 10-row viewport.
    let b = View::from_str("a\nb\nc\nd\ne");
    let v = vp(10, 10);
    let r = no_styles as fn(u32) -> Style;
    let non_text_fg = Color::DarkGray;
    let view = BufferView {
        buffer: &b,
        viewport: &v,
        selection: None,
        resolver: &r,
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
        non_text_style: Style::default().fg(non_text_fg),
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
    let term = run_render(view, 10, 10);
    // Rows 0-4 have content — first cell should NOT be `~`.
    for row in 0..5u16 {
        assert_ne!(
            term.cell((0, row)).unwrap().symbol(),
            "~",
            "row {row} is a content row, expected no tilde"
        );
    }
    // Rows 5-9 are past EOF — should have `~` at column 0 with non_text fg.
    for row in 5..10u16 {
        let cell = term.cell((0, row)).unwrap();
        assert_eq!(cell.symbol(), "~", "row {row} is past EOF, expected tilde");
        assert_eq!(
            cell.fg, non_text_fg,
            "row {row} tilde should use non_text_style fg"
        );
        // Rest of the row should be blank.
        for x in 1..10u16 {
            assert_eq!(
                term.cell((x, row)).unwrap().symbol(),
                " ",
                "row {row} col {x} after tilde should be blank"
            );
        }
    }
}

/// With `show_eob: false`, rows past the last buffer line stay blank — no
/// `~` marker (vim's `fillchars=eob:`).
#[test]
fn show_eob_false_suppresses_tilde() {
    let b = View::from_str("a\nb\nc");
    let v = vp(10, 8);
    let r = no_styles as fn(u32) -> Style;
    let view = BufferView {
        buffer: &b,
        viewport: &v,
        selection: None,
        resolver: &r,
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
        non_text_style: Style::default().fg(Color::DarkGray),
        show_eob: false,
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
    let term = run_render(view, 10, 8);
    // Rows 3-7 are past EOF — with show_eob off they must NOT show `~`.
    for row in 3..8u16 {
        assert_ne!(
            term.cell((0, row)).unwrap().symbol(),
            "~",
            "row {row} past EOF must be blank when show_eob is false"
        );
    }
}

/// When a gutter is present, rows past EOF paint a blank gutter and
/// `~` at the first text column (after the gutter).
#[test]
fn tilde_marker_with_gutter_past_eof() {
    let b = View::from_str("a\nb");
    let v = vp(10, 5);
    let r = no_styles as fn(u32) -> Style;
    let non_text_fg = Color::DarkGray;
    let view = BufferView {
        buffer: &b,
        viewport: &v,
        selection: None,
        resolver: &r,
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
            numbers: GutterNumbers::Absolute,
            sign_column_width: 0,
            fold_column_width: 0,
        }),
        search_bg: Style::default(),
        signs: &[],
        conceals: &[],
        spans: &[],
        search_pattern: None,
        search_ranges: None,
        non_text_style: Style::default().fg(non_text_fg),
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
    // Rows 2-4 are past EOF.
    for row in 2..5u16 {
        // Gutter (cols 0-3) should be blank.
        for x in 0..4u16 {
            assert_eq!(
                term.cell((x, row)).unwrap().symbol(),
                " ",
                "gutter col {x} on past-EOF row {row} should be blank"
            );
        }
        // Text area starts at col 4: should have `~`.
        let cell = term.cell((4, row)).unwrap();
        assert_eq!(
            cell.symbol(),
            "~",
            "past-EOF row {row}: expected tilde at text column"
        );
        assert_eq!(cell.fg, non_text_fg);
    }
}

#[test]
fn diag_overlay_paints_underline_on_range() {
    // Render "hello world" and apply a DiagOverlay from col 6 to 11.
    // The cells in that range must carry the UNDERLINED modifier; cells
    // outside must not.
    let b = View::from_str("hello world");
    let v = vp(20, 2);
    let overlay = DiagOverlay {
        row: 0,
        col_start: 6,
        col_end: 11,
        style: Style::default().add_modifier(Modifier::UNDERLINED),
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
        gutter: None,
        search_bg: Style::default(),
        signs: &[],
        conceals: &[],
        spans: &[],
        search_pattern: None,
        search_ranges: None,
        non_text_style: Style::default(),
        show_eob: true,
        diag_overlays: &[overlay],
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

    // Cols 0-5 ("hello ") must NOT be underlined.
    for x in 0u16..6 {
        let cell = term.cell((x, 0)).unwrap();
        assert!(
            !cell.modifier.contains(Modifier::UNDERLINED),
            "col {x} must not be underlined (outside overlay)"
        );
    }
    // Cols 6-10 ("world") must be underlined.
    for x in 6u16..11 {
        let cell = term.cell((x, 0)).unwrap();
        assert!(
            cell.modifier.contains(Modifier::UNDERLINED),
            "col {x} must be underlined (inside overlay)"
        );
    }
    // Col 11 (past end, space) must NOT be underlined.
    let cell = term.cell((11, 0)).unwrap();
    assert!(
        !cell.modifier.contains(Modifier::UNDERLINED),
        "col 11 must not be underlined (past overlay end)"
    );
}

#[test]
fn diag_overlay_out_of_viewport_is_ignored() {
    // Overlay on row 5, viewport height = 3 → must not panic or paint.
    let b = View::from_str("a\nb\nc");
    let v = vp(10, 3);
    let overlay = DiagOverlay {
        row: 5,
        col_start: 0,
        col_end: 1,
        style: Style::default().add_modifier(Modifier::UNDERLINED),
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
        gutter: None,
        search_bg: Style::default(),
        signs: &[],
        conceals: &[],
        spans: &[],
        search_pattern: None,
        search_ranges: None,
        non_text_style: Style::default(),
        show_eob: true,
        diag_overlays: &[overlay],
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
    // Must not panic.
    let _term = run_render(view, 10, 3);
}

/// Regression: diag overlay columns are CHAR columns, but the screen is
/// measured in cells — a tab before the range pushes the underlined
/// cells right. `"\tfoo bar baz"` at tab width 4 paints "bar" (chars
/// 5..8) at cells 8..11; the old code painted cells 5..8 ("oo b").
#[test]
fn diag_overlay_tab_before_range_underlines_visual_cells() {
    let b = View::from_str("\tfoo bar baz");
    let v = vp(20, 2);
    let overlay = DiagOverlay {
        row: 0,
        col_start: 5,
        col_end: 8,
        style: Style::default().add_modifier(Modifier::UNDERLINED),
    };
    let mut view = base_view(&b, &v);
    let overlays = [overlay];
    view.diag_overlays = &overlays;
    let term = run_render(view, 20, 2);

    // Cells 0..8 (tab expansion + "foo ") must NOT be underlined.
    for x in 0u16..8 {
        let cell = term.cell((x, 0)).unwrap();
        assert!(
            !cell.modifier.contains(Modifier::UNDERLINED),
            "col {x} must not be underlined (outside overlay)"
        );
    }
    // Cells 8..11 (the visual span of "bar") must be underlined.
    for x in 8u16..11 {
        let cell = term.cell((x, 0)).unwrap();
        assert!(
            cell.modifier.contains(Modifier::UNDERLINED),
            "col {x} must be underlined (inside overlay)"
        );
    }
    // Cells 11.. must NOT be underlined.
    for x in 11u16..20 {
        let cell = term.cell((x, 0)).unwrap();
        assert!(
            !cell.modifier.contains(Modifier::UNDERLINED),
            "col {x} must not be underlined (past overlay end)"
        );
    }
}

/// Same regression from the wide-char side: the overlay range spans the
/// double-width `你` (2 cells), so `col_end - col_start` is one CHAR but
/// the underline must cover two CELLS.
#[test]
fn diag_overlay_wide_char_underlines_both_cells() {
    let b = View::from_str("你x");
    let v = vp(10, 2);
    let overlay = DiagOverlay {
        row: 0,
        col_start: 0,
        col_end: 1,
        style: Style::default().add_modifier(Modifier::UNDERLINED),
    };
    let mut view = base_view(&b, &v);
    let overlays = [overlay];
    view.diag_overlays = &overlays;
    let term = run_render(view, 10, 2);

    assert!(
        term.cell((0, 0))
            .unwrap()
            .modifier
            .contains(Modifier::UNDERLINED),
        "leading cell of 你 must be underlined"
    );
    assert!(
        term.cell((1, 0))
            .unwrap()
            .modifier
            .contains(Modifier::UNDERLINED),
        "trailing cell of 你 must be underlined"
    );
    assert!(
        !term
            .cell((2, 0))
            .unwrap()
            .modifier
            .contains(Modifier::UNDERLINED),
        "x must not be underlined"
    );
}

#[test]
fn diag_overlay_accounts_for_diff_filler_rows() {
    // DiffFiller paints 2 blank rows immediately above doc row 5, so doc
    // row 5 ("hello") lands at screen row 7 (rows 0-4 at 0-4, fillers at
    // 5-6). The overlay must underline screen row 7 — NOT the filler rows.
    let b = View::from_str("a\nb\nc\nd\ne\nhello");
    let v = vp(20, 10);
    let df = DiffFiller {
        before: vec![(5, 2)],
        style: Style::default(),
    };
    let overlay = DiagOverlay {
        row: 5,
        col_start: 0,
        col_end: 5,
        style: Style::default().add_modifier(Modifier::UNDERLINED),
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
        gutter: None,
        search_bg: Style::default(),
        signs: &[],
        conceals: &[],
        spans: &[],
        search_pattern: None,
        search_ranges: None,
        non_text_style: Style::default(),
        show_eob: true,
        diag_overlays: &[overlay],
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
        diff_filler: Some(&df),
        background: Style::default(),
    };
    let term = run_render(view, 20, 10);

    // Filler rows (screen 5-6) must NOT carry the overlay.
    for y in [5u16, 6u16] {
        assert!(
            !term
                .cell((0, y))
                .unwrap()
                .modifier
                .contains(Modifier::UNDERLINED),
            "filler row {y} must not carry the diag overlay"
        );
    }
    // Doc row 5 ("hello") paints below the fillers at screen row 7; its
    // cells must be underlined there.
    for x in 0u16..5 {
        assert!(
            term.cell((x, 7))
                .unwrap()
                .modifier
                .contains(Modifier::UNDERLINED),
            "cell ({x}, 7) must be underlined (doc row 5, below fillers)"
        );
    }
    // Screen row 8 (past the buffer) must not be underlined.
    assert!(
        !term
            .cell((0, 8))
            .unwrap()
            .modifier
            .contains(Modifier::UNDERLINED),
        "row 8 must not be underlined (no overlay past doc row 5)"
    );
}
