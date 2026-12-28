//! Operator (`d`, `c`, `y`, `g~`/`gu`/`gU`, `J`, dot-repeat) FSM tests.

use super::harness::*;

#[test]
fn delete_space_deletes_char_right() {
    // `d<Space>` deletes the char under the cursor (charwise, like `dl`/`x`).
    let mut e = editor_with("hello");
    run_keys(&mut e, "d ");
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 0),
        "ello",
        "d<Space> should delete one char right"
    );
}

#[test]
fn dot_repeats_last_change() {
    let mut e = editor_with("aaa bbb ccc");
    run_keys(&mut e, "dw");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "bbb ccc");
    run_keys(&mut e, ".");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "ccc");
}

#[test]
fn dot_repeats_change_operator_with_text() {
    let mut e = editor_with("foo foo foo");
    run_keys(&mut e, "cwbar<Esc>");
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 0),
        "bar foo foo"
    );
    // Move past the space.
    run_keys(&mut e, "w");
    run_keys(&mut e, ".");
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 0),
        "bar bar foo"
    );
}

#[test]
fn dot_repeats_x() {
    let mut e = editor_with("abcdef");
    run_keys(&mut e, "x");
    run_keys(&mut e, "..");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "def");
}

#[test]
fn cw_on_whitespace_acts_like_dw() {
    // Cursor on whitespace: `cw` changes just the whitespace run (like `dw`),
    // not through the following word (which `ce` would do).
    let mut e = editor_with("foo   bar");
    run_keys(&mut e, "3l"); // move onto the first space (col 3)
    run_keys(&mut e, "cwX<Esc>");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "fooXbar");
}

#[test]
fn dw_on_last_word_keeps_newline() {
    // vim `:h word` special case: `dw` on the last word of a line stops at
    // end-of-line, it does not eat the newline and join the next line.
    let mut e = editor_with("foo bar\nbaz");
    run_keys(&mut e, "wdw");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "foo ");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 1), "baz");
}

#[test]
fn d2w_into_midline_word_not_clamped() {
    // The special case only applies when the LAST word moved over ends its
    // line. `d2w` whose last word is mid-line on a later row still spans it.
    let mut e = editor_with("foo\nbar baz");
    run_keys(&mut e, "d2w");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "baz");
}

#[test]
fn dot_repeat_count_replaces_not_multiplies() {
    // vim `[count].` replaces the stored count (`:h .`), it does not multiply.
    let mut e = editor_with("abcdefghij");
    run_keys(&mut e, "3x");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "defghij");
    run_keys(&mut e, "2.");
    // 2 more chars deleted, not 3*2=6.
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "fghij");
}

#[test]
fn dot_repeat_plain_reuses_stored_count() {
    // A plain `.` reuses the change's original count (3), not 1.
    let mut e = editor_with("abcdefghij");
    run_keys(&mut e, "3x");
    run_keys(&mut e, ".");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "ghij");
}

#[test]
fn count_operator_motion_compose() {
    let mut e = editor_with("one two three four five");
    run_keys(&mut e, "d3w");
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 0),
        "four five"
    );
}

#[test]
fn two_dd_deletes_two_lines() {
    let mut e = editor_with("a\nb\nc");
    run_keys(&mut e, "2dd");
    assert_eq!(e.buffer().row_count(), 1);
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "c");
}

/// Vim's `dd` leaves the cursor on the first non-blank of the line
/// that now sits at the deleted row — not at the end of the
/// previous line, which is where tui-textarea's raw cut would
/// park it.
#[test]
fn dd_in_middle_puts_cursor_on_first_non_blank_of_next() {
    let mut e = editor_with("one\ntwo\n    three\nfour");
    e.jump_cursor(1, 2);
    run_keys(&mut e, "dd");
    // View: ["one", "    three", "four"]
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 1),
        "    three"
    );
    assert_eq!(e.cursor(), (1, 4));
}

#[test]
fn dd_on_last_line_puts_cursor_on_first_non_blank_of_prev() {
    let mut e = editor_with("one\n  two\nthree");
    e.jump_cursor(2, 0);
    run_keys(&mut e, "dd");
    // View: ["one", "  two"]
    assert_eq!(e.buffer().row_count(), 2);
    assert_eq!(e.cursor(), (1, 2));
}

#[test]
fn dd_on_only_line_leaves_empty_buffer_and_cursor_at_zero() {
    let mut e = editor_with("lonely");
    run_keys(&mut e, "dd");
    assert_eq!(e.buffer().row_count(), 1);
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "");
    assert_eq!(e.cursor(), (0, 0));
}

#[test]
fn count_dd_puts_cursor_on_first_non_blank_of_remaining() {
    let mut e = editor_with("a\nb\nc\n   d\ne");
    // Cursor on row 1, "3dd" deletes b/c/   d → lines become [a, e].
    e.jump_cursor(1, 0);
    run_keys(&mut e, "3dd");
    assert_eq!(
        rope_to_lines_vec(&e.buffer().rope()),
        &["a".to_string(), "e".to_string()]
    );
    assert_eq!(e.cursor(), (1, 0));
}

#[test]
fn dd_then_j_uses_first_non_blank_not_sticky_col() {
    // View: 3 lines with predictable widths.
    // Line 0: "    line one"   (12 chars, first-non-blank at col 4)
    // Line 1: "    line two"   (12 chars, first-non-blank at col 4)
    // Line 2: "  xy"           (4 chars, indices 0-3; last char at col 3)
    //
    // Cursor starts at col 8 on line 0.  After `dd`:
    //   - line 0 is deleted; cursor lands on first-non-blank of new line 0
    //     ("    line two") → col 4.
    //   - sticky_col must be updated to 4.
    //
    // Then `j` moves to "  xy" (4 chars, max col = 3).
    //   - With the fix   : sticky_col=4 → clamps to col 3 (last char).
    //   - Without the fix: sticky_col=8 → clamps to col 3 (same clamp).
    //
    // To make the two cases distinguishable we choose line 2 with
    // exactly 6 chars ("  xyz!") so max col = 5:
    //   - fix   : sticky_col=4 → lands at col 4.
    //   - no fix: sticky_col=8 → clamps to col 5.
    let mut e = editor_with("    line one\n    line two\n  xyz!");
    // Move to col 8 on line 0.
    e.jump_cursor(0, 8);
    assert_eq!(e.cursor(), (0, 8));
    // `dd` deletes line 0; cursor should land on first-non-blank of
    // the new line 0 ("    line two" → col 4).
    run_keys(&mut e, "dd");
    assert_eq!(
        e.cursor(),
        (0, 4),
        "dd must place cursor on first-non-blank"
    );
    // `j` moves to "  xyz!" (6 chars, cols 0-5).
    // Bug: stale sticky_col=8 clamps to col 5 (last char).
    // Fixed: sticky_col=4 → lands at col 4.
    run_keys(&mut e, "j");
    let (row, col) = e.cursor();
    assert_eq!(row, 1);
    assert_eq!(
        col, 4,
        "after dd, j should use the column dd established (4), not pre-dd sticky_col (8)"
    );
}

#[test]
fn gu_lowercases_motion_range() {
    let mut e = editor_with("HELLO WORLD");
    run_keys(&mut e, "guw");
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 0),
        "hello WORLD"
    );
    assert_eq!(e.cursor(), (0, 0));
}

#[test]
fn g_u_uppercases_text_object() {
    let mut e = editor_with("hello world");
    // gUiw uppercases the word at the cursor.
    run_keys(&mut e, "gUiw");
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 0),
        "HELLO world"
    );
    assert_eq!(e.cursor(), (0, 0));
}

#[test]
fn g_tilde_toggles_case_of_range() {
    let mut e = editor_with("Hello World");
    run_keys(&mut e, "g~iw");
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 0),
        "hELLO World"
    );
}

#[test]
fn g_uu_uppercases_current_line() {
    let mut e = editor_with("select 1\nselect 2");
    run_keys(&mut e, "gUU");
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 0),
        "SELECT 1"
    );
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 1),
        "select 2"
    );
}

#[test]
fn gugu_lowercases_current_line() {
    let mut e = editor_with("FOO BAR\nBAZ");
    run_keys(&mut e, "gugu");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "foo bar");
}

#[test]
fn visual_u_uppercases_selection() {
    let mut e = editor_with("hello world");
    // v + e selects "hello" (inclusive of last char), U uppercases.
    run_keys(&mut e, "veU");
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 0),
        "HELLO world"
    );
}

#[test]
fn visual_line_u_lowercases_line() {
    let mut e = editor_with("HELLO WORLD\nOTHER");
    run_keys(&mut e, "Vu");
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 0),
        "hello world"
    );
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 1), "OTHER");
}

#[test]
fn g_uu_with_count_uppercases_multiple_lines() {
    let mut e = editor_with("one\ntwo\nthree\nfour");
    // `3gUU` uppercases 3 lines starting from the cursor.
    run_keys(&mut e, "3gUU");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "ONE");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 1), "TWO");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 2), "THREE");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 3), "four");
}

#[test]
fn dl_on_last_char_still_deletes_it() {
    // `dl` / `x`-equivalent at EOL must delete the last char —
    // operator motion allows endpoint past-last even though bare
    // `l` stops before.
    let mut e = editor_with("ab");
    e.jump_cursor(0, 1);
    run_keys(&mut e, "dl");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "a");
}

#[test]
fn case_op_preserves_yank_register() {
    let mut e = editor_with("target");
    run_keys(&mut e, "yy");
    let yank_before = e.yank().to_string();
    // gUU changes the line but must not clobber the yank register.
    run_keys(&mut e, "gUU");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "TARGET");
    assert_eq!(
        e.yank(),
        yank_before,
        "case ops must preserve the yank buffer"
    );
}

// ─── Operators with line-edge and file-edge motions ───────────────────

#[test]
fn d_dollar_deletes_to_eol() {
    let mut e = editor_with("hello world");
    e.jump_cursor(0, 5);
    run_keys(&mut e, "d$");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "hello");
}

#[test]
fn d_zero_deletes_to_line_start() {
    let mut e = editor_with("hello world");
    e.jump_cursor(0, 6);
    run_keys(&mut e, "d0");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "world");
}

#[test]
fn d_caret_deletes_to_first_non_blank() {
    let mut e = editor_with("    hello");
    e.jump_cursor(0, 6);
    run_keys(&mut e, "d^");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "    llo");
}

#[test]
fn d_capital_g_deletes_to_end_of_file() {
    let mut e = editor_with("a\nb\nc\nd");
    e.jump_cursor(1, 0);
    run_keys(&mut e, "dG");
    assert_eq!(rope_to_lines_vec(&e.buffer().rope()), &["a".to_string()]);
}

#[test]
fn d_gg_deletes_to_start_of_file() {
    let mut e = editor_with("a\nb\nc\nd");
    e.jump_cursor(2, 0);
    run_keys(&mut e, "dgg");
    assert_eq!(rope_to_lines_vec(&e.buffer().rope()), &["d".to_string()]);
}

#[test]
fn cw_is_ce_quirk() {
    // `cw` on a non-blank word must NOT eat the trailing whitespace;
    // it behaves like `ce` so the replacement lands before the space.
    let mut e = editor_with("foo bar");
    run_keys(&mut e, "cwxyz<Esc>");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "xyz bar");
}

// ─── Single-char edits ────────────────────────────────────────────────

#[test]
fn big_d_deletes_to_eol() {
    let mut e = editor_with("hello world");
    e.jump_cursor(0, 5);
    run_keys(&mut e, "D");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "hello");
}

#[test]
fn big_c_deletes_to_eol_and_inserts() {
    let mut e = editor_with("hello world");
    e.jump_cursor(0, 5);
    run_keys(&mut e, "C!<Esc>");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "hello!");
}

#[test]
fn j_joins_next_line_with_space() {
    let mut e = editor_with("hello\nworld");
    run_keys(&mut e, "J");
    assert_eq!(
        rope_to_lines_vec(&e.buffer().rope()),
        &["hello world".to_string()]
    );
}

#[test]
fn j_strips_leading_whitespace_on_join() {
    let mut e = editor_with("hello\n    world");
    run_keys(&mut e, "J");
    assert_eq!(
        rope_to_lines_vec(&e.buffer().rope()),
        &["hello world".to_string()]
    );
}

#[test]
fn big_x_deletes_char_before_cursor() {
    let mut e = editor_with("hello");
    e.jump_cursor(0, 3);
    run_keys(&mut e, "X");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "helo");
}

#[test]
fn s_substitutes_char_and_enters_insert() {
    // Default is motion_sneak=true (#196) so `s` enters sneak. Disable
    // it for this test to exercise vim's stock substitute-char behaviour.
    let mut e = editor_with("hello");
    e.settings_mut().motion_sneak = false;
    run_keys(&mut e, "sX<Esc>");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "Xello");
}

#[test]
fn count_x_deletes_many() {
    let mut e = editor_with("abcdef");
    run_keys(&mut e, "3x");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "def");
}

// ─── VisualLine delete / change ───────────────────────────────────────

#[test]
fn visual_line_delete_removes_full_lines() {
    let mut e = editor_with("a\nb\nc\nd");
    run_keys(&mut e, "Vjd");
    assert_eq!(
        rope_to_lines_vec(&e.buffer().rope()),
        &["c".to_string(), "d".to_string()]
    );
}

#[test]
fn visual_line_change_leaves_blank_line() {
    let mut e = editor_with("a\nb\nc");
    run_keys(&mut e, "Vjc");
    assert_eq!(e.vim_mode(), VimMode::Insert);
    run_keys(&mut e, "X<Esc>");
    // `Vjc` wipes rows 0-1's contents and leaves a blank line in
    // their place (vim convention). Typing `X` lands on that blank
    // first line.
    assert_eq!(
        rope_to_lines_vec(&e.buffer().rope()),
        &["X".to_string(), "c".to_string()]
    );
}

#[test]
fn cc_leaves_blank_line() {
    let mut e = editor_with("a\nb\nc");
    e.jump_cursor(1, 0);
    run_keys(&mut e, "ccX<Esc>");
    assert_eq!(
        rope_to_lines_vec(&e.buffer().rope()),
        &["a".to_string(), "X".to_string(), "c".to_string()]
    );
}

#[test]
fn cc_preserves_indent_with_autoindent() {
    // autoindent defaults on → `cc` keeps the changed line's leading
    // whitespace and drops the cursor after it (vim parity).
    let mut e = editor_with("fn f() {\n    let x = 1;\n}");
    e.jump_cursor(1, 4);
    run_keys(&mut e, "ccbar<Esc>");
    assert_eq!(
        rope_to_lines_vec(&e.buffer().rope()),
        &[
            "fn f() {".to_string(),
            "    bar".to_string(),
            "}".to_string()
        ]
    );
}

/// Helper: collect rope lines (strip trailing `\n`) into a `Vec<String>`.
fn rope_lines(e: &Editor<hjkl_buffer::View, impl hjkl_engine::types::Host>) -> Vec<String> {
    rope_to_lines_vec(&e.buffer().rope())
}

#[test]
fn cj_preserves_indent_and_leaves_one_line() {
    // `cj` changes current line + line below (linewise). With autoindent on
    // the first changed line's indent (4 spaces) is preserved.
    // nvim --clean verified: ["fn f() {", "    bar", "}"]
    let mut e = editor_with("fn f() {\n    a;\n    b;\n}");
    e.jump_cursor(1, 4);
    run_keys(&mut e, "cjbar<Esc>");
    assert_eq!(
        rope_lines(&e),
        &[
            "fn f() {".to_string(),
            "    bar".to_string(),
            "}".to_string(),
        ]
    );
}

#[test]
fn ck_change_up_uses_top_line_indent() {
    // `ck` changes current line + line above (linewise). Cursor on line 2
    // (`    b;`); the top of the changed range is line 1 (`    a;`, 4-space
    // indent). With autoindent that indent is preserved.
    // nvim --clean verified (cursor(3,5) then `normal ckbar`):
    // ["fn f() {", "    bar", "}"]
    let mut e = editor_with("fn f() {\n    a;\n    b;\n}");
    e.jump_cursor(2, 4);
    run_keys(&mut e, "ckbar<Esc>");
    assert_eq!(
        rope_lines(&e),
        &[
            "fn f() {".to_string(),
            "    bar".to_string(),
            "}".to_string(),
        ]
    );
}

#[test]
fn visual_line_change_preserves_indent() {
    // `Vjc` selects lines 1-2 in visual-line mode then changes them.
    // With autoindent the first selected line's indent (4 spaces) is kept.
    // nvim --clean verified: ["fn f() {", "    bar", "}"]
    let mut e = editor_with("fn f() {\n    a;\n    b;\n}");
    e.jump_cursor(1, 4);
    run_keys(&mut e, "Vjcbar<Esc>");
    assert_eq!(
        rope_lines(&e),
        &[
            "fn f() {".to_string(),
            "    bar".to_string(),
            "}".to_string(),
        ]
    );
}

#[test]
fn cip_preserves_indent_on_indented_paragraph() {
    // `cip` on a paragraph that starts with indented lines should keep the
    // first paragraph line's leading whitespace (4 spaces) on the inserted
    // line. `top` and `bot` lines are intact.
    // nvim --clean verified: blank lines contain a single space (autoindent
    // artefact); the changed line is "    XXX".
    let mut e = editor_with("top\n\n    a;\n    b;\n\nbot");
    e.jump_cursor(2, 4);
    run_keys(&mut e, "cipXXX<Esc>");
    let lines = rope_lines(&e);
    // "top" and "bot" must be untouched.
    assert_eq!(lines[0], "top");
    assert_eq!(*lines.last().unwrap(), "bot");
    // The paragraph collapsed to one line carrying the original indent.
    let changed_idx = lines.iter().position(|l| l.trim() == "XXX").unwrap();
    assert_eq!(lines[changed_idx], "    XXX");
}

#[test]
fn cc_no_indent_when_autoindent_off() {
    // With autoindent disabled `cc` wipes the whole line (cursor at col 0).
    let mut e = editor_with("    a;");
    e.settings_mut().autoindent = false;
    e.jump_cursor(0, 4);
    run_keys(&mut e, "ccbar<Esc>");
    assert_eq!(rope_lines(&e), &["bar".to_string()]);
}

#[test]
fn gj_joins_without_inserting_space() {
    let mut e = editor_with("hello\n    world");
    run_keys(&mut e, "gJ");
    // No space inserted, leading whitespace preserved.
    assert_eq!(
        rope_to_lines_vec(&e.buffer().rope()),
        &["hello    world".to_string()]
    );
}

#[test]
fn gj_noop_on_last_line() {
    let mut e = editor_with("only");
    run_keys(&mut e, "gJ");
    assert_eq!(rope_to_lines_vec(&e.buffer().rope()), &["only".to_string()]);
}

#[test]
fn dge_deletes_to_end_of_previous_word() {
    let mut e = editor_with("foo bar baz");
    e.jump_cursor(0, 8);
    // d + ge from 'b' of "baz": range is ge → col 6 ('r' of bar),
    // inclusive, so cols 6-8 ("r b") are cut.
    run_keys(&mut e, "dge");
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 0),
        "foo baaz"
    );
}

#[test]
fn buffer_content_mirrors_textarea_after_delete() {
    let mut e = editor_with("alpha bravo charlie");
    run_keys(&mut e, "dw");
    let text = e
        .buffer()
        .rope()
        .to_string()
        .trim_end_matches('\n')
        .to_string();
    assert_eq!(e.buffer().as_string(), text);
}

#[test]
fn buffer_content_mirrors_textarea_after_dd() {
    let mut e = editor_with("a\nb\nc\nd");
    run_keys(&mut e, "jdd");
    let text = e
        .buffer()
        .rope()
        .to_string()
        .trim_end_matches('\n')
        .to_string();
    assert_eq!(e.buffer().as_string(), text);
}

// Fix #3: dd on last line clamps cursor to new last content row.
#[test]
fn dd_last_line_clamps_cursor_to_new_last_row() {
    let mut e = editor_with("foo\nbar\n");
    e.jump_cursor(1, 0);
    run_keys(&mut e, "dd");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "foo");
    assert_eq!(
        e.cursor(),
        (0, 0),
        "cursor should clamp to row 0 after dd on last content line"
    );
}

// Fix #4: d$ cursor lands on last char, not one past.
#[test]
fn d_dollar_cursor_on_last_char() {
    let mut e = editor_with("hello world\n");
    e.jump_cursor(0, 5);
    run_keys(&mut e, "d$");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "hello");
    assert_eq!(
        e.cursor(),
        (0, 4),
        "d$ should leave cursor on col 4, not col 5"
    );
}
