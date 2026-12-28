//! Auto-indent and external filter range tests.

use super::harness::*;

// ── auto_indent_range tests ──────────────────────────────────────────────

/// Helper: build an editor with `expandtab=true` and the given shiftwidth.
fn indent_editor(initial: &str, shiftwidth: usize, expandtab: bool) -> Editor {
    let mut e = fresh_editor(initial);
    e.settings_mut().shiftwidth = shiftwidth;
    e.settings_mut().expandtab = expandtab;
    e
}

#[test]
fn auto_indent_single_line_under_open_brace() {
    // `{\nfoo\n}` — "foo" is at depth 1 under the `{`.
    // With shiftwidth=4 expandtab=true it should become "    foo".
    let mut e = indent_editor("{\nfoo\n}", 4, true);
    // auto-indent only row 1 ("foo").
    e.auto_indent_range((1, 0), (1, 0));
    let lines = rope_to_lines_vec(&e.buffer().rope());
    assert_eq!(lines[1], "    foo", "foo should be indented by 4 spaces");
}

#[test]
fn auto_indent_close_brace_outdents() {
    // `{\n    inner\n}` — the `}` is at depth 1 but starts with a close
    // bracket so effective_depth = 0.
    let mut e = indent_editor("{\n    inner\n}", 4, true);
    e.auto_indent_range((2, 0), (2, 0));
    let lines = rope_to_lines_vec(&e.buffer().rope());
    assert_eq!(lines[2], "}", "`}}` should have zero indent");
}

#[test]
fn auto_indent_whole_buffer_normalizes_mixed_indent() {
    // Mixed-indent input: first line un-indented `{`, second line 1-tab
    // indented body, third line un-indented `}`.
    let src = "{\n\tbody\n}";
    let mut e = indent_editor(src, 4, true);
    let total = e.buffer().row_count();
    e.auto_indent_range((0, 0), (total - 1, 0));
    let lines = rope_to_lines_vec(&e.buffer().rope());
    // `{` — depth 0 at start.
    assert_eq!(lines[0], "{");
    // `body` — depth 1 after `{`.
    assert_eq!(lines[1], "    body");
    // `}` — depth 1 but starts with close → effective_depth 0.
    assert_eq!(lines[2], "}");
}

#[test]
fn auto_indent_respects_expandtab_false_uses_tabs() {
    // Same buffer, but expandtab=false → indent unit is `\t`.
    let src = "{\nbody\n}";
    let mut e = indent_editor(src, 4, false);
    let total = e.buffer().row_count();
    e.auto_indent_range((0, 0), (total - 1, 0));
    let lines = rope_to_lines_vec(&e.buffer().rope());
    assert_eq!(lines[0], "{");
    assert_eq!(lines[1], "\tbody");
    assert_eq!(lines[2], "}");
}

#[test]
fn auto_indent_empty_line_stays_empty() {
    // `{\n\nfoo\n}` — blank line in the middle should stay blank.
    let src = "{\n\nfoo\n}";
    let mut e = indent_editor(src, 4, true);
    let total = e.buffer().row_count();
    e.auto_indent_range((0, 0), (total - 1, 0));
    let lines = rope_to_lines_vec(&e.buffer().rope());
    assert_eq!(lines[1], "", "blank line should stay blank");
    assert_eq!(lines[2], "    foo");
}

#[test]
fn auto_indent_cursor_lands_on_first_nonws_of_start_row() {
    // After `==` / `auto_indent_range` the cursor should be at the first
    // non-whitespace character of start_row (vim parity).
    let src = "{\nfoo\n}";
    let mut e = indent_editor(src, 4, true);
    // Reindent only row 1.
    e.auto_indent_range((1, 0), (1, 0));
    // Row 1 after reindent is "    foo"; first non-ws is col 4.
    let (row, col) = e.cursor();
    assert_eq!(row, 1, "cursor should stay on start_row");
    assert_eq!(col, 4, "cursor should land on first non-ws char (col 4)");
}

#[test]
fn auto_indent_sets_last_indent_range() {
    // After `auto_indent_range` the engine must store the touched row span.
    let src = "{\nfoo\nbar\n}";
    let mut e = indent_editor(src, 4, true);
    let total = e.buffer().row_count();
    e.auto_indent_range((0, 0), (total - 1, 0));
    assert_eq!(
        e.take_last_indent_range(),
        Some((0, total - 1)),
        "take_last_indent_range must return Some with the touched rows"
    );
}

#[test]
fn take_last_indent_range_clears() {
    // A second call after draining must return None.
    let src = "{\nfoo\n}";
    let mut e = indent_editor(src, 4, true);
    e.auto_indent_range((0, 0), (2, 0));
    let _ = e.take_last_indent_range(); // drain
    assert_eq!(
        e.take_last_indent_range(),
        None,
        "second take_last_indent_range must return None"
    );
}

// ── Diagnostic: auto_indent vs cargo fmt on a real source file ────────
//
// Loads `motions/word.rs` (~1033 LOC, mixed real-world Rust patterns:
// method chains, multi-line fn args, match arms, where clauses, closures,
// nested types) at compile time, runs `auto_indent_range` over every row, and
// diffs per-line leading-whitespace counts against the cargo-fmt'd source
// (the file is in the repo, fmt'd by CI on every commit).
//
// The test PRINTS divergences and only fails if more than `THRESHOLD`
// lines disagree — the dumb shiftwidth+bracket algorithm is documented
// to mishandle some patterns (chains, where clauses, etc.). A full
// language-aware indenter is a v2 follow-up. The point of this test is
// to surface the divergence list so we can decide which patterns the
// dumb algo CAN be taught to handle without going full tree-sitter.
//
// To diagnose: run with `--nocapture` to see the full diff.
#[test]
#[ignore = "diagnostic — run with --ignored --nocapture to see auto-indent vs cargo fmt diffs"]
fn auto_indent_vs_cargo_fmt_motions_diagnostic() {
    let original = include_str!("../../../hjkl-engine/src/motions/word.rs");

    let mut e = hjkl_vim::vim_editor(
        hjkl_buffer::View::new(),
        hjkl_engine::types::DefaultHost::new(),
        hjkl_engine::types::Options {
            shiftwidth: 4,
            expandtab: true,
            tabstop: 4,
            ..hjkl_engine::types::Options::default()
        },
    );
    e.set_content(original);

    let row_count = e.buffer().row_count();
    e.auto_indent_range((0, 0), (row_count.saturating_sub(1), 0));

    let after_lines: Vec<String> = rope_to_lines_vec(&e.buffer().rope());
    let original_lines: Vec<&str> = original.lines().collect();

    let leading_ws = |s: &str| s.chars().take_while(|c| c.is_whitespace()).count();

    let mut diffs: Vec<(usize, String, usize, usize)> = Vec::new();
    for (i, (orig, after)) in original_lines.iter().zip(after_lines.iter()).enumerate() {
        let want = leading_ws(orig);
        let got = leading_ws(after);
        if want != got {
            diffs.push((i + 1, orig.trim().chars().take(80).collect(), want, got));
        }
    }

    // Print the first 50 divergences for diagnosis.
    eprintln!(
        "auto_indent_vs_cargo_fmt: {} lines differ out of {} ({}%)",
        diffs.len(),
        original_lines.len(),
        (diffs.len() * 100) / original_lines.len().max(1),
    );
    for (line_no, content, want, got) in diffs.iter().take(50) {
        eprintln!("  L{line_no:5} want={want:2} got={got:2}  {content}");
    }
    if diffs.len() > 50 {
        eprintln!("  ... and {} more", diffs.len() - 50);
    }

    // Soft assertion — track divergence count over time. If the algo
    // gets smarter, this number should drop. If a regression makes it
    // jump, we'll notice. Set the cap generously above current baseline.
    let pct = (diffs.len() * 100) / original_lines.len().max(1);
    // 2026-05-16 baseline after fixing bracket scan + chain continuation:
    // 5 divergences / 1416 lines (<1%). Remaining lines are a single
    // \`let X = if {} else {};\` trailing-\`=\` continuation pattern —
    // documented v2 follow-up. Cap at 2% so any regression in the
    // bracket scan or chain detection trips the test.
    assert!(
        pct < 2,
        "auto_indent diverges from cargo fmt on {pct}% of lines — regression from <1% baseline"
    );
}

// ── filter_range tests ────────────────────────────────────────────────────────

fn make_editor(content: &str) -> Editor {
    let mut e = hjkl_vim::vim_editor(
        hjkl_buffer::View::new(),
        hjkl_engine::types::DefaultHost::new(),
        hjkl_engine::types::Options::default(),
    );
    e.set_content(content);
    e
}

/// `cat` is identity — buffer content must be unchanged after filter_range.
#[test]
fn filter_range_cat_is_identity() {
    let mut e = make_editor("alpha\nbeta\ngamma");
    let result = e.filter_range(0, 2, "cat", None);
    assert!(result.is_ok(), "cat must succeed: {result:?}");
    let lines = rope_to_lines_vec(&e.buffer().rope());
    assert_eq!(lines, vec!["alpha", "beta", "gamma"]);
}

/// Non-existent command returns Err; buffer must be unchanged.
#[test]
fn filter_range_nonexistent_command_returns_err() {
    let mut e = make_editor("line1\nline2");
    let count_before = e.buffer().row_count();
    let result = e.filter_range(0, 1, "__hjkl_no_such_cmd_xyz__", None);
    assert!(result.is_err(), "non-existent command must return Err");
    // View must still have same line count — no mutation on error.
    assert_eq!(e.buffer().row_count(), count_before);
}

/// `sort` reorders lines within the filtered range.
#[test]
fn filter_range_sort_reorders_lines() {
    let mut e = make_editor("banana\napple\ncherry");
    let result = e.filter_range(0, 2, "sort", None);
    assert!(result.is_ok(), "sort must succeed: {result:?}");
    let lines = rope_to_lines_vec(&e.buffer().rope());
    assert_eq!(lines, vec!["apple", "banana", "cherry"]);
}

/// Partial range: only the specified rows are filtered; other rows untouched.
#[test]
fn filter_range_partial_range() {
    // filter rows 1..=2 (banana, apple); row 0 (alpha) must stay
    let mut e = make_editor("alpha\nbanana\napple");
    let result = e.filter_range(1, 2, "sort", None);
    assert!(result.is_ok(), "sort must succeed: {result:?}");
    let lines = rope_to_lines_vec(&e.buffer().rope());
    assert_eq!(lines[0], "alpha", "row 0 must be untouched");
    assert_eq!(&lines[1..], &["apple", "banana"]);
}

/// A slow command must be killed by the timeout; filter_range returns Err
/// and the buffer is unmodified.
#[test]
#[cfg(not(windows))]
fn filter_range_timeout_kills_slow_command() {
    let mut e = make_editor("line1\nline2");
    let before = rope_to_lines_vec(&e.buffer().rope());
    let start = std::time::Instant::now();
    let result = e.filter_range(0, 1, "sleep 30", Some(1));
    let elapsed = start.elapsed();
    assert!(result.is_err(), "slow command must time out: {result:?}");
    assert!(
        elapsed < std::time::Duration::from_secs(3),
        "should return within ~1s timeout + slack, got {elapsed:?}"
    );
    assert_eq!(
        rope_to_lines_vec(&e.buffer().rope()),
        before,
        "buffer must be unchanged"
    );
}
