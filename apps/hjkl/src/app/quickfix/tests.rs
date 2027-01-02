//! Tests for the quickfix integration.

use super::sources::resolve_make_argv;
use crate::app::App;
use hjkl_quickfix::{
    QfEntry,
    QfKind,
    QfList,
};
use std::path::PathBuf;

#[test]
fn make_argv_appends_extra_after_makeprg() {
    let (prog, args) = resolve_make_argv("cargo check", "--offline -j4").unwrap();
    assert_eq!(prog, "cargo");
    assert_eq!(args, vec!["check", "--offline", "-j4"]);
}

#[test]
fn make_argv_program_always_from_makeprg_not_extra() {
    // Even a hostile `extra` cannot change which binary runs.
    let (prog, args) = resolve_make_argv("make", "/tmp/evil --do-bad").unwrap();
    assert_eq!(prog, "make", "program must come from makeprg");
    assert_eq!(args, vec!["/tmp/evil", "--do-bad"]);
}

#[test]
fn make_argv_empty_makeprg_is_none_even_with_extra() {
    // With an empty makeprg, extra must NOT be promoted to the program.
    assert!(resolve_make_argv("", "/tmp/evil").is_none());
    assert!(resolve_make_argv("   ", "evilprog arg").is_none());
}

fn entry(path: &str, row: usize, col: usize, message: &str) -> QfEntry {
    QfEntry {
        path: PathBuf::from(path),
        row,
        col,
        kind: QfKind::Grep,
        message: message.to_string(),
    }
}

// ── format ──────────────────────────────────────────────────────────

/// Entries render as `path:line:col message` — a single space between
/// the location column and the message, no alignment padding and no
/// separator glyph, regardless of differing path widths.
#[test]
fn qf_format_list_renders_path_line_col_space_message() {
    let mut list = QfList::new();
    list.set(vec![
        entry("a.rs", 0, 0, "short"),
        entry("a_much_longer_path/name.rs", 11, 33, "longer one"),
    ]);
    let text = super::dock::qf_format_list(&list);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0], "a.rs:1:1 short");
    assert_eq!(lines[1], "a_much_longer_path/name.rs:12:34 longer one");
    assert!(
        !text.contains('│'),
        "no separator glyph in the simplified format"
    );
}

// ── span layout ─────────────────────────────────────────────────────

/// The path part of the location column must be styled differently from
/// its `:line:col` suffix, the boundary between the two must land
/// EXACTLY at the path/colon transition, and the message column must be
/// a single dim span (no syntax highlighting, no separator span).
#[test]
fn qf_dock_spans_styles_path_loc_and_dim_code() {
    let app = App::new(None, false, None, None).unwrap();
    let entries = vec![entry("src/main.rs", 4, 7, "unused variable")];
    let layouts = super::dock::qf_row_layouts(&{
        let mut l = QfList::new();
        l.set(entries.clone());
        l
    });
    let spans = app.qf_dock_spans(&entries, &layouts, None);
    assert_eq!(spans.len(), 1);
    let row = &spans[0];
    // path span + loc-suffix span + one dim code span. No separator, no
    // per-token syntax spans.
    assert_eq!(row.len(), 3, "expected exactly 3 spans, got {row:?}");

    let path_len = "src/main.rs".len();
    let (p_start, p_end, p_style) = row[0];
    assert_eq!((p_start, p_end), (0, path_len), "path span boundaries");
    assert_eq!(p_style.fg, Some(app.theme.ui.text));

    let (l_start, l_end, l_style) = row[1];
    assert_eq!(
        l_start, path_len,
        "loc-suffix span must start EXACTLY where the path span ends"
    );
    assert!(l_end > l_start);
    assert_eq!(l_style.fg, Some(app.theme.ui.non_text));

    // The code column is one dim span starting after the single space
    // that follows `path:line:col`, covering the whole message.
    let loc = "src/main.rs:5:8";
    let code_start = loc.len() + 1;
    let (c_start, c_end, c_style) = row[2];
    assert_eq!(c_start, code_start, "code span starts after the space");
    assert_eq!(c_end, code_start + "unused variable".len());
    assert_eq!(
        c_style.fg,
        Some(app.theme.ui.non_text),
        "the whole message is dim — only a search match gets a color"
    );
}

// ── search-match overlay ────────────────────────────────────────────

/// A grep-provenance list (pattern stored, the exact state
/// `qf_run_grep` leaves behind: `set` + `set_search_pattern`) must
/// yield search-style spans EXACTLY over each pattern occurrence in
/// the message, shifted into the code column.
#[test]
fn qf_dock_spans_overlays_search_matches_in_code_column() {
    let app = App::new(None, false, None, None).unwrap();
    // "alpha match beta match": occurrences at bytes 6..11 and 17..22.
    let entries = vec![entry(
        "src/x.qf-test-unknown-ext",
        0,
        0,
        "alpha match beta match",
    )];
    let mut list = QfList::new();
    list.set(entries.clone());
    list.set_search_pattern(Some("match".to_string()));
    let layouts = super::dock::qf_row_layouts(&list);
    let code_start = "src/x.qf-test-unknown-ext:1:1".len() + 1;

    let spans = app.qf_dock_spans(&entries, &layouts, list.search_pattern());
    let row = &spans[0];
    let search_style = app.theme.ui.search_match_style();
    let match_spans: Vec<_> = row
        .iter()
        .filter(|(_, _, st)| *st == search_style)
        .collect();
    assert_eq!(
        match_spans.len(),
        2,
        "one search span per occurrence, got {row:?}"
    );
    assert_eq!(
        (match_spans[0].0, match_spans[0].1),
        (code_start + 6, code_start + 11),
        "first occurrence must sit exactly over 'match' in the code column"
    );
    assert_eq!(
        (match_spans[1].0, match_spans[1].1),
        (code_start + 17, code_start + 22)
    );
    // Nothing else may overlap the match ranges — the overlay must be
    // the ONLY style inside a match (it wins over syntax).
    for &(s, e, st) in row {
        if st == search_style {
            continue;
        }
        for &&(ms, me, _) in &match_spans {
            assert!(
                e <= ms || s >= me,
                "non-search span ({s},{e}) overlaps match ({ms},{me})"
            );
        }
    }
}

/// A pattern-less list (the state `:make`/`:cexpr`/diagnostics leave
/// behind: `set` with no `set_search_pattern`) must yield NO
/// search-style spans even when the message contains text that a stale
/// pattern would have matched.
#[test]
fn qf_dock_spans_no_overlay_without_a_pattern() {
    let app = App::new(None, false, None, None).unwrap();
    let entries = vec![entry("src/x.qf-test-unknown-ext", 0, 0, "alpha match beta")];
    let mut list = QfList::new();
    list.set(entries.clone()); // `set` also clears any prior pattern
    let layouts = super::dock::qf_row_layouts(&list);

    let spans = app.qf_dock_spans(&entries, &layouts, list.search_pattern());
    let search_style = app.theme.ui.search_match_style();
    assert!(
        spans[0].iter().all(|(_, _, st)| *st != search_style),
        "no search-style spans without a stored pattern, got {:?}",
        spans[0]
    );
}

/// The overlay WINS over an underlying (syntax) span on overlap: the
/// base span is split around the match and the match range carries
/// only the overlay style. Expressed directly against
/// `overlay_search_ranges` so no real grammar is needed.
#[test]
fn overlay_search_ranges_wins_over_underlying_spans() {
    use ratatui::style::Color;
    use ratatui::style::Style as RStyle;
    let syntax = RStyle::default().fg(Color::Rgb(1, 2, 3));
    let search = RStyle::default().fg(Color::Rgb(9, 9, 9)).bg(Color::Black);

    // One broad syntax span [0, 10); match at [3, 6).
    let merged = super::dock::overlay_search_ranges(vec![(0, 10, syntax)], &[(3, 6)], search);
    assert_eq!(
        merged,
        vec![(0, 3, syntax), (3, 6, search), (6, 10, syntax)],
        "base span must split around the match; match carries ONLY the overlay style"
    );

    // A match straddling two adjacent syntax spans truncates both.
    let merged = super::dock::overlay_search_ranges(
        vec![(0, 5, syntax), (5, 10, syntax)],
        &[(4, 7)],
        search,
    );
    assert_eq!(
        merged,
        vec![(0, 4, syntax), (4, 7, search), (7, 10, syntax)]
    );

    // Empty overlay is a no-op.
    let merged = super::dock::overlay_search_ranges(vec![(0, 5, syntax)], &[], search);
    assert_eq!(merged, vec![(0, 5, syntax)]);
}

/// `compile_qf_search_regex` mirrors rg's `--smart-case`: insensitive
/// for all-lowercase patterns, sensitive once the pattern has an
/// uppercase letter; invalid patterns disable the overlay (None).
#[test]
fn compile_qf_search_regex_smart_case_and_invalid() {
    let re = super::dock::compile_qf_search_regex("match").expect("valid pattern");
    assert!(
        re.is_match("has MATCH here"),
        "lowercase pattern → insensitive"
    );

    let re = super::dock::compile_qf_search_regex("Match").expect("valid pattern");
    assert!(
        !re.is_match("has match here"),
        "uppercase pattern → sensitive"
    );
    assert!(re.is_match("has Match here"));

    assert!(
        super::dock::compile_qf_search_regex("(unclosed").is_none(),
        "invalid regex must disable the overlay, not panic"
    );
}
