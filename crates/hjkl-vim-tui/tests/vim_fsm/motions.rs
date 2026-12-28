//! Motion, line-find, section, word, and sticky-column FSM tests.

use super::harness::*;

#[test]
fn f_char_jumps_on_line() {
    let mut e = editor_with("hello world");
    run_keys(&mut e, "fw");
    assert_eq!(e.cursor(), (0, 6));
}

#[test]
fn cap_f_jumps_backward() {
    let mut e = editor_with("hello world");
    e.jump_cursor(0, 10);
    run_keys(&mut e, "Fo");
    assert_eq!(e.cursor().1, 7);
}

#[test]
fn t_stops_before_char() {
    let mut e = editor_with("hello");
    run_keys(&mut e, "tl");
    assert_eq!(e.cursor(), (0, 1));
}

#[test]
fn semicolon_repeats_find() {
    let mut e = editor_with("aa.bb.cc");
    run_keys(&mut e, "f.");
    assert_eq!(e.cursor().1, 2);
    run_keys(&mut e, ";");
    assert_eq!(e.cursor().1, 5);
}

#[test]
fn comma_repeats_find_reverse() {
    let mut e = editor_with("aa.bb.cc");
    run_keys(&mut e, "f.");
    run_keys(&mut e, ";");
    run_keys(&mut e, ",");
    assert_eq!(e.cursor().1, 2);
}

#[test]
fn percent_jumps_to_matching_bracket() {
    let mut e = editor_with("foo(bar)");
    e.jump_cursor(0, 3);
    run_keys(&mut e, "%");
    assert_eq!(e.cursor().1, 7);
    run_keys(&mut e, "%");
    assert_eq!(e.cursor().1, 3);
}

#[test]
fn space_moves_right_like_l() {
    // `<Space>` is vim's right-motion (#197 follow-up: missing vim-compat motion).
    let mut e = editor_with("hello");
    run_keys(&mut e, " ");
    assert_eq!(e.cursor().1, 1, "<Space> should move right one column");
    run_keys(&mut e, "  ");
    assert_eq!(e.cursor().1, 3, "repeated <Space> advances");
}

#[test]
fn space_count_moves_right() {
    let mut e = editor_with("hello world");
    run_keys(&mut e, "3 ");
    assert_eq!(e.cursor().1, 3, "[count]<Space> moves right count cols");
}

#[test]
fn space_wraps_at_eol() {
    // nvim default `whichwrap=b,s` → `<Space>` wraps to the next line at EOL.
    let mut e = editor_with("ab\ncd");
    run_keys(&mut e, "l "); // at 'b' (col 1, last char), space wraps to row 1
    assert_eq!(e.cursor(), (1, 0), "<Space> wraps to next line at EOL");
}

#[test]
fn backspace_wraps_at_bol() {
    // nvim default `whichwrap=b,s` → `<BS>` wraps to the prev line's last char.
    let mut e = editor_with("ab\ncd");
    run_keys(&mut e, "j"); // row 1, col 0 ('c')
    run_keys(&mut e, "<BS>");
    assert_eq!(
        e.cursor(),
        (0, 1),
        "<BS> wraps to prev line's last char at BOL"
    );
}

#[test]
fn ctrl_h_moves_left_like_bs() {
    // Engine treats <C-h> as <BS> (wrapping left), vim-faithful. The hjkl app
    // rebinds <C-h> to window focus before the engine sees it, but engine
    // consumers without that override get the motion.
    let mut e = editor_with("hello");
    run_keys(&mut e, "ll"); // col 2
    run_keys(&mut e, "<C-h>");
    assert_eq!(e.cursor().1, 1, "<C-h> moves left like <BS>");
    let mut e2 = editor_with("ab\ncd");
    run_keys(&mut e2, "j<C-h>");
    assert_eq!(e2.cursor(), (0, 1), "<C-h> wraps to prev line at BOL");
}

#[test]
fn gm_screen_middle() {
    // `gm` → middle of the screen line (viewport_width/2, clamped to EOL).
    // editor_with uses the default 80-col host, so gm = min(40, last_col).
    let mut e = editor_with("hello");
    run_keys(&mut e, "gm");
    assert_eq!(e.cursor().1, 4, "gm clamps to last char on a short line");
    let mut e2 = editor_with("abcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyz");
    run_keys(&mut e2, "gm");
    assert_eq!(e2.cursor().1, 40, "gm lands at width/2 on a long line");
}

#[test]
fn till_repeat_semicolon_skips_adjacent() {
    // `t,` sticks one before the first comma; `;` advances past it to just
    // before the second comma.
    let mut e = editor_with("a,b,c");
    run_keys(&mut e, "t,");
    assert_eq!(e.cursor(), (0, 0));
    run_keys(&mut e, ";");
    assert_eq!(e.cursor(), (0, 2));
}

#[test]
fn h_at_col_zero_does_not_wrap_to_prev_line() {
    let mut e = editor_with("first\nsecond");
    e.jump_cursor(1, 0);
    run_keys(&mut e, "h");
    // Cursor must stay on row 1 col 0 — vim default doesn't wrap.
    assert_eq!(e.cursor(), (1, 0));
}

#[test]
fn l_at_last_char_does_not_wrap_to_next_line() {
    let mut e = editor_with("ab\ncd");
    // Move to last char of row 0 (col 1).
    e.jump_cursor(0, 1);
    run_keys(&mut e, "l");
    // Cursor stays on last char — no wrap.
    assert_eq!(e.cursor(), (0, 1));
}

#[test]
fn count_l_clamps_at_line_end() {
    let mut e = editor_with("abcde");
    // 20l starting at col 0 should land on last char (col 4),
    // not overflow / wrap.
    run_keys(&mut e, "20l");
    assert_eq!(e.cursor(), (0, 4));
}

#[test]
fn count_h_clamps_at_col_zero() {
    let mut e = editor_with("abcde");
    e.jump_cursor(0, 3);
    run_keys(&mut e, "20h");
    assert_eq!(e.cursor(), (0, 0));
}

#[test]
fn sentence_motion_close_paren_jumps_forward() {
    let mut e = editor_with("Alpha. Beta. Gamma.");
    e.jump_cursor(0, 0);
    run_keys(&mut e, ")");
    // Lands on the start of "Beta".
    assert_eq!(e.cursor(), (0, 7));
    run_keys(&mut e, ")");
    assert_eq!(e.cursor(), (0, 13));
}

#[test]
fn sentence_motion_open_paren_jumps_backward() {
    let mut e = editor_with("Alpha. Beta. Gamma.");
    e.jump_cursor(0, 13);
    run_keys(&mut e, "(");
    // Cursor was at start of "Gamma" (col 13); first `(` walks
    // back to the previous sentence's start.
    assert_eq!(e.cursor(), (0, 7));
    run_keys(&mut e, "(");
    assert_eq!(e.cursor(), (0, 0));
}

#[test]
fn sentence_motion_count() {
    let mut e = editor_with("A. B. C. D.");
    e.jump_cursor(0, 0);
    run_keys(&mut e, "3)");
    // 3 forward jumps land on "D".
    assert_eq!(e.cursor(), (0, 9));
}

// ─── Basic motions ─────────────────────────────────────────────────────

#[test]
fn h_moves_left() {
    let mut e = editor_with("hello");
    e.jump_cursor(0, 3);
    run_keys(&mut e, "h");
    assert_eq!(e.cursor(), (0, 2));
}

#[test]
fn l_moves_right() {
    let mut e = editor_with("hello");
    run_keys(&mut e, "l");
    assert_eq!(e.cursor(), (0, 1));
}

#[test]
fn k_moves_up() {
    let mut e = editor_with("a\nb\nc");
    e.jump_cursor(2, 0);
    run_keys(&mut e, "k");
    assert_eq!(e.cursor(), (1, 0));
}

#[test]
fn zero_moves_to_line_start() {
    let mut e = editor_with("    hello");
    run_keys(&mut e, "$");
    run_keys(&mut e, "0");
    assert_eq!(e.cursor().1, 0);
}

#[test]
fn caret_moves_to_first_non_blank() {
    let mut e = editor_with("    hello");
    run_keys(&mut e, "0");
    run_keys(&mut e, "^");
    assert_eq!(e.cursor().1, 4);
}

#[test]
fn dollar_moves_to_last_char() {
    let mut e = editor_with("hello");
    run_keys(&mut e, "$");
    assert_eq!(e.cursor().1, 4);
}

#[test]
fn dollar_on_empty_line_stays_at_col_zero() {
    let mut e = editor_with("");
    run_keys(&mut e, "$");
    assert_eq!(e.cursor().1, 0);
}

#[test]
fn w_jumps_to_next_word() {
    let mut e = editor_with("foo bar baz");
    run_keys(&mut e, "w");
    assert_eq!(e.cursor().1, 4);
}

#[test]
fn b_jumps_back_a_word() {
    let mut e = editor_with("foo bar");
    e.jump_cursor(0, 6);
    run_keys(&mut e, "b");
    assert_eq!(e.cursor().1, 4);
}

#[test]
fn e_jumps_to_word_end() {
    let mut e = editor_with("foo bar");
    run_keys(&mut e, "e");
    assert_eq!(e.cursor().1, 2);
}

// ─── WORD motions (W/B/E) ─────────────────────────────────────────────

#[test]
fn big_w_skips_hyphens() {
    // `w` stops at `-`; `W` treats the whole `foo-bar` as one WORD.
    let mut e = editor_with("foo-bar baz");
    run_keys(&mut e, "W");
    assert_eq!(e.cursor().1, 8);
}

#[test]
fn big_w_crosses_lines() {
    let mut e = editor_with("foo-bar\nbaz-qux");
    run_keys(&mut e, "W");
    assert_eq!(e.cursor(), (1, 0));
}

#[test]
fn big_b_skips_hyphens() {
    let mut e = editor_with("foo-bar baz");
    e.jump_cursor(0, 9);
    run_keys(&mut e, "B");
    assert_eq!(e.cursor().1, 8);
    run_keys(&mut e, "B");
    assert_eq!(e.cursor().1, 0);
}

#[test]
fn big_e_jumps_to_big_word_end() {
    let mut e = editor_with("foo-bar baz");
    run_keys(&mut e, "E");
    assert_eq!(e.cursor().1, 6);
    run_keys(&mut e, "E");
    assert_eq!(e.cursor().1, 10);
}

#[test]
fn dw_with_big_word_variant() {
    // `dW` uses the WORD motion, so `foo-bar` deletes as a unit.
    let mut e = editor_with("foo-bar baz");
    run_keys(&mut e, "dW");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "baz");
}

// ─── Sticky column across vertical motion ────────────────────────────

#[test]
fn j_through_empty_line_preserves_column() {
    let mut e = editor_with("hello world\n\nanother line");
    // Park cursor at col 6 on row 0.
    run_keys(&mut e, "llllll");
    assert_eq!(e.cursor(), (0, 6));
    // j into the empty line — cursor clamps to (1, 0) visually, but
    // sticky col stays at 6.
    run_keys(&mut e, "j");
    assert_eq!(e.cursor(), (1, 0));
    // j onto a longer row — sticky col restores us to col 6.
    run_keys(&mut e, "j");
    assert_eq!(e.cursor(), (2, 6));
}

#[test]
fn j_through_shorter_line_preserves_column() {
    let mut e = editor_with("hello world\nhi\nanother line");
    run_keys(&mut e, "lllllll"); // col 7
    run_keys(&mut e, "j"); // short line — clamps to col 1
    assert_eq!(e.cursor(), (1, 1));
    run_keys(&mut e, "j");
    assert_eq!(e.cursor(), (2, 7));
}

#[test]
fn esc_from_insert_sticky_matches_visible_cursor() {
    // Cursor at col 12, I (moves to col 4), type "X" (col 5), Esc
    // backs to col 4 — sticky must mirror that visible col so j
    // lands at col 4 of the next row, not col 5 or col 12.
    let mut e = editor_with("    this is a line\n    another one of a similar size");
    e.jump_cursor(0, 12);
    run_keys(&mut e, "I");
    assert_eq!(e.cursor(), (0, 4));
    run_keys(&mut e, "X<Esc>");
    assert_eq!(e.cursor(), (0, 4));
    run_keys(&mut e, "j");
    assert_eq!(e.cursor(), (1, 4));
}

#[test]
fn esc_from_insert_sticky_tracks_inserted_chars() {
    let mut e = editor_with("xxxxxxx\nyyyyyyy");
    run_keys(&mut e, "i");
    run_keys(&mut e, "abc<Esc>");
    assert_eq!(e.cursor(), (0, 2));
    run_keys(&mut e, "j");
    assert_eq!(e.cursor(), (1, 2));
}

#[test]
fn esc_from_insert_sticky_tracks_arrow_nav() {
    let mut e = editor_with("xxxxxx\nyyyyyy");
    run_keys(&mut e, "i");
    run_keys(&mut e, "abc");
    for _ in 0..2 {
        hjkl_vim_tui::handle_key(&mut e, &KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
    }
    run_keys(&mut e, "<Esc>");
    assert_eq!(e.cursor(), (0, 0));
    run_keys(&mut e, "j");
    assert_eq!(e.cursor(), (1, 0));
}

#[test]
fn esc_from_insert_at_col_14_followed_by_j() {
    // User-reported regression: cursor at col 14, i, type "test "
    // (5 chars → col 19), Esc → col 18. j must land at col 18.
    let line = "x".repeat(30);
    let buf = format!("{line}\n{line}");
    let mut e = editor_with(&buf);
    e.jump_cursor(0, 14);
    run_keys(&mut e, "i");
    for c in "test ".chars() {
        hjkl_vim_tui::handle_key(&mut e, &KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
    }
    run_keys(&mut e, "<Esc>");
    assert_eq!(e.cursor(), (0, 18));
    run_keys(&mut e, "j");
    assert_eq!(e.cursor(), (1, 18));
}

#[test]
fn linewise_paste_resets_sticky_column() {
    // yy then p lands the cursor on the first non-blank of the
    // pasted line; the next j must not drag back to the old
    // sticky column.
    let mut e = editor_with("    hello\naaaaaaaa\nbye");
    run_keys(&mut e, "llllll"); // col 6, sticky = 6
    run_keys(&mut e, "yy");
    run_keys(&mut e, "j"); // into row 1 col 6
    run_keys(&mut e, "p"); // paste below row 1 — cursor on "    hello"
    // Cursor should be at (2, 4) — first non-blank of the pasted line.
    assert_eq!(e.cursor(), (2, 4));
    // j should then preserve col 4, not jump back to 6.
    run_keys(&mut e, "j");
    assert_eq!(e.cursor(), (3, 2));
}

#[test]
fn horizontal_motion_resyncs_sticky_column() {
    // Starting col 6 on row 0, go back to col 3, then down through
    // an empty row. The sticky col should be 3 (from the last `h`
    // sequence), not 6.
    let mut e = editor_with("hello world\n\nanother line");
    run_keys(&mut e, "llllll"); // col 6
    run_keys(&mut e, "hhh"); // col 3
    run_keys(&mut e, "jj");
    assert_eq!(e.cursor(), (2, 3));
}

#[test]
fn ge_jumps_to_previous_word_end() {
    let mut e = editor_with("foo bar baz");
    e.jump_cursor(0, 5);
    run_keys(&mut e, "ge");
    assert_eq!(e.cursor(), (0, 2));
}

#[test]
fn ge_respects_word_class() {
    // Small-word `ge` treats `-` as its own word, so from mid-"bar"
    // it lands on the `-` rather than end of "foo".
    let mut e = editor_with("foo-bar baz");
    e.jump_cursor(0, 5);
    run_keys(&mut e, "ge");
    assert_eq!(e.cursor(), (0, 3));
}

#[test]
fn big_ge_treats_hyphens_as_part_of_word() {
    // `gE` uses WORD (whitespace-delimited) semantics so it skips
    // over the `-` and lands on the end of "foo-bar".
    let mut e = editor_with("foo-bar baz");
    e.jump_cursor(0, 10);
    run_keys(&mut e, "gE");
    assert_eq!(e.cursor(), (0, 6));
}

#[test]
fn ge_crosses_line_boundary() {
    let mut e = editor_with("foo\nbar");
    e.jump_cursor(1, 0);
    run_keys(&mut e, "ge");
    assert_eq!(e.cursor(), (0, 2));
}

#[test]
fn buffer_cursor_mirrors_textarea_after_horizontal_motion() {
    let mut e = editor_with("hello world");
    run_keys(&mut e, "lll");
    let (row, col) = e.cursor();
    assert_eq!(e.buffer().cursor().row, row);
    assert_eq!(e.buffer().cursor().col, col);
}

#[test]
fn buffer_cursor_mirrors_textarea_after_vertical_motion() {
    let mut e = editor_with("aaaa\nbbbb\ncccc");
    run_keys(&mut e, "jj");
    let (row, col) = e.cursor();
    assert_eq!(e.buffer().cursor().row, row);
    assert_eq!(e.buffer().cursor().col, col);
}

#[test]
fn buffer_cursor_mirrors_textarea_after_word_motion() {
    let mut e = editor_with("foo bar baz");
    run_keys(&mut e, "ww");
    let (row, col) = e.cursor();
    assert_eq!(e.buffer().cursor().row, row);
    assert_eq!(e.buffer().cursor().col, col);
}

#[test]
fn buffer_cursor_mirrors_textarea_after_jump_motion() {
    let mut e = editor_with("a\nb\nc\nd\ne");
    run_keys(&mut e, "G");
    let (row, col) = e.cursor();
    assert_eq!(e.buffer().cursor().row, row);
    assert_eq!(e.buffer().cursor().col, col);
}

#[test]
fn editor_sticky_col_tracks_horizontal_motion() {
    let mut e = editor_with("longline\nhi\nlongline");
    // `fl` from col 0 lands on the next `l` past the cursor —
    // "longline" → second `l` is at col 4. Horizontal motion
    // should refresh sticky to that column so the next `j`
    // picks it up across the short row.
    run_keys(&mut e, "fl");
    let landed = e.cursor().1;
    assert!(landed > 0, "fl should have moved");
    run_keys(&mut e, "j");
    // Editor is the single owner of sticky_col (0.0.28). The
    // sticky value was set from the post-`fl` column.
    assert_eq!(e.sticky_col(), Some(landed));
}

#[test]
fn iskeyword_default_treats_alnum_underscore_as_word() {
    let mut e = editor_with("foo_bar baz");
    // `*` searches for the word at the cursor — picks up everything
    // matching iskeyword. With default spec, `foo_bar` is one word,
    // so the search pattern should bound that whole token.
    e.jump_cursor(0, 0);
    run_keys(&mut e, "*");
    let p = e
        .search_state()
        .pattern
        .as_ref()
        .unwrap()
        .as_str()
        .to_string();
    assert!(p.contains("foo_bar"), "default iskeyword: {p}");
}

#[test]
fn w_motion_respects_custom_iskeyword() {
    // `foo-bar baz`. With the default spec, `-` is NOT a word char,
    // so `foo` / `-` / `bar` / ` ` / `baz` are 5 transitions and a
    // single `w` from col 0 lands on `-` (col 3).
    let mut e = editor_with("foo-bar baz");
    run_keys(&mut e, "w");
    assert_eq!(e.cursor().1, 3, "default iskeyword: {:?}", e.cursor());
    // Re-set with `-` (45) treated as a word char. Now `foo-bar` is
    // one token; `w` from col 0 should jump to `baz` (col 8).
    let mut e2 = editor_with("foo-bar baz");
    e2.set_iskeyword("@,_,45");
    run_keys(&mut e2, "w");
    assert_eq!(e2.cursor().1, 8, "dash-as-word: {:?}", e2.cursor());
}

#[test]
fn iskeyword_with_dash_treats_dash_as_word_char() {
    let mut e = editor_with("foo-bar baz");
    e.settings_mut().iskeyword = "@,_,45".to_string();
    e.jump_cursor(0, 0);
    run_keys(&mut e, "*");
    let p = e
        .search_state()
        .pattern
        .as_ref()
        .unwrap()
        .as_str()
        .to_string();
    assert!(p.contains("foo-bar"), "dash-as-word: {p}");
}

#[test]
fn g_underscore_jumps_to_last_non_blank() {
    let mut e = editor_with("hello world   ");
    run_keys(&mut e, "g_");
    // Last non-blank is 'd' at col 10.
    assert_eq!(e.cursor().1, 10);
}

#[test]
fn gj_and_gk_alias_j_and_k() {
    let mut e = editor_with("a\nb\nc");
    run_keys(&mut e, "gj");
    assert_eq!(e.cursor().0, 1);
    run_keys(&mut e, "gk");
    assert_eq!(e.cursor().0, 0);
}

#[test]
fn paragraph_motions_walk_blank_lines() {
    let mut e = editor_with("first\nblock\n\nsecond\nblock\n\nthird");
    run_keys(&mut e, "}");
    assert_eq!(e.cursor().0, 2);
    run_keys(&mut e, "}");
    assert_eq!(e.cursor().0, 5);
    run_keys(&mut e, "{");
    assert_eq!(e.cursor().0, 2);
}

// Fix #2: G lands on last content row, not phantom trailing-empty row.
#[test]
fn g_motion_trailing_newline_lands_on_last_content_row() {
    let mut e = editor_with("foo\nbar\nbaz\n");
    e.jump_cursor(0, 0);
    run_keys(&mut e, "G");
    // buffer is stored as ["foo","bar","baz",""] — G must land on row 2 ("baz").
    assert_eq!(
        e.cursor().0,
        2,
        "G should land on row 2 (baz), not row 3 (phantom empty)"
    );
}

/// Bug 2: `100G` on a buffer with a trailing newline should clamp to the
/// last content row, not land on the phantom empty row after the `\n`.
#[test]
fn count_100g_clamps_to_last_content_row() {
    // "foo\nbar\nbaz\n" has 4 rows in the buffer (row 3 is the phantom
    // empty row after the trailing \n). `100G` should land on row 2.
    let mut e = editor_with("foo\nbar\nbaz\n");
    e.jump_cursor(0, 0);
    run_keys(&mut e, "100G");
    assert_eq!(
        e.cursor(),
        (2, 0),
        "100G on trailing-newline buffer must clamp to row 2 (last content row)"
    );
}

// ── sticky_col (curswant) invariant tests ─────────────────────────────────────

/// `gg` to a line with leading indent, then `j` — cursor should aim for the
/// first-non-blank col of the destination, not col 0.
#[test]
fn gg_then_j_preserves_first_non_blank_col() {
    // Row 0: "hello" (col 0 is 'h')
    // Row 1: "    world" (first-non-blank at col 4)
    // Row 2: "    end"   (first-non-blank at col 4)
    let mut e = editor_with("hello\n    world\n    end\n");
    // Start deep in the buffer so gg actually moves.
    e.jump_cursor(2, 0);
    // gg → row 0, first-non-blank = col 0; sticky_col must be set to 0.
    run_keys(&mut e, "gg");
    assert_eq!(e.cursor().0, 0, "gg must land on row 0");
    // j → row 1; sticky_col=0 so cursor should be at col 0 (clamped to 0
    // since "    world" has content from col 0 onward and want=0 is valid).
    run_keys(&mut e, "j");
    let (row, col) = e.cursor();
    assert_eq!(row, 1, "j after gg must move to row 1");
    // sticky_col was reset by gg to the first-non-blank col (0 for "hello"),
    // so j lands at col 0 on row 1.
    assert_eq!(
        col, 0,
        "j after gg must aim for col 0 (first-non-blank of row 0)"
    );
}

/// `G` to the last line, then `k` — cursor should aim for the column where
/// `G` landed (first-non-blank of last row), not a stale column.
#[test]
fn g_cap_then_k_preserves_landed_col() {
    // Row 0: "hello world" (11 chars)
    // Row 1: "short"       (5 chars)
    // Row 2: "    end"     (first-non-blank col 4)
    let mut e = editor_with("hello world\nshort\n    end\n");
    // Cursor at (0, 10) — far right of row 0.
    e.jump_cursor(0, 10);
    // G → row 2, first-non-blank = col 4; jump_cursor resets sticky_col.
    run_keys(&mut e, "G");
    let (row_g, col_g) = e.cursor();
    assert_eq!(row_g, 2, "G must land on last row");
    // k → row 1; sticky_col was set to col_g by G's jump_cursor call, so
    // k should aim for col_g (clamped to len("short")-1 = 4).
    run_keys(&mut e, "k");
    let (row_k, col_k) = e.cursor();
    assert_eq!(row_k, 1, "k after G must move to row 1");
    let expected = col_g.min(4); // "short" has 5 chars, max col = 4
    assert_eq!(
        col_k, expected,
        "k after G must aim for col {col_g} (clamped to {expected} on 'short'); \
         got col {col_k} — sticky_col may be stale"
    );
}

/// `jump_cursor(2, 5)` then `j` — cursor should land at (3, 5) or clamped.
#[test]
fn jump_cursor_then_j_preserves_jumped_col() {
    // Row 0: "hello"      (5 chars, max col 4)
    // Row 1: "world test" (10 chars, max col 9)
    // Row 2: "abcdefgh"   (8 chars, max col 7)
    // Row 3: "0123456789" (10 chars, max col 9)
    let mut e = editor_with("hello\nworld test\nabcdefgh\n0123456789\n");
    // Use the engine API directly to set cursor + sticky_col.
    e.jump_cursor(2, 5);
    assert_eq!(e.cursor(), (2, 5), "jump_cursor must land at (2,5)");
    assert_eq!(
        e.sticky_col(),
        Some(5),
        "jump_cursor must set sticky_col to 5"
    );
    // j → row 3; sticky_col=5, "0123456789" has 10 chars so target = 5.
    run_keys(&mut e, "j");
    let (row, col) = e.cursor();
    assert_eq!(row, 3, "j must move to row 3");
    assert_eq!(col, 5, "j must aim for col 5 set by jump_cursor; got {col}");
}

/// Core curswant invariant: cursor at col 10, `j` through a 3-char line
/// (clamps to col 2), `j` again to a 12-char line — must land col 10, NOT
/// col 2. Validates that `apply_sticky_col` in vim.rs preserves the
/// un-clamped `want` and that the raw `buf_set_cursor_rc` call there does
/// NOT reset `sticky_col`.
#[test]
fn j_through_short_line_preserves_want() {
    // Row 0: "0123456789X" (11 chars, max col 10)
    // Row 1: "abc"         (3 chars, max col 2)  — short line
    // Row 2: "0123456789AB" (12 chars, max col 11) — long line
    let mut e = editor_with("0123456789X\nabc\n0123456789AB\n");
    // Park at (0, 10).
    e.jump_cursor(0, 10);
    assert_eq!(e.cursor(), (0, 10));
    // j → row 1 (short line, clamps to col 2); sticky_col must STAY 10.
    run_keys(&mut e, "j");
    let (row1, col1) = e.cursor();
    assert_eq!(row1, 1, "j must reach row 1");
    assert_eq!(col1, 2, "j on short line must clamp to col 2");
    assert_eq!(
        e.sticky_col(),
        Some(10),
        "sticky_col must remain 10 after clamping through short line"
    );
    // j → row 2 (long line); sticky_col=10 so cursor must land at col 10.
    run_keys(&mut e, "j");
    let (row2, col2) = e.cursor();
    assert_eq!(row2, 2, "j must reach row 2");
    assert_eq!(
        col2, 10,
        "j on long line must restore to col 10 (curswant); got col {col2} — \
         apply_sticky_col may have reset sticky_col with jump_cursor"
    );
}

#[test]
fn j_through_empty_line_preserves_want() {
    // Row 0: "0123456789X" (11 chars, max col 10)
    // Row 1: ""            (empty)
    // Row 2: "0123456789AB" (12 chars, max col 11)
    let mut e = editor_with("0123456789X\n\n0123456789AB\n");
    // Park at (0, 10).
    e.jump_cursor(0, 10);
    assert_eq!(e.cursor(), (0, 10));
    // j → row 1 (empty line, clamps to col 0); sticky_col must STAY 10.
    run_keys(&mut e, "j");
    let (row1, col1) = e.cursor();
    assert_eq!(row1, 1, "j must reach row 1");
    assert_eq!(col1, 0, "j on empty line must clamp to col 0");
    assert_eq!(
        e.sticky_col(),
        Some(10),
        "sticky_col must remain 10 after clamping through empty line"
    );
    // j → row 2 (long line); sticky_col=10 so cursor must land at col 10.
    run_keys(&mut e, "j");
    let (row2, col2) = e.cursor();
    assert_eq!(row2, 2, "j must reach row 2");
    assert_eq!(
        col2, 10,
        "j on long line must restore to col 10 (curswant); got col {col2}"
    );
}

#[test]
fn j_through_multiple_empty_lines_preserves_want() {
    // Row 0: "0123456789X" (11 chars, max col 10)
    // Rows 1-3: empty
    // Row 4: "0123456789AB" (12 chars, max col 11)
    let mut e = editor_with("0123456789X\n\n\n\n0123456789AB\n");
    // Park at (0, 10).
    e.jump_cursor(0, 10);
    assert_eq!(e.cursor(), (0, 10));
    // j j j → row 3 (last empty row); sticky_col must STAY 10.
    run_keys(&mut e, "jjj");
    let (row3, col3) = e.cursor();
    assert_eq!(row3, 3, "jjj must reach row 3");
    assert_eq!(col3, 0, "jjj on empty line must clamp to col 0");
    assert_eq!(
        e.sticky_col(),
        Some(10),
        "sticky_col must remain 10 after clamping through multiple empty lines"
    );
    // j → row 4 (long line); sticky_col=10 so cursor must land at col 10.
    run_keys(&mut e, "j");
    let (row4, col4) = e.cursor();
    assert_eq!(row4, 4, "j must reach row 4");
    assert_eq!(
        col4, 10,
        "j on long line must restore to col 10 (curswant); got col {col4}"
    );
}

#[test]
fn k_through_empty_line_preserves_want() {
    // Row 0: "0123456789X" (11 chars, max col 10)
    // Row 1: ""            (empty)
    // Row 2: "0123456789AB" (12 chars, max col 11)
    let mut e = editor_with("0123456789X\n\n0123456789AB\n");
    // Park at (2, 10).
    e.jump_cursor(2, 10);
    assert_eq!(e.cursor(), (2, 10));
    // k → row 1 (empty line, clamps to col 0); sticky_col must STAY 10.
    run_keys(&mut e, "k");
    let (row1, col1) = e.cursor();
    assert_eq!(row1, 1, "k must reach row 1");
    assert_eq!(col1, 0, "k on empty line must clamp to col 0");
    assert_eq!(
        e.sticky_col(),
        Some(10),
        "sticky_col must remain 10 after clamping through empty line going up"
    );
    // k → row 0 (long line); sticky_col=10 so cursor must land at col 10.
    run_keys(&mut e, "k");
    let (row0, col0) = e.cursor();
    assert_eq!(row0, 0, "k must reach row 0");
    assert_eq!(
        col0, 10,
        "k on long line must restore to col 10 (curswant); got col {col0}"
    );
}

#[test]
fn gj_through_empty_line_preserves_want_in_wrap_mode() {
    // In wrap mode with a narrow viewport, gj/gk should preserve sticky_col
    // across visual lines, including empty doc lines.
    // Row 0: "0123456789X"  (11 chars, wraps at width 8: "01234567" + "89X")
    // Row 1: ""             (empty doc line → one empty visual line)
    // Row 2: "0123456789AB" (12 chars, wraps at width 8: "01234567" + "89AB")
    let mut e = editor_with_wrap_lines(&["0123456789X", "", "0123456789AB"], 20, 8);
    // Park at (0, 10) — col 10 on "0123456789X".
    e.jump_cursor(0, 10);
    assert_eq!(e.cursor(), (0, 10));
    // gj moves one visual line down within doc row 0 (from seg 1 "89X" to row 1 empty).
    // After crossing into the empty row, sticky_col must remain 10.
    run_keys(&mut e, "gj");
    let (row1, _col1) = e.cursor();
    assert_eq!(row1, 1, "gj must reach doc row 1 (empty)");
    assert_eq!(
        e.sticky_col(),
        Some(10),
        "sticky_col must remain 10 after gj through empty line in wrap mode"
    );
    // gj from empty row → doc row 2; sticky_col=10 so col 10 restored.
    run_keys(&mut e, "gj");
    let (row2, col2) = e.cursor();
    assert_eq!(row2, 2, "gj must reach doc row 2");
    assert_eq!(
        col2, 10,
        "gj must restore col 10 on long line; got col {col2}"
    );
}

// ─── Issue #31: new motions [[, ]], [], ][, +/<CR>, -, _ ─────────────────

// ── + / <CR> (FirstNonBlankNextLine) ─────────────────────────────────────

#[test]
fn plus_moves_to_first_non_blank_next_line() {
    let mut e = editor_with("foo\n    bar\nbaz");
    // cursor at (0,0); `+` → row 1, first non-blank col 4.
    run_keys(&mut e, "+");
    assert_eq!(e.cursor(), (1, 4));
}

#[test]
fn cr_moves_to_first_non_blank_next_line() {
    let mut e = editor_with("foo\n    bar\nbaz");
    run_keys(&mut e, "<CR>");
    assert_eq!(e.cursor(), (1, 4));
}

#[test]
fn plus_count_moves_multiple_lines() {
    let mut e = editor_with("a\nb\n  c\nd");
    // 3+ from row 0 → row 3, first non-blank.
    run_keys(&mut e, "3+");
    assert_eq!(e.cursor(), (3, 0));
}

#[test]
fn plus_at_last_line_stays() {
    // At the last line `+` should not panic; stays on last line.
    let mut e = editor_with("foo\nbar");
    // Move to last row first.
    run_keys(&mut e, "G");
    let pre = e.cursor().0;
    run_keys(&mut e, "+");
    assert_eq!(e.cursor().0, pre, "should not move past last line");
}

#[test]
fn d_plus_deletes_linewise() {
    // `d+` from row 0 should delete rows 0 and 1 (linewise).
    let mut e = editor_with("one\ntwo\nthree");
    run_keys(&mut e, "d+");
    // Rows 0 and 1 deleted; cursor on "three".
    assert!(e.content().starts_with("three"));
}

// ── - (FirstNonBlankPrevLine) ─────────────────────────────────────────────

#[test]
fn minus_moves_to_first_non_blank_prev_line() {
    let mut e = editor_with("  hello\nworld\nfoo");
    // Jump to row 2, then `-`.
    run_keys(&mut e, "G");
    run_keys(&mut e, "-");
    assert_eq!(e.cursor(), (1, 0)); // "world" first non-blank = 0
}

#[test]
fn minus_count_moves_multiple_lines_back() {
    let mut e = editor_with("  a\nb\nc\n  d");
    run_keys(&mut e, "G");
    run_keys(&mut e, "3-");
    // 3 lines up from row 3 → row 0, first non-blank col 2.
    assert_eq!(e.cursor(), (0, 2));
}

#[test]
fn minus_at_first_line_stays() {
    let mut e = editor_with("  foo\nbar");
    // cursor already at row 0.
    run_keys(&mut e, "-");
    assert_eq!(e.cursor().0, 0, "should not go above first line");
}

#[test]
fn d_minus_deletes_linewise() {
    let mut e = editor_with("one\ntwo\nthree");
    // Jump to row 1 then `d-` should delete rows 0–1 linewise.
    run_keys(&mut e, "j");
    run_keys(&mut e, "d-");
    assert!(e.content().starts_with("three"));
}

// ── _ (FirstNonBlankLine) ─────────────────────────────────────────────────

#[test]
fn underscore_lands_on_first_non_blank_of_current_line() {
    let mut e = editor_with("    hello\nworld");
    // count=1: stay on current line, first non-blank.
    run_keys(&mut e, "_");
    assert_eq!(e.cursor(), (0, 4));
}

#[test]
fn underscore_count_moves_count_minus_1_lines_down() {
    let mut e = editor_with("a\n  b\nc\n  d");
    // 3_ from row 0: count-1=2 lines down → row 2 first non-blank.
    run_keys(&mut e, "3_");
    assert_eq!(e.cursor(), (2, 0));
}

#[test]
fn d_underscore_deletes_current_line() {
    // `d_` (count=1) → linewise delete of current line.
    let mut e = editor_with("one\ntwo\nthree");
    run_keys(&mut e, "d_");
    assert!(!e.content().contains("one"));
    assert!(e.content().contains("two"));
}

#[test]
fn d_2_underscore_deletes_current_and_next() {
    // `d2_` → linewise delete from current row through count-1=1 lines down.
    let mut e = editor_with("one\ntwo\nthree");
    run_keys(&mut e, "d2_");
    assert!(!e.content().contains("one"));
    assert!(!e.content().contains("two"));
    assert!(e.content().contains("three"));
}

// ── [[ and ]] (SectionBackward / SectionForward) ─────────────────────────

const SECTION_BUF: &str = "preamble\n{\nfoo\n}\nbar\n{\nbaz\n}\nepilogue";

#[test]
fn double_bracket_open_backward_finds_brace_at_col0() {
    // Start at last row, `[[` should jump to the second `{` (row 5).
    let mut e = editor_with(SECTION_BUF);
    run_keys(&mut e, "G");
    run_keys(&mut e, "[[");
    assert_eq!(e.cursor().0, 5);
}

#[test]
fn double_bracket_open_backward_count_finds_nth_brace() {
    // `2[[` from last row should jump to row 1 (first `{`).
    let mut e = editor_with(SECTION_BUF);
    run_keys(&mut e, "G");
    run_keys(&mut e, "2[[");
    assert_eq!(e.cursor().0, 1);
}

#[test]
fn double_bracket_open_backward_at_top_clamps() {
    // `[[` on row 0 (no `{` above) should not panic; stays at row 0.
    let mut e = editor_with(SECTION_BUF);
    run_keys(&mut e, "[[");
    assert_eq!(e.cursor().0, 0);
}

#[test]
fn double_bracket_close_forward_finds_brace_at_col0() {
    // From row 0, `]]` should jump to row 1 (first `{`).
    let mut e = editor_with(SECTION_BUF);
    run_keys(&mut e, "]]");
    assert_eq!(e.cursor().0, 1);
}

#[test]
fn double_bracket_close_forward_count_finds_nth_brace() {
    // `2]]` from row 0 should jump to row 5 (second `{`).
    let mut e = editor_with(SECTION_BUF);
    run_keys(&mut e, "2]]");
    assert_eq!(e.cursor().0, 5);
}

#[test]
fn double_bracket_close_forward_at_bottom_clamps() {
    // `]]` on last row (no more `{` below) should not panic.
    let mut e = editor_with(SECTION_BUF);
    run_keys(&mut e, "G");
    let row_before = e.cursor().0;
    run_keys(&mut e, "]]");
    assert_eq!(e.cursor().0, row_before);
}

#[test]
fn d_double_bracket_open_deletes_range() {
    // `d[[` from row 5 should delete to the nearest `{` at col 0 (charwise exclusive).
    let mut e = editor_with(SECTION_BUF);
    // Jump to row 5 (second `{`).
    run_keys(&mut e, "G");
    run_keys(&mut e, "[["); // row 5
    // d[[ from row 5 → nearest { backward is row 1; charwise exclusive.
    run_keys(&mut e, "d[[");
    // Buffer between rows 1..5 is deleted; row 1 `{` itself stays (exclusive).
    assert!(e.content().contains('{'), "opening brace should remain");
}

// ── [] and ][ (SectionEndBackward / SectionEndForward) ────────────────────

const SECTION_BUF2: &str = "a\n{\nfoo\n}\nb\n{\nbar\n}\nc";

#[test]
fn bracket_close_open_backward_finds_brace_at_col0() {
    // `[]` from last row: backward to `}` at col 0 → row 7.
    let mut e = editor_with(SECTION_BUF2);
    run_keys(&mut e, "G");
    run_keys(&mut e, "[]");
    assert_eq!(e.cursor().0, 7);
}

#[test]
fn bracket_close_open_backward_count() {
    // `2[]` from last row: two `}` backward → row 3.
    let mut e = editor_with(SECTION_BUF2);
    run_keys(&mut e, "G");
    run_keys(&mut e, "2[]");
    assert_eq!(e.cursor().0, 3);
}

#[test]
fn bracket_close_open_backward_at_top_clamps() {
    // `[]` from row 0: no `}` above → stays at row 0.
    let mut e = editor_with(SECTION_BUF2);
    run_keys(&mut e, "[]");
    assert_eq!(e.cursor().0, 0);
}

#[test]
fn bracket_open_close_forward_finds_brace_at_col0() {
    // `][` from row 0: forward to `}` at col 0 → row 3.
    let mut e = editor_with(SECTION_BUF2);
    run_keys(&mut e, "][");
    assert_eq!(e.cursor().0, 3);
}

#[test]
fn bracket_open_close_forward_count() {
    // `2][` from row 0: two `}` forward → row 7.
    let mut e = editor_with(SECTION_BUF2);
    run_keys(&mut e, "2][");
    assert_eq!(e.cursor().0, 7);
}

#[test]
fn bracket_open_close_forward_at_bottom_clamps() {
    // `][` from last row: no `}` below → stays at last row.
    let mut e = editor_with(SECTION_BUF2);
    run_keys(&mut e, "G");
    let row_before = e.cursor().0;
    run_keys(&mut e, "][");
    assert_eq!(e.cursor().0, row_before);
}
