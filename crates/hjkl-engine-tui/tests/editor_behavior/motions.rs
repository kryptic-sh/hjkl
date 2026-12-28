//! Motion, line-find, bracket-match, and viewport-scroll tests.

use super::harness::*;

#[test]
fn find_char_method_moves_to_target() {
    // buffer "abcabc", cursor (0,0), f<c> → cursor (0,2).
    let mut e = fresh_editor("abcabc");
    e.jump_cursor(0, 0);
    e.find_char('c', true, false, 1);
    assert_eq!(
        e.cursor(),
        (0, 2),
        "find_char('c', forward=true, till=false, count=1) must land on 'c' at col 2"
    );
}

// ── after_g unit tests (Phase 2b-ii) ────────────────────────────────────

#[test]
fn after_g_gg_jumps_to_top() {
    let content: String = (0..20).map(|i| format!("line {i}\n")).collect();
    let mut e = fresh_editor(&content);
    e.jump_cursor(15, 0);
    e.after_g('g', 1);
    assert_eq!(e.cursor().0, 0, "gg must move cursor to row 0");
}

#[test]
fn after_g_gg_with_count_jumps_line() {
    // 5gg → row 4 (0-indexed).
    let content: String = (0..20).map(|i| format!("line {i}\n")).collect();
    let mut e = fresh_editor(&content);
    e.jump_cursor(0, 0);
    e.after_g('g', 5);
    assert_eq!(e.cursor().0, 4, "5gg must land on row 4");
}

#[test]
fn after_g_gj_moves_down() {
    let mut e = fresh_editor("line0\nline1\nline2\n");
    e.jump_cursor(0, 0);
    e.after_g('j', 1);
    assert_eq!(e.cursor().0, 1, "gj must move down one display row");
}

#[test]
fn after_g_gu_sets_operator_pending() {
    // gU enters operator-pending with Uppercase op; next key applies it.
    let mut e = fresh_editor("hello\n");
    e.after_g('U', 1);
    // The engine should now be chord-pending (Pending::Op set).
    assert!(
        e.is_chord_pending(),
        "gU must set engine chord-pending (Pending::Op)"
    );
}

#[test]
fn after_g_g_star_searches_forward_non_whole_word() {
    // g* on word "foo" in "foobar" should find the match.
    let mut e = fresh_editor("foo foobar\n");
    e.jump_cursor(0, 0); // cursor on 'f' of "foo"
    e.after_g('*', 1);
    // After g* the cursor should have moved (ScreenDown motion is
    // not applicable here; WordAtCursor forward moves to next match).
    // At minimum: no panic and mode stays Normal.
    assert_eq!(e.vim_mode(), VimMode::Normal, "g* must stay in Normal mode");
}

// ── apply_motion controller tests (Phase 3a) ────────────────────────────

#[test]
fn apply_motion_char_left_moves_cursor() {
    let mut e = fresh_editor("hello\n");
    e.jump_cursor(0, 3);
    e.apply_motion(hjkl_engine::MotionKind::CharLeft, 1);
    assert_eq!(e.cursor(), (0, 2), "CharLeft moves one col left");
}

#[test]
fn apply_motion_char_left_clamps_at_col_zero() {
    let mut e = fresh_editor("hello\n");
    e.jump_cursor(0, 0);
    e.apply_motion(hjkl_engine::MotionKind::CharLeft, 1);
    assert_eq!(e.cursor(), (0, 0), "CharLeft at col 0 must not wrap");
}

#[test]
fn apply_motion_char_left_with_count() {
    let mut e = fresh_editor("hello\n");
    e.jump_cursor(0, 4);
    e.apply_motion(hjkl_engine::MotionKind::CharLeft, 3);
    assert_eq!(e.cursor(), (0, 1), "CharLeft count=3 moves three cols left");
}

#[test]
fn apply_motion_char_right_moves_cursor() {
    let mut e = fresh_editor("hello\n");
    e.jump_cursor(0, 0);
    e.apply_motion(hjkl_engine::MotionKind::CharRight, 1);
    assert_eq!(e.cursor(), (0, 1), "CharRight moves one col right");
}

#[test]
fn apply_motion_char_right_clamps_at_last_char() {
    let mut e = fresh_editor("hello\n");
    // "hello" has chars at 0..=4; normal mode clamps at 4.
    e.jump_cursor(0, 4);
    e.apply_motion(hjkl_engine::MotionKind::CharRight, 1);
    assert_eq!(
        e.cursor(),
        (0, 4),
        "CharRight at end must not go past last char"
    );
}

#[test]
fn apply_motion_line_down_moves_cursor() {
    let mut e = fresh_editor("line0\nline1\nline2\n");
    e.jump_cursor(0, 0);
    e.apply_motion(hjkl_engine::MotionKind::LineDown, 1);
    assert_eq!(e.cursor().0, 1, "LineDown moves one row down");
}

#[test]
fn apply_motion_line_down_with_count() {
    let mut e = fresh_editor("line0\nline1\nline2\n");
    e.jump_cursor(0, 0);
    e.apply_motion(hjkl_engine::MotionKind::LineDown, 2);
    assert_eq!(e.cursor().0, 2, "LineDown count=2 moves two rows down");
}

#[test]
fn apply_motion_line_up_moves_cursor() {
    let mut e = fresh_editor("line0\nline1\nline2\n");
    e.jump_cursor(2, 0);
    e.apply_motion(hjkl_engine::MotionKind::LineUp, 1);
    assert_eq!(e.cursor().0, 1, "LineUp moves one row up");
}

#[test]
fn apply_motion_line_up_clamps_at_top() {
    let mut e = fresh_editor("line0\nline1\n");
    e.jump_cursor(0, 0);
    e.apply_motion(hjkl_engine::MotionKind::LineUp, 1);
    assert_eq!(e.cursor().0, 0, "LineUp at top must not go negative");
}

#[test]
fn apply_motion_first_non_blank_down_moves_and_lands_on_non_blank() {
    // Line 0: "  hello" (indent 2), line 1: "  world" (indent 2).
    let mut e = fresh_editor("  hello\n  world\n");
    e.jump_cursor(0, 0);
    e.apply_motion(hjkl_engine::MotionKind::FirstNonBlankDown, 1);
    assert_eq!(e.cursor().0, 1, "FirstNonBlankDown must move to next row");
    assert_eq!(
        e.cursor().1,
        2,
        "FirstNonBlankDown must land on first non-blank col"
    );
}

#[test]
fn apply_motion_first_non_blank_up_moves_and_lands_on_non_blank() {
    let mut e = fresh_editor("  hello\n  world\n");
    e.jump_cursor(1, 4);
    e.apply_motion(hjkl_engine::MotionKind::FirstNonBlankUp, 1);
    assert_eq!(e.cursor().0, 0, "FirstNonBlankUp must move to prev row");
    assert_eq!(
        e.cursor().1,
        2,
        "FirstNonBlankUp must land on first non-blank col"
    );
}

#[test]
fn apply_motion_count_zero_treated_as_one() {
    // count=0 must be normalised to 1 (count.max(1) in apply_motion_kind).
    let mut e = fresh_editor("hello\n");
    e.jump_cursor(0, 3);
    e.apply_motion(hjkl_engine::MotionKind::CharLeft, 0);
    assert_eq!(e.cursor(), (0, 2), "count=0 treated as 1 for CharLeft");
}

// ── apply_motion controller tests (Phase 3b) — word motions ─────────────

#[test]
fn apply_motion_word_forward_moves_to_next_word() {
    // "hello world\n": 'w' from col 0 lands on 'w' of "world" at col 6.
    let mut e = fresh_editor("hello world\n");
    e.jump_cursor(0, 0);
    e.apply_motion(hjkl_engine::MotionKind::WordForward, 1);
    assert_eq!(
        e.cursor(),
        (0, 6),
        "WordForward moves to start of next word"
    );
}

#[test]
fn apply_motion_word_forward_with_count() {
    // "one two three\n": 2w from col 0 → start of "three" at col 8.
    let mut e = fresh_editor("one two three\n");
    e.jump_cursor(0, 0);
    e.apply_motion(hjkl_engine::MotionKind::WordForward, 2);
    assert_eq!(e.cursor(), (0, 8), "WordForward count=2 skips two words");
}

#[test]
fn apply_motion_big_word_forward_moves_to_next_big_word() {
    // "foo.bar baz\n": W from col 0 skips entire "foo.bar" (one WORD) to 'b' at col 8.
    let mut e = fresh_editor("foo.bar baz\n");
    e.jump_cursor(0, 0);
    e.apply_motion(hjkl_engine::MotionKind::BigWordForward, 1);
    assert_eq!(e.cursor(), (0, 8), "BigWordForward skips the whole WORD");
}

#[test]
fn apply_motion_big_word_forward_with_count() {
    // "aa bb cc\n": 2W from col 0 → start of "cc" at col 6.
    let mut e = fresh_editor("aa bb cc\n");
    e.jump_cursor(0, 0);
    e.apply_motion(hjkl_engine::MotionKind::BigWordForward, 2);
    assert_eq!(e.cursor(), (0, 6), "BigWordForward count=2 skips two WORDs");
}

#[test]
fn apply_motion_word_backward_moves_to_prev_word() {
    // "hello world\n": 'b' from col 6 ('w') lands back at col 0 ('h').
    let mut e = fresh_editor("hello world\n");
    e.jump_cursor(0, 6);
    e.apply_motion(hjkl_engine::MotionKind::WordBackward, 1);
    assert_eq!(
        e.cursor(),
        (0, 0),
        "WordBackward moves to start of prev word"
    );
}

#[test]
fn apply_motion_word_backward_with_count() {
    // "one two three\n": 2b from col 8 ('t' of "three") → col 0 ('o' of "one").
    let mut e = fresh_editor("one two three\n");
    e.jump_cursor(0, 8);
    e.apply_motion(hjkl_engine::MotionKind::WordBackward, 2);
    assert_eq!(
        e.cursor(),
        (0, 0),
        "WordBackward count=2 skips two words back"
    );
}

#[test]
fn apply_motion_big_word_backward_moves_to_prev_big_word() {
    // "foo.bar baz\n": B from col 8 ('b' of "baz") → col 0 (start of "foo.bar" WORD).
    let mut e = fresh_editor("foo.bar baz\n");
    e.jump_cursor(0, 8);
    e.apply_motion(hjkl_engine::MotionKind::BigWordBackward, 1);
    assert_eq!(
        e.cursor(),
        (0, 0),
        "BigWordBackward jumps to start of prev WORD"
    );
}

#[test]
fn apply_motion_big_word_backward_with_count() {
    // "aa bb cc\n": 2B from col 6 ('c') → col 0 ('a').
    let mut e = fresh_editor("aa bb cc\n");
    e.jump_cursor(0, 6);
    e.apply_motion(hjkl_engine::MotionKind::BigWordBackward, 2);
    assert_eq!(
        e.cursor(),
        (0, 0),
        "BigWordBackward count=2 skips two WORDs back"
    );
}

#[test]
fn apply_motion_word_end_moves_to_end_of_word() {
    // "hello world\n": 'e' from col 0 lands on 'o' of "hello" at col 4.
    let mut e = fresh_editor("hello world\n");
    e.jump_cursor(0, 0);
    e.apply_motion(hjkl_engine::MotionKind::WordEnd, 1);
    assert_eq!(e.cursor(), (0, 4), "WordEnd moves to end of current word");
}

#[test]
fn apply_motion_word_end_with_count() {
    // "one two three\n": 2e from col 0 → end of "two" at col 6.
    let mut e = fresh_editor("one two three\n");
    e.jump_cursor(0, 0);
    e.apply_motion(hjkl_engine::MotionKind::WordEnd, 2);
    assert_eq!(
        e.cursor(),
        (0, 6),
        "WordEnd count=2 lands on end of second word"
    );
}

#[test]
fn apply_motion_big_word_end_moves_to_end_of_big_word() {
    // "foo.bar baz\n": E from col 0 → end of "foo.bar" WORD at col 6.
    let mut e = fresh_editor("foo.bar baz\n");
    e.jump_cursor(0, 0);
    e.apply_motion(hjkl_engine::MotionKind::BigWordEnd, 1);
    assert_eq!(e.cursor(), (0, 6), "BigWordEnd lands on end of WORD");
}

#[test]
fn apply_motion_big_word_end_with_count() {
    // "aa bb cc\n": 2E from col 0 → end of "bb" at col 4.
    let mut e = fresh_editor("aa bb cc\n");
    e.jump_cursor(0, 0);
    e.apply_motion(hjkl_engine::MotionKind::BigWordEnd, 2);
    assert_eq!(
        e.cursor(),
        (0, 4),
        "BigWordEnd count=2 lands on end of second WORD"
    );
}

// ── apply_motion controller tests (Phase 3c) — line-anchor motions ────────

#[test]
fn apply_motion_line_start_lands_at_col_zero() {
    // "  foo bar  \n": `0` from col 5 → col 0 unconditionally.
    let mut e = fresh_editor("  foo bar  \n");
    e.jump_cursor(0, 5);
    e.apply_motion(hjkl_engine::MotionKind::LineStart, 1);
    assert_eq!(e.cursor(), (0, 0), "LineStart lands at col 0");
}

#[test]
fn apply_motion_line_start_from_beginning_stays_at_col_zero() {
    // Already at col 0 — motion is a no-op but must not panic.
    let mut e = fresh_editor("  foo bar  \n");
    e.jump_cursor(0, 0);
    e.apply_motion(hjkl_engine::MotionKind::LineStart, 1);
    assert_eq!(e.cursor(), (0, 0), "LineStart from col 0 stays at col 0");
}

#[test]
fn apply_motion_home_leaves_closed_fold_closed() {
    // vim's `<Home>` is not a `'foldopen'` `hor` motion, unlike `0`.
    let mut e = fresh_editor("abc def\nxyz\nlast\n");
    e.buffer_mut().add_fold(0, 1, true);
    e.jump_cursor(0, 2);
    e.apply_motion(hjkl_engine::MotionKind::Home, 1);
    assert_eq!(e.cursor(), (0, 0), "Home lands at col 0");
    assert!(e.buffer().is_row_hidden(1), "Home keeps the fold closed");
}

#[test]
fn apply_motion_line_start_opens_closed_fold() {
    let mut e = fresh_editor("abc def\nxyz\nlast\n");
    e.buffer_mut().add_fold(0, 1, true);
    e.jump_cursor(0, 2);
    e.apply_motion(hjkl_engine::MotionKind::LineStart, 1);
    assert_eq!(e.cursor(), (0, 0), "LineStart lands at col 0");
    assert!(!e.buffer().is_row_hidden(1), "LineStart opens the fold");
}

#[test]
fn apply_motion_first_non_blank_lands_on_first_non_blank() {
    // "  foo bar  \n": `^` from col 0 → col 2 ('f').
    let mut e = fresh_editor("  foo bar  \n");
    e.jump_cursor(0, 0);
    e.apply_motion(hjkl_engine::MotionKind::FirstNonBlank, 1);
    assert_eq!(
        e.cursor(),
        (0, 2),
        "FirstNonBlank lands on first non-blank char"
    );
}

#[test]
fn apply_motion_first_non_blank_on_blank_line_lands_on_its_last_char() {
    // "   \n": all whitespace — `^` lands on the last char, as vim's
    // `beginline(BL_WHITE | BL_FIX)` does (nvim 0.12.5: `j^` on "    " → col 3).
    let mut e = fresh_editor("   \n");
    e.jump_cursor(0, 0);
    e.apply_motion(hjkl_engine::MotionKind::FirstNonBlank, 1);
    assert_eq!(
        e.cursor(),
        (0, 2),
        "FirstNonBlank on an all-whitespace line lands on its last char"
    );
}

#[test]
fn apply_motion_line_end_lands_on_last_char() {
    // "  foo bar  \n": last char is the second space at col 10.
    let mut e = fresh_editor("  foo bar  \n");
    e.jump_cursor(0, 0);
    e.apply_motion(hjkl_engine::MotionKind::LineEnd, 1);
    assert_eq!(e.cursor(), (0, 10), "LineEnd lands on last char of line");
}

#[test]
fn apply_motion_line_end_on_empty_line_stays_at_zero() {
    // "\n": empty line — `$` must stay at col 0.
    let mut e = fresh_editor("\n");
    e.jump_cursor(0, 0);
    e.apply_motion(hjkl_engine::MotionKind::LineEnd, 1);
    assert_eq!(e.cursor(), (0, 0), "LineEnd on empty line stays at col 0");
}

// ── apply_motion controller tests (Phase 3d) — doc-level motion ───────────

#[test]
fn goto_line_count_1_lands_on_last_line() {
    // "foo\nbar\nbaz\n": bare `G` (count=1) → last content line (row 2).
    // Count convention: apply_motion_kind normalises 1 → execute_motion
    // with count=1 → FileBottom arm sees count <= 1 → move_bottom(0) =
    // last content row.
    let mut e = fresh_editor("foo\nbar\nbaz\n");
    e.jump_cursor(0, 0);
    e.apply_motion(hjkl_engine::MotionKind::GotoLine, 1);
    assert_eq!(e.cursor(), (2, 0), "bare G lands on last content row");
}

#[test]
fn goto_line_count_5_lands_on_line_5() {
    // 6-line buffer (rows 0-5); `5G` → row 4 (1-based line 5).
    let mut e = fresh_editor("a\nb\nc\nd\ne\nf\n");
    e.jump_cursor(0, 0);
    e.apply_motion(hjkl_engine::MotionKind::GotoLine, 5);
    assert_eq!(e.cursor(), (4, 0), "5G lands on row 4 (1-based line 5)");
}

#[test]
fn goto_line_count_past_buffer_clamps_to_last_line() {
    // "foo\nbar\nbaz\n": `100G` → last content line (row 2), clamped.
    let mut e = fresh_editor("foo\nbar\nbaz\n");
    e.jump_cursor(0, 0);
    e.apply_motion(hjkl_engine::MotionKind::GotoLine, 100);
    assert_eq!(e.cursor(), (2, 0), "100G clamps to last content row");
}

// ── FindRepeat / FindRepeatReverse controller tests (Phase 3e) ────────────

#[test]
fn find_repeat_after_f_finds_next_occurrence() {
    // "abcabc", cursor at (0,0). `fc` lands on (0,2). `;` repeats → (0,5).
    let mut e = fresh_editor("abcabc");
    e.jump_cursor(0, 0);
    e.find_char('c', true, false, 1);
    assert_eq!(e.cursor(), (0, 2), "fc must land on first 'c'");
    e.apply_motion(hjkl_engine::MotionKind::FindRepeat, 1);
    assert_eq!(
        e.cursor(),
        (0, 5),
        "find_repeat (;) must advance to second 'c'"
    );
}

#[test]
fn find_repeat_reverse_after_f_finds_prev_occurrence() {
    // "abcabc", cursor at (0,0). `fc` lands on (0,2). `;` → (0,5). `,` back → (0,2).
    let mut e = fresh_editor("abcabc");
    e.jump_cursor(0, 0);
    e.find_char('c', true, false, 1);
    assert_eq!(e.cursor(), (0, 2), "fc must land on first 'c'");
    e.apply_motion(hjkl_engine::MotionKind::FindRepeat, 1);
    assert_eq!(e.cursor(), (0, 5), "; must advance to second 'c'");
    e.apply_motion(hjkl_engine::MotionKind::FindRepeatReverse, 1);
    assert_eq!(
        e.cursor(),
        (0, 2),
        "find_repeat_reverse (,) must go back to first 'c'"
    );
}

#[test]
fn find_repeat_with_no_prior_find_is_noop() {
    // Fresh editor, no prior find — `;` must not move cursor.
    let mut e = fresh_editor("abcabc");
    e.jump_cursor(0, 3);
    e.apply_motion(hjkl_engine::MotionKind::FindRepeat, 1);
    assert_eq!(
        e.cursor(),
        (0, 3),
        "find_repeat with no prior find must be a no-op"
    );
}

#[test]
fn find_repeat_with_count_advances_count_times() {
    // "aXaXaXaX", cursor (0,0). `fX` → (0,1). `3;` → repeats 3× → (0,7).
    // On "aXaXaX" only two targets follow (0,1), so `3;` fails and stays.
    let mut e = fresh_editor("aXaXaXaX");
    e.jump_cursor(0, 0);
    e.find_char('X', true, false, 1);
    assert_eq!(e.cursor(), (0, 1), "fX must land on first 'X' at col 1");
    e.apply_motion(hjkl_engine::MotionKind::FindRepeat, 3);
    assert_eq!(
        e.cursor(),
        (0, 7),
        "3; must advance 3 times from col 1 to col 7"
    );
}

// ── BracketMatch controller tests (Phase 3f) ───────────────────────────────

#[test]
fn bracket_match_jumps_to_matching_close_paren() {
    // "(abc)", cursor at (0,0) on `(` — `%` must jump to `)` at (0,4).
    let mut e = fresh_editor("(abc)");
    e.jump_cursor(0, 0);
    e.apply_motion(hjkl_engine::MotionKind::BracketMatch, 1);
    assert_eq!(
        e.cursor(),
        (0, 4),
        "% on '(' must land on matching ')' at col 4"
    );
}

#[test]
fn bracket_match_jumps_to_matching_open_paren() {
    // "(abc)", cursor at (0,4) on `)` — `%` must jump back to `(` at (0,0).
    let mut e = fresh_editor("(abc)");
    e.jump_cursor(0, 4);
    e.apply_motion(hjkl_engine::MotionKind::BracketMatch, 1);
    assert_eq!(
        e.cursor(),
        (0, 0),
        "% on ')' must land on matching '(' at col 0"
    );
}

#[test]
fn bracket_match_with_no_match_on_line_is_noop_or_engine_behaviour() {
    // "abcd", cursor at (0,2) — no bracket under cursor; engine returns
    // false from matching_bracket, cursor must not move.
    let mut e = fresh_editor("abcd");
    e.jump_cursor(0, 2);
    e.apply_motion(hjkl_engine::MotionKind::BracketMatch, 1);
    assert_eq!(
        e.cursor(),
        (0, 2),
        "% with no bracket under cursor must be a no-op"
    );
}

// ── Scroll / viewport motion controller tests (Phase 3g) ──────────────────

/// Helper: build a 20-line buffer, set viewport to rows [5..14] (height=10).
fn fresh_viewport_editor() -> Editor {
    let content = many_lines(20);
    let mut e = hjkl_vim::vim_editor(
        hjkl_buffer::View::from_str(&content),
        hjkl_engine::types::DefaultHost::new(),
        hjkl_engine::types::Options::default(),
    );
    // height=10, top_row=5 → visible rows 5..14.
    // set_viewport_height stores to the atomic; sync_buffer_from_textarea
    // propagates it to host.viewport_mut().height so motion helpers see it.
    e.set_viewport_height(10);
    e.sync_buffer_from_textarea();
    e.host_mut().viewport_mut().top_row = 5;
    e
}

#[test]
fn viewport_top_lands_on_first_visible_row() {
    // Viewport top=5, height=10. H (count=1) should land on row 5
    // (the first visible row, offset = count-1 = 0).
    let mut e = fresh_viewport_editor();
    e.jump_cursor(10, 0);
    e.apply_motion(hjkl_engine::MotionKind::ViewportTop, 1);
    assert_eq!(
        e.cursor().0,
        5,
        "H (count=1) must land on viewport top row (5)"
    );
}

#[test]
fn viewport_top_with_count_offsets_down() {
    // H with count=3 → viewport top + (3-1) = 5 + 2 = row 7.
    let mut e = fresh_viewport_editor();
    e.jump_cursor(12, 0);
    e.apply_motion(hjkl_engine::MotionKind::ViewportTop, 3);
    assert_eq!(e.cursor().0, 7, "3H must land at viewport top + 2 = row 7");
}

#[test]
fn viewport_middle_lands_on_middle_visible_row() {
    // Viewport top=5, height=10 → last visible = 14, mid = 5 + (14-5)/2 = 9.
    let mut e = fresh_viewport_editor();
    e.jump_cursor(0, 0);
    e.apply_motion(hjkl_engine::MotionKind::ViewportMiddle, 1);
    assert_eq!(e.cursor().0, 9, "M must land on middle visible row (9)");
}

#[test]
fn viewport_bottom_lands_on_last_visible_row() {
    // L (count=1) → viewport bottom, offset = count-1 = 0 → row 14.
    let mut e = fresh_viewport_editor();
    e.jump_cursor(5, 0);
    e.apply_motion(hjkl_engine::MotionKind::ViewportBottom, 1);
    assert_eq!(
        e.cursor().0,
        14,
        "L (count=1) must land on viewport bottom row (14)"
    );
}

#[test]
fn half_page_down_moves_cursor_by_half_window() {
    // viewport height=10, so half=5. Cursor at row 0 → row 5 after C-d.
    let mut e = hjkl_vim::vim_editor(
        hjkl_buffer::View::from_str(&many_lines(30)),
        hjkl_engine::types::DefaultHost::new(),
        hjkl_engine::types::Options::default(),
    );
    e.set_viewport_height(10);
    e.jump_cursor(0, 0);
    e.apply_motion(hjkl_engine::MotionKind::HalfPageDown, 1);
    assert_eq!(
        e.cursor().0,
        5,
        "<C-d> from row 0 with viewport height=10 must land on row 5"
    );
}

#[test]
fn half_page_up_moves_cursor_by_half_window_reverse() {
    // viewport height=10, half=5. Cursor at row 10 → row 5 after C-u.
    let mut e = hjkl_vim::vim_editor(
        hjkl_buffer::View::from_str(&many_lines(30)),
        hjkl_engine::types::DefaultHost::new(),
        hjkl_engine::types::Options::default(),
    );
    e.set_viewport_height(10);
    e.jump_cursor(10, 0);
    e.apply_motion(hjkl_engine::MotionKind::HalfPageUp, 1);
    assert_eq!(
        e.cursor().0,
        5,
        "<C-u> from row 10 with viewport height=10 must land on row 5"
    );
}

#[test]
fn full_page_down_moves_cursor_by_full_window() {
    // viewport height=10, full = 10 - 2 = 8. Cursor at row 0 → row 8.
    let mut e = hjkl_vim::vim_editor(
        hjkl_buffer::View::from_str(&many_lines(30)),
        hjkl_engine::types::DefaultHost::new(),
        hjkl_engine::types::Options::default(),
    );
    e.set_viewport_height(10);
    e.jump_cursor(0, 0);
    e.apply_motion(hjkl_engine::MotionKind::FullPageDown, 1);
    assert_eq!(
        e.cursor().0,
        8,
        "<C-f> from row 0 with viewport height=10 must land on row 8"
    );
}

#[test]
fn full_page_up_moves_cursor_by_full_window_reverse() {
    // viewport height=10, full=8. Cursor at row 10 → row 2.
    let mut e = hjkl_vim::vim_editor(
        hjkl_buffer::View::from_str(&many_lines(30)),
        hjkl_engine::types::DefaultHost::new(),
        hjkl_engine::types::Options::default(),
    );
    e.set_viewport_height(10);
    e.jump_cursor(10, 0);
    e.apply_motion(hjkl_engine::MotionKind::FullPageUp, 1);
    assert_eq!(
        e.cursor().0,
        2,
        "<C-b> from row 10 with viewport height=10 must land on row 2"
    );
}
