//! Tests that text from outside reaches no cell as a control character.

use super::*;

/// The symbols of row `y`, one string per cell.
fn symbols(term: &TermBuffer, y: u16) -> Vec<&str> {
    (0..term.area.width)
        .map(|x| term[(x, y)].symbol())
        .collect()
}

fn assert_no_control(term: &TermBuffer) {
    for cell in &term.content {
        assert!(
            !cell.symbol().chars().any(char::is_control),
            "control character in a cell: {:?}",
            cell.symbol()
        );
    }
}

fn hint(text: &str) -> EolHint {
    EolHint {
        row: 0,
        text: text.into(),
        style: Style::default(),
    }
}

#[test]
fn a_hint_shows_control_characters_as_symbols() {
    let b = View::from_str("ab");
    let v = vp(12, 1);
    let hints = [hint("c\u{1b}d\u{7}\te\u{9b}f")];
    let mut view = base_view(&b, &v);
    view.eol_hints = &hints;
    let term = run_render(view, 12, 1);
    assert_no_control(&term);
    assert_eq!(
        symbols(&term, 0),
        [
            "a", "b", " ", " ", "c", "\u{241b}", "d", "\u{2407}", " ", "e", "\u{fffd}", "f"
        ]
    );
}

#[test]
fn a_hint_counts_the_cells_of_wide_and_zero_width_characters() {
    let b = View::from_str("ab");
    let v = vp(10, 1);
    // The last wide character does not fit.
    let hints = [hint("世e\u{301}x\u{1b}世")];
    let mut view = base_view(&b, &v);
    view.eol_hints = &hints;
    let term = run_render(view, 10, 1);
    assert_no_control(&term);
    assert_eq!(
        symbols(&term, 0),
        ["a", "b", " ", " ", "世", " ", "e", "x", "\u{241b}", " "]
    );
}

#[test]
fn a_zero_width_character_ending_a_hint_takes_no_cell() {
    let b = View::from_str("ab");
    let v = vp(8, 1);
    let hints = [hint("de\u{301}")];
    let mut view = base_view(&b, &v);
    view.eol_hints = &hints;
    let term = run_render(view, 8, 1);
    assert_eq!(symbols(&term, 0), ["a", "b", " ", " ", "d", "e", " ", " "]);
}

#[test]
fn a_blame_title_shows_control_characters_as_symbols() {
    let b = View::from_str("ab");
    let v = vp(12, 1);
    let plan = [BlameRow::BorderTop("c\u{1b}\td世e".into())];
    let mut view = base_view(&b, &v);
    view.blame_plan = Some(&plan);
    let term = run_render(view, 12, 1);
    assert_no_control(&term);
    assert_eq!(
        symbols(&term, 0),
        [
            "\u{250c}", "\u{2500}", " ", "c", "\u{241b}", " ", "d", "世", " ", "e", " ", "\u{2510}"
        ]
    );
}

#[test]
fn a_conceal_replacement_shows_control_characters_as_symbols() {
    let b = View::from_str("abcd");
    let v = vp(6, 1);
    let conceals = [Conceal {
        row: 0,
        start_byte: 1,
        end_byte: 3,
        replacement: "\u{1b}\t\u{7}".into(),
    }];
    let mut view = base_view(&b, &v);
    view.conceals = &conceals;
    let term = run_render(view, 6, 1);
    assert_no_control(&term);
    assert_eq!(
        symbols(&term, 0),
        ["a", "\u{241b}", " ", "\u{2407}", "d", " "]
    );
}

#[test]
fn a_sign_shows_a_control_character_as_a_symbol() {
    let b = View::from_str("ab");
    let v = vp(5, 1);
    let signs = [Sign {
        row: 0,
        ch: '\u{1b}',
        style: Style::default(),
        priority: 1,
    }];
    let mut view = base_view(&b, &v);
    view.signs = &signs;
    view.gutter = Some(Gutter {
        width: 2,
        sign_column_width: 1,
        ..Gutter::default()
    });
    let term = run_render(view, 5, 1);
    assert_no_control(&term);
    assert_eq!(symbols(&term, 0), ["\u{241b}", "1", " ", "a", "b"]);
}

#[test]
fn listchars_show_control_characters_as_symbols() {
    let b = View::from_str("\ta ");
    let mut v = vp(7, 1);
    v.tab_width = 3;
    let chars = hjkl_buffer::ListChars {
        tab_lead: '\u{1b}',
        tab_fill: Some('\u{7}'),
        trail: Some('\t'),
        eol: Some('\u{9b}'),
        ..Default::default()
    };
    let mut view = base_view(&b, &v);
    view.listchars = Some(&chars);
    let term = run_render(view, 7, 1);
    assert_no_control(&term);
    assert_eq!(
        symbols(&term, 0),
        [
            "\u{241b}", "\u{2407}", "\u{2407}", "a", " ", "\u{fffd}", " "
        ]
    );
}

#[test]
fn an_indent_guide_shows_a_control_character_as_a_symbol() {
    let b = View::from_str("    ab");
    let v = vp(6, 1);
    let mut view = base_view(&b, &v);
    view.indent_guides_enabled = true;
    view.indent_guide_shiftwidth = 2;
    view.indent_guide_char = '\u{1b}';
    let term = run_render(view, 6, 1);
    assert_no_control(&term);
    assert_eq!(symbols(&term, 0), [" ", " ", "\u{241b}", " ", "a", "b"]);
}
