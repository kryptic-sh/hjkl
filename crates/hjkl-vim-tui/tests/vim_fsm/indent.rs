//! Indentation (`>>`, `<<`, `=`, `autoindent`, `smartindent`, `<C-t>`, `<C-d>`) FSM tests.

use super::harness::*;

#[test]
fn double_gt_indents_current_line() {
    let mut e = editor_with("hello");
    run_keys(&mut e, ">>");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "  hello");
    // Cursor lands on first non-blank.
    assert_eq!(e.cursor(), (0, 2));
}

#[test]
fn double_lt_outdents_current_line() {
    let mut e = editor_with("    hello");
    run_keys(&mut e, "<lt><lt>");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "  hello");
    assert_eq!(e.cursor(), (0, 2));
}

#[test]
fn count_double_gt_indents_multiple_lines() {
    let mut e = editor_with("a\nb\nc\nd");
    // `3>>` indents 3 lines starting at cursor.
    run_keys(&mut e, "3>>");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "  a");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 1), "  b");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 2), "  c");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 3), "d");
}

#[test]
fn outdent_clips_ragged_leading_whitespace() {
    // Only one space of indent — outdent should strip what's
    // there, not leave anything negative.
    let mut e = editor_with(" x");
    run_keys(&mut e, "<lt><lt>");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "x");
}

#[test]
fn indent_motion_is_always_linewise() {
    // `>w` indents the current line (linewise) — it doesn't
    // insert spaces into the middle of the word.
    let mut e = editor_with("foo bar");
    run_keys(&mut e, ">w");
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 0),
        "  foo bar"
    );
}

#[test]
fn indent_text_object_extends_over_paragraph() {
    let mut e = editor_with("a\nb\n\nc\nd");
    // `>ap` indents the whole paragraph (rows 0..=1).
    run_keys(&mut e, ">ap");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "  a");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 1), "  b");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 2), "");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 3), "c");
}

#[test]
fn visual_line_indent_shifts_selected_rows() {
    let mut e = editor_with("x\ny\nz");
    // Vj selects rows 0..=1 linewise; `>` indents.
    run_keys(&mut e, "Vj>");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "  x");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 1), "  y");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 2), "z");
}

#[test]
fn outdent_empty_line_is_noop() {
    let mut e = editor_with("\nfoo");
    run_keys(&mut e, "<lt><lt>");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "");
}

#[test]
fn indent_skips_empty_lines() {
    // Vim convention: `>>` on an empty line doesn't pad it with
    // trailing whitespace.
    let mut e = editor_with("");
    run_keys(&mut e, ">>");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "");
}

#[test]
fn insert_ctrl_t_indents_current_line() {
    let mut e = editor_with("x");
    // Enter insert, Ctrl-t indents the line; cursor advances too.
    run_keys(&mut e, "i<C-t>");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "  x");
    // After insert-mode start `i` cursor was at (0, 0); Ctrl-t
    // shifts it by SHIFTWIDTH=2.
    assert_eq!(e.cursor(), (0, 2));
}

#[test]
fn insert_ctrl_d_outdents_current_line() {
    let mut e = editor_with("    x");
    // Enter insert-at-end `A`, Ctrl-d outdents by shiftwidth.
    run_keys(&mut e, "A<C-d>");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "  x");
}

#[test]
fn enter_with_autoindent_copies_leading_whitespace() {
    let mut e = editor_with("    foo");
    e.jump_cursor(0, 7);
    run_keys(&mut e, "i<CR>");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 1), "    ");
}

#[test]
fn enter_without_autoindent_inserts_bare_newline() {
    let mut e = editor_with("    foo");
    e.settings_mut().autoindent = false;
    e.jump_cursor(0, 7);
    run_keys(&mut e, "i<CR>");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 1), "");
}

#[test]
fn shift_gt_motion_indents_one_line() {
    // `>w` over a single-line buffer should indent that line by
    // one shiftwidth — operator routes through the operator
    // pipeline like `dw` / `cw`.
    let mut e = editor_with("hello world");
    run_keys(&mut e, ">w");
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 0),
        "  hello world"
    );
}

#[test]
fn shift_lt_motion_outdents_one_line() {
    let mut e = editor_with("    hello world");
    run_keys(&mut e, "<lt>w");
    // Outdent strips up to one shiftwidth (default 2).
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 0),
        "  hello world"
    );
}

#[test]
fn shift_gt_text_object_indents_paragraph() {
    let mut e = editor_with("alpha\nbeta\ngamma\n\nrest");
    e.jump_cursor(0, 0);
    run_keys(&mut e, ">ip");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "  alpha");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 1), "  beta");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 2), "  gamma");
    // Blank separator + the next paragraph stay untouched.
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 4), "rest");
}

// ── smartindent tests ────────────────────────────────────────────────

/// Build an editor with 4-space settings (expandtab, shiftwidth=4,
/// softtabstop=4) for smartindent tests. Does NOT inherit the
/// shiftwidth=2 override from `editor_with`.
fn si_editor(content: &str) -> Editor {
    let opts = hjkl_engine::Options {
        shiftwidth: 4,
        softtabstop: 4,
        expandtab: true,
        smartindent: true,
        autoindent: true,
        ..hjkl_engine::Options::default()
    };
    let mut e = hjkl_vim::vim_editor(
        hjkl_buffer::View::new(),
        hjkl_engine::DefaultHost::new(),
        opts,
    );
    e.set_content(content);
    e
}

#[test]
fn smartindent_bumps_indent_after_open_brace() {
    // "fn foo() {" + Enter → new line has 4 spaces of indent
    let mut e = si_editor("fn foo() {");
    e.jump_cursor(0, 10); // after the `{`
    run_keys(&mut e, "i<CR>");
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 1),
        "    ",
        "smartindent should bump one shiftwidth after {{"
    );
}

#[test]
fn smartindent_no_bump_when_off() {
    // Same input but smartindent=false → just copies prev leading ws
    // (which is empty on "fn foo() {"), so new line is empty.
    let mut e = si_editor("fn foo() {");
    e.settings_mut().smartindent = false;
    e.jump_cursor(0, 10);
    run_keys(&mut e, "i<CR>");
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 1),
        "",
        "without smartindent, no bump: new line copies empty leading ws"
    );
}

#[test]
fn smartindent_uses_tab_when_noexpandtab() {
    // noexpandtab + prev line ends in `{` → new line starts with `\t`
    let opts = hjkl_engine::Options {
        shiftwidth: 4,
        softtabstop: 0,
        expandtab: false,
        smartindent: true,
        autoindent: true,
        ..hjkl_engine::Options::default()
    };
    let mut e = hjkl_vim::vim_editor(
        hjkl_buffer::View::new(),
        hjkl_engine::DefaultHost::new(),
        opts,
    );
    e.set_content("fn foo() {");
    e.jump_cursor(0, 10);
    run_keys(&mut e, "i<CR>");
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 1),
        "\t",
        "noexpandtab: smartindent bump inserts a literal tab"
    );
}

#[test]
fn smartindent_dedent_on_close_brace() {
    // Line is "    " (4 spaces), cursor at col 4, type `}` →
    // leading spaces stripped, `}` at col 0.
    let mut e = si_editor("fn foo() {");
    // Add a second line with only indentation.
    e.set_content("fn foo() {\n    ");
    e.jump_cursor(1, 4); // end of "    "
    run_keys(&mut e, "i}");
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 1),
        "}",
        "close brace on whitespace-only line should dedent"
    );
    assert_eq!(e.cursor(), (1, 1), "cursor should be after the `}}`");
}

#[test]
fn smartindent_no_dedent_when_off() {
    // Same setup but smartindent=false → `}` appended normally.
    let mut e = si_editor("fn foo() {\n    ");
    e.settings_mut().smartindent = false;
    e.jump_cursor(1, 4);
    run_keys(&mut e, "i}");
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 1),
        "    }",
        "without smartindent, `}}` just appends at cursor"
    );
}

#[test]
fn smartindent_no_dedent_mid_line() {
    // Line has "    let x = 1", cursor after `1`; type `}` → no
    // dedent because chars before cursor aren't all whitespace.
    let mut e = si_editor("    let x = 1");
    e.jump_cursor(0, 13); // after `1`
    run_keys(&mut e, "i}");
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 0),
        "    let x = 1}",
        "mid-line `}}` should not dedent"
    );
}

// ── AutoIndent (`=`) FSM tests ───────────────────────────────────────────────

/// Helper: build an editor with shiftwidth=4 expandtab=true.
fn indent_editor_vim(content: &str) -> Editor {
    let opts = hjkl_engine::Options {
        shiftwidth: 4,
        expandtab: true,
        ..hjkl_engine::Options::default()
    };
    let mut e = hjkl_vim::vim_editor(
        hjkl_buffer::View::new(),
        hjkl_engine::DefaultHost::new(),
        opts,
    );
    e.set_content(content);
    e
}

#[test]
fn equal_then_motion_emits_auto_indent_via_fsm() {
    // `=j` — `=` enters op-pending, `j` completes the motion.
    // The FSM should reindent rows 0 and 1 of `{\nbody\n}`.
    let mut e = indent_editor_vim("{\nbody\n}");
    // Start on row 0; `=j` covers rows 0..=1.
    run_keys(&mut e, "=j");
    let lines = rope_to_lines_vec(&e.buffer().rope());
    // Row 0 (`{`) — depth 0 at start, no indent.
    assert_eq!(lines[0], "{");
    // Row 1 (`body`) — depth 1 after `{`, should be indented 4 spaces.
    assert_eq!(lines[1], "    body");
}

#[test]
fn double_equal_reindents_current_line() {
    // `==` — doubled form reindents the current line only.
    let mut e = indent_editor_vim("{\nbody\n}");
    // Move to row 1 then `==`.
    run_keys(&mut e, "j==");
    let lines = rope_to_lines_vec(&e.buffer().rope());
    // Row 1 is now properly indented under the `{`.
    assert_eq!(lines[1], "    body");
    // Row 0 and 2 should be unchanged.
    assert_eq!(lines[0], "{");
    assert_eq!(lines[2], "}");
}
