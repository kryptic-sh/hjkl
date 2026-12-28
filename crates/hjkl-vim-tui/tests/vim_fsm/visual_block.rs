//! Visual, VisualLine, and VisualBlock (`<C-v>`) FSM tests.

use super::harness::*;

#[test]
fn visual_line_preserves_cursor_column() {
    // V should never drag the cursor off its natural column — the
    // highlight is painted as a post-render overlay instead.
    let mut e = editor_with("hello world\nanother one\nbye");
    run_keys(&mut e, "lllll"); // col 5
    run_keys(&mut e, "V");
    assert_eq!(e.vim_mode(), VimMode::VisualLine);
    assert_eq!(e.cursor(), (0, 5));
    run_keys(&mut e, "j");
    assert_eq!(e.cursor(), (1, 5));
}

#[test]
fn visual_line_yank_includes_trailing_newline() {
    let mut e = editor_with("aaa\nbbb\nccc");
    run_keys(&mut e, "Vjy");
    // Two lines yanked — must be `aaa\nbbb\n`, trailing newline preserved.
    assert_eq!(e.host_mut().read_clipboard().as_deref(), Some("aaa\nbbb\n"));
}

#[test]
fn visual_line_yank_last_line_trailing_newline() {
    let mut e = editor_with("aaa\nbbb\nccc");
    // Move to the last line and yank with V (final buffer line).
    run_keys(&mut e, "jj");
    run_keys(&mut e, "Vy");
    assert_eq!(e.host_mut().read_clipboard().as_deref(), Some("ccc\n"));
}

#[test]
fn visual_char_yank_preserves_raw_text() {
    let mut e = editor_with("hello world");
    run_keys(&mut e, "vllly");
    assert_eq!(e.host_mut().read_clipboard().as_deref(), Some("hell"));
}

#[test]
fn single_line_visual_line_selects_full_line_on_yank() {
    let mut e = editor_with("hello world\nbye");
    run_keys(&mut e, "V");
    // Yank the selection — should include the full line + trailing
    // newline (linewise yank convention).
    run_keys(&mut e, "y");
    assert_eq!(
        e.host_mut().read_clipboard().as_deref(),
        Some("hello world\n")
    );
}

#[test]
fn visual_line_extends_both_directions() {
    let mut e = editor_with("aaa\nbbb\nccc\nddd");
    run_keys(&mut e, "jjj"); // row 3, col 0
    run_keys(&mut e, "V");
    assert_eq!(e.cursor(), (3, 0));
    run_keys(&mut e, "k");
    // Cursor is free to sit on its natural column — no forced Jump.
    assert_eq!(e.cursor(), (2, 0));
    run_keys(&mut e, "k");
    assert_eq!(e.cursor(), (1, 0));
}

#[test]
fn visual_char_preserves_cursor_column() {
    let mut e = editor_with("hello world");
    run_keys(&mut e, "lllll"); // col 5
    run_keys(&mut e, "v");
    assert_eq!(e.cursor(), (0, 5));
    run_keys(&mut e, "ll");
    assert_eq!(e.cursor(), (0, 7));
}

#[test]
fn visual_char_highlight_bounds_order() {
    let mut e = editor_with("abcdef");
    run_keys(&mut e, "lll"); // col 3
    run_keys(&mut e, "v");
    run_keys(&mut e, "hh"); // col 1
    // Anchor (0, 3), cursor (0, 1). Bounds ordered: start=(0,1) end=(0,3).
    assert_eq!(e.char_highlight(), Some(((0, 1), (0, 3))));
}

#[test]
fn visual_line_highlight_bounds() {
    let mut e = editor_with("a\nb\nc");
    run_keys(&mut e, "V");
    assert_eq!(e.line_highlight(), Some((0, 0)));
    run_keys(&mut e, "j");
    assert_eq!(e.line_highlight(), Some((0, 1)));
    run_keys(&mut e, "j");
    assert_eq!(e.line_highlight(), Some((0, 2)));
}

// ─── Visual block ────────────────────────────────────────────────────

#[test]
fn ctrl_v_enters_visual_block() {
    let mut e = editor_with("aaa\nbbb\nccc");
    run_keys(&mut e, "<C-v>");
    assert_eq!(e.vim_mode(), VimMode::VisualBlock);
}

#[test]
fn visual_block_esc_returns_to_normal() {
    let mut e = editor_with("aaa\nbbb\nccc");
    run_keys(&mut e, "<C-v>");
    run_keys(&mut e, "<Esc>");
    assert_eq!(e.vim_mode(), VimMode::Normal);
}

#[test]
fn backtick_lt_jumps_to_visual_start_mark() {
    // `` `< `` jumps the cursor to the start of the last visual selection.
    // Regression: pre-0.5.7, handle_goto_mark didn't recognise `<` / `>`
    // as targets even though set_mark stored them correctly.
    let mut e = editor_with("foo bar baz\n");
    run_keys(&mut e, "v");
    run_keys(&mut e, "w"); // cursor advances to col 4
    run_keys(&mut e, "<Esc>"); // sets `<` = (0,0), `>` = (0,4)
    assert_eq!(e.cursor(), (0, 4));
    // `<lt>` is the helper's literal-`<` escape (see run_keys docstring).
    run_keys(&mut e, "`<lt>");
    assert_eq!(e.cursor(), (0, 0));
}

#[test]
fn backtick_gt_jumps_to_visual_end_mark() {
    let mut e = editor_with("foo bar baz\n");
    run_keys(&mut e, "v");
    run_keys(&mut e, "w"); // cursor at col 4
    run_keys(&mut e, "<Esc>");
    run_keys(&mut e, "0"); // cursor at col 0
    run_keys(&mut e, "`>");
    assert_eq!(e.cursor(), (0, 4));
}

#[test]
fn visual_exit_sets_lt_gt_marks() {
    // Vim sets `<` to the start and `>` to the end of the last visual
    // selection on every visual exit. Required for :'<,'> ex ranges.
    let mut e = editor_with("aaa\nbbb\nccc\nddd");
    // V<j><Esc> → selects rows 0..=1 in line-wise visual.
    run_keys(&mut e, "V");
    run_keys(&mut e, "j");
    run_keys(&mut e, "<Esc>");
    let lt = e.mark('<').expect("'<' mark must be set on visual exit");
    let gt = e.mark('>').expect("'>' mark must be set on visual exit");
    assert_eq!(lt.0, 0, "'< row should be the lower bound");
    assert_eq!(gt.0, 1, "'> row should be the upper bound");
}

#[test]
fn visual_exit_marks_use_lower_higher_order() {
    // Selecting upward (cursor < anchor) must still produce `<` = lower,
    // `>` = higher — vim's marks are position-ordered, not selection-
    // ordered.
    let mut e = editor_with("aaa\nbbb\nccc\nddd");
    run_keys(&mut e, "jjj"); // cursor at row 3
    run_keys(&mut e, "V");
    run_keys(&mut e, "k"); // anchor row 3, cursor row 2
    run_keys(&mut e, "<Esc>");
    let lt = e.mark('<').unwrap();
    let gt = e.mark('>').unwrap();
    assert_eq!(lt.0, 2);
    assert_eq!(gt.0, 3);
}

#[test]
fn visualline_exit_marks_snap_to_line_edges() {
    // VisualLine: `<` snaps to col 0, `>` snaps to last col of bot row.
    let mut e = editor_with("aaaaa\nbbbbb\ncc");
    run_keys(&mut e, "lll"); // cursor at row 0, col 3
    run_keys(&mut e, "V");
    run_keys(&mut e, "j"); // VisualLine over rows 0..=1
    run_keys(&mut e, "<Esc>");
    let lt = e.mark('<').unwrap();
    let gt = e.mark('>').unwrap();
    assert_eq!(lt, (0, 0), "'< should snap to (top_row, 0)");
    // Row 1 is "bbbbb" — last col is 4.
    assert_eq!(gt, (1, 4), "'> should snap to (bot_row, last_col)");
}

#[test]
fn visualblock_exit_marks_use_block_corners() {
    // VisualBlock with cursor moving left + down. Corners are not
    // tuple-ordered: top-left is (anchor_row, cursor_col), bottom-right
    // is (cursor_row, anchor_col). `<` must be top-left, `>` bottom-right.
    let mut e = editor_with("aaaaa\nbbbbb\nccccc");
    run_keys(&mut e, "llll"); // row 0, col 4
    run_keys(&mut e, "<C-v>");
    run_keys(&mut e, "j"); // row 1, col 4
    run_keys(&mut e, "hh"); // row 1, col 2
    run_keys(&mut e, "<Esc>");
    let lt = e.mark('<').unwrap();
    let gt = e.mark('>').unwrap();
    // anchor=(0,4), cursor=(1,2) → corners are (0,2) and (1,4).
    assert_eq!(lt, (0, 2), "'< should be top-left corner");
    assert_eq!(gt, (1, 4), "'> should be bottom-right corner");
}

#[test]
fn visual_block_delete_removes_column_range() {
    let mut e = editor_with("hello\nworld\nhappy");
    // Move off col 0 first so the block starts mid-row.
    run_keys(&mut e, "l");
    run_keys(&mut e, "<C-v>");
    run_keys(&mut e, "jj");
    run_keys(&mut e, "ll");
    run_keys(&mut e, "d");
    // Deletes cols 1-3 on every row — "ell" / "orl" / "app".
    assert_eq!(
        rope_to_lines_vec(&e.buffer().rope()),
        &["ho".to_string(), "wd".to_string(), "hy".to_string()]
    );
}

#[test]
fn visual_block_yank_joins_with_newlines() {
    let mut e = editor_with("hello\nworld\nhappy");
    run_keys(&mut e, "<C-v>");
    run_keys(&mut e, "jj");
    run_keys(&mut e, "ll");
    run_keys(&mut e, "y");
    assert_eq!(
        e.host_mut().read_clipboard().as_deref(),
        Some("hel\nwor\nhap")
    );
}

#[test]
fn visual_block_replace_fills_block() {
    let mut e = editor_with("hello\nworld\nhappy");
    run_keys(&mut e, "<C-v>");
    run_keys(&mut e, "jj");
    run_keys(&mut e, "ll");
    run_keys(&mut e, "rx");
    assert_eq!(
        rope_to_lines_vec(&e.buffer().rope()),
        &[
            "xxxlo".to_string(),
            "xxxld".to_string(),
            "xxxpy".to_string()
        ]
    );
}

#[test]
fn visual_block_insert_repeats_across_rows() {
    let mut e = editor_with("hello\nworld\nhappy");
    run_keys(&mut e, "<C-v>");
    run_keys(&mut e, "jj");
    run_keys(&mut e, "I");
    run_keys(&mut e, "# <Esc>");
    assert_eq!(
        rope_to_lines_vec(&e.buffer().rope()),
        &[
            "# hello".to_string(),
            "# world".to_string(),
            "# happy".to_string()
        ]
    );
}

#[test]
fn block_highlight_returns_none_outside_block_mode() {
    let mut e = editor_with("abc");
    assert!(e.block_highlight().is_none());
    run_keys(&mut e, "v");
    assert!(e.block_highlight().is_none());
    run_keys(&mut e, "<Esc>V");
    assert!(e.block_highlight().is_none());
}

#[test]
fn block_highlight_bounds_track_anchor_and_cursor() {
    let mut e = editor_with("aaaa\nbbbb\ncccc");
    run_keys(&mut e, "ll"); // cursor (0, 2)
    run_keys(&mut e, "<C-v>");
    run_keys(&mut e, "jh"); // cursor (1, 1)
    // anchor = (0, 2), cursor = (1, 1) → top=0 bot=1 left=1 right=2.
    assert_eq!(e.block_highlight(), Some((0, 1, 1, 2)));
}

#[test]
fn visual_block_delete_handles_short_lines() {
    // Middle row is shorter than the block's right column.
    let mut e = editor_with("hello\nhi\nworld");
    run_keys(&mut e, "l"); // col 1
    run_keys(&mut e, "<C-v>");
    run_keys(&mut e, "jjll"); // cursor (2, 3)
    run_keys(&mut e, "d");
    // Row 0: delete cols 1-3 ("ell") → "ho".
    // Row 1: only 2 chars ("hi"); block starts at col 1, so just "i"
    //        gets removed → "h".
    // Row 2: delete cols 1-3 ("orl") → "wd".
    assert_eq!(
        rope_to_lines_vec(&e.buffer().rope()),
        &["ho".to_string(), "h".to_string(), "wd".to_string()]
    );
}

#[test]
fn visual_block_yank_pads_short_lines_with_empties() {
    let mut e = editor_with("hello\nhi\nworld");
    run_keys(&mut e, "l");
    run_keys(&mut e, "<C-v>");
    run_keys(&mut e, "jjll");
    run_keys(&mut e, "y");
    // Row 0 chars 1-3 = "ell"; row 1 chars 1- (only "i"); row 2 "orl".
    assert_eq!(
        e.host_mut().read_clipboard().as_deref(),
        Some("ell\ni\norl")
    );
}

#[test]
fn visual_block_replace_skips_past_eol() {
    // Block extends past the end of every row in column range;
    // replace should leave lines shorter than `left` untouched.
    let mut e = editor_with("ab\ncd\nef");
    // Put cursor at col 1 (last char), extend block 5 columns right.
    run_keys(&mut e, "l");
    run_keys(&mut e, "<C-v>");
    run_keys(&mut e, "jjllllll");
    run_keys(&mut e, "rX");
    // Every row had only col 0..=1; block covers col 1..=7 → only
    // col 1 is in range on each row, so just that cell changes.
    assert_eq!(
        rope_to_lines_vec(&e.buffer().rope()),
        &["aX".to_string(), "cX".to_string(), "eX".to_string()]
    );
}

#[test]
fn visual_block_with_empty_line_in_middle() {
    let mut e = editor_with("abcd\n\nefgh");
    run_keys(&mut e, "<C-v>");
    run_keys(&mut e, "jjll"); // cursor (2, 2)
    run_keys(&mut e, "d");
    // Row 0 cols 0-2 removed → "d". Row 1 empty → untouched.
    // Row 2 cols 0-2 removed → "h".
    assert_eq!(
        rope_to_lines_vec(&e.buffer().rope()),
        &["d".to_string(), "".to_string(), "h".to_string()]
    );
}

#[test]
fn block_insert_skips_empty_lines_shorter_than_block_column() {
    // Regression (audit-r2 Fix 2): vim `v_b_I` (`:h v_b_I`) SKIPS rows that
    // don't reach the block's left column — it never pads them (padding
    // is `A`-only). Middle line is empty; block `I` at column 3 must leave
    // it untouched. Verified against `nvim --headless`, which leaves the
    // blank line exactly as-is.
    let mut e = editor_with("this is a line\n\nthis is a line");
    e.jump_cursor(0, 3);
    run_keys(&mut e, "<C-v>");
    run_keys(&mut e, "jj");
    run_keys(&mut e, "I");
    run_keys(&mut e, "XX<Esc>");
    assert_eq!(
        rope_to_lines_vec(&e.buffer().rope()),
        &[
            "thiXXs is a line".to_string(),
            "".to_string(),
            "thiXXs is a line".to_string()
        ]
    );
}

#[test]
fn block_insert_skips_short_lines_shorter_than_block_column() {
    // Regression (audit-r2 Fix 2): same as above but with a non-empty
    // short row. Verified against `nvim --headless`, which leaves "bb"
    // untouched (no padding, no insert).
    let mut e = editor_with("aaaaa\nbb\naaaaa");
    e.jump_cursor(0, 3);
    run_keys(&mut e, "<C-v>");
    run_keys(&mut e, "jj");
    run_keys(&mut e, "I");
    run_keys(&mut e, "Y<Esc>");
    // Row 1 "bb" is shorter than col 3 — skip it entirely.
    assert_eq!(
        rope_to_lines_vec(&e.buffer().rope()),
        &["aaaYaa".to_string(), "bb".to_string(), "aaaYaa".to_string()]
    );
}

#[test]
fn block_change_skips_short_lines_shorter_than_block_column() {
    // vim `v_b_c` (`:h v_b_c`) shares `I`'s skip-short-rows semantics, not
    // `A`'s pad semantics — verified against `nvim --headless`, which
    // leaves "x" completely untouched (no delete, no insert).
    let mut e = editor_with("aaaa\nx\nbbbb");
    e.jump_cursor(0, 2);
    run_keys(&mut e, "<C-v>");
    run_keys(&mut e, "jj");
    run_keys(&mut e, "c");
    run_keys(&mut e, "Z<Esc>");
    assert_eq!(
        rope_to_lines_vec(&e.buffer().rope()),
        &["aaZa".to_string(), "x".to_string(), "bbZb".to_string()]
    );
}

#[test]
fn visual_block_append_repeats_across_rows() {
    let mut e = editor_with("foo\nbar\nbaz");
    run_keys(&mut e, "<C-v>");
    run_keys(&mut e, "jj");
    // Single-column block (anchor col = cursor col = 0); `A` appends
    // after column 0 on every row.
    run_keys(&mut e, "A");
    run_keys(&mut e, "!<Esc>");
    assert_eq!(
        rope_to_lines_vec(&e.buffer().rope()),
        &["f!oo".to_string(), "b!ar".to_string(), "b!az".to_string()]
    );
}

#[test]
fn visual_block_append_pads_rows_shorter_than_the_top_row_to_the_block_edge() {
    // Regression (audit-r2 Fix 1): block `A`'s append column used to be
    // clamped by the TOP row's length alone (`(right+1).min(line_char_
    // count(top))`), so on rows LONGER than the top row the typed text
    // landed inside the block instead of past its right edge. vim `v_b_A`
    // (`:h v_b_A`) pads every row that's shorter than the block's right
    // edge to reach it, then appends there — verified against
    // `nvim --headless`.
    let mut e = editor_with("ab\nabcdef");
    e.jump_cursor(1, 5); // row 1, col 5 (the 'f')
    run_keys(&mut e, "<C-v>k"); // block spans rows 0..=1, col 5 (block_vcol preserved)
    run_keys(&mut e, "A");
    run_keys(&mut e, "X<Esc>");
    assert_eq!(
        rope_to_lines_vec(&e.buffer().rope()),
        &["ab    X".to_string(), "abcdefX".to_string()]
    );
}

#[test]
fn visual_block_append_pad_and_replication_undo_in_one_step() {
    // The top-row pad, the typed text, and the replicated rows must all
    // land in the same undo group — vim reverts a block `A` in a single
    // `u` (verified against `nvim --headless`).
    let mut e = editor_with("ab\nabcdef");
    e.jump_cursor(1, 5);
    run_keys(&mut e, "<C-v>k");
    run_keys(&mut e, "A");
    run_keys(&mut e, "X<Esc>");
    run_keys(&mut e, "u");
    assert_eq!(
        rope_to_lines_vec(&e.buffer().rope()),
        &["ab".to_string(), "abcdef".to_string()]
    );
}

#[test]
fn visual_block_dollar_delete_removes_to_each_rows_own_eol() {
    // Fix 3: `$` in VisualBlock makes the block ragged (`:h v_b_$`) —
    // every row deletes to ITS OWN EOL, not a fixed-width rectangle
    // capped by whichever row the cursor was on when `$` was pressed.
    // `$` fires on the SHORT row, THEN `j` extends down to the long row —
    // pre-fix this froze `right` at "short"'s own EOL and reused it for
    // "muchlongerline" too, leaving "mongerline" behind. Verified against
    // `nvim --headless`.
    let mut e = editor_with("short\nmuchlongerline");
    run_keys(&mut e, "l");
    run_keys(&mut e, "<C-v>");
    run_keys(&mut e, "$");
    run_keys(&mut e, "j");
    run_keys(&mut e, "d");
    assert_eq!(
        rope_to_lines_vec(&e.buffer().rope()),
        &["s".to_string(), "m".to_string()]
    );
}

#[test]
fn visual_block_dollar_yank_captures_each_rows_own_tail() {
    // Same ragged (`:h v_b_$`) resolution for `y` — verified against
    // `nvim --headless`.
    let mut e = editor_with("short\nmuchlongerline");
    run_keys(&mut e, "l<C-v>$jy");
    assert_eq!(
        e.host_mut().read_clipboard().as_deref(),
        Some("hort\nuchlongerline")
    );
}

#[test]
fn visual_block_dollar_replace_fills_to_each_rows_own_eol() {
    // Same ragged (`:h v_b_$`) resolution for `r` — verified against
    // `nvim --headless`.
    let mut e = editor_with("short\nmuchlongerline");
    run_keys(&mut e, "l<C-v>$jrX");
    assert_eq!(
        rope_to_lines_vec(&e.buffer().rope()),
        &["sXXXX".to_string(), "mXXXXXXXXXXXXX".to_string()]
    );
}

#[test]
fn visual_block_dollar_flag_survives_vertical_motion_clears_on_horizontal() {
    // `:h v_b_$`: the ragged flag survives j/k (vertical) but clears on
    // any motion that re-establishes a fixed column (here `0`). After
    // `$` then `0` then `j`, the block must behave like an ordinary
    // fixed-width rectangle again (col 0 only, both rows) — verified
    // against `nvim --headless`.
    let mut e = editor_with("short\nmuchlongerline");
    run_keys(&mut e, "<C-v>$0"); // ragged set by $, then cleared by 0
    run_keys(&mut e, "jd");
    assert_eq!(
        rope_to_lines_vec(&e.buffer().rope()),
        &["hort".to_string(), "uchlongerline".to_string()]
    );
}

#[test]
fn buffer_selection_none_in_normal_mode() {
    let e = editor_with("foo bar");
    assert!(e.buffer_selection().is_none());
}

#[test]
fn buffer_selection_char_in_visual_mode() {
    use hjkl_buffer::{
        Position,
        Selection,
    };
    let mut e = editor_with("hello world");
    run_keys(&mut e, "vlll");
    assert_eq!(
        e.buffer_selection(),
        Some(Selection::Char {
            anchor: Position::new(0, 0),
            head: Position::new(0, 3),
        })
    );
}

#[test]
fn buffer_selection_line_in_visual_line_mode() {
    use hjkl_buffer::Selection;
    let mut e = editor_with("a\nb\nc\nd");
    run_keys(&mut e, "Vj");
    assert_eq!(
        e.buffer_selection(),
        Some(Selection::Line {
            anchor_row: 0,
            head_row: 1,
        })
    );
}

#[test]
fn gv_reenters_last_visual_selection() {
    let mut e = editor_with("alpha\nbeta\ngamma");
    run_keys(&mut e, "Vj");
    // Exit visual.
    run_keys(&mut e, "<Esc>");
    assert_eq!(e.vim_mode(), VimMode::Normal);
    // gv re-enters VisualLine.
    run_keys(&mut e, "gv");
    assert_eq!(e.vim_mode(), VimMode::VisualLine);
}

#[test]
fn o_in_visual_swaps_anchor_and_cursor() {
    let mut e = editor_with("hello world");
    // v then move right 4 — anchor at col 0, cursor at col 4.
    run_keys(&mut e, "vllll");
    assert_eq!(e.cursor().1, 4);
    // o swaps; cursor jumps to anchor (col 0).
    run_keys(&mut e, "o");
    assert_eq!(e.cursor().1, 0);
    // Anchor now at original cursor (col 4).
    assert_eq!(e.visual_anchor(), (0, 4));
}

#[test]
fn buffer_selection_block_uses_display_columns() {
    // `a` after `\tab`'s tab sits in display column 4, which on the row below
    // is character 4; the corners carry display columns, not `a`'s character
    // column 1.
    use hjkl_buffer::{
        Position,
        Selection,
    };
    let mut e = editor_with("\tab\nxyzwvu");
    e.settings_mut().tabstop = 4;
    run_keys(&mut e, "l<C-v>j");
    assert_eq!(
        e.buffer_selection(),
        Some(Selection::Block {
            anchor: Position::new(0, 4),
            head: Position::new(1, 4),
        })
    );
}

#[test]
fn buffer_selection_block_in_visual_block_mode() {
    use hjkl_buffer::{
        Position,
        Selection,
    };
    let mut e = editor_with("aaaa\nbbbb\ncccc");
    run_keys(&mut e, "<C-v>jl");
    assert_eq!(
        e.buffer_selection(),
        Some(Selection::Block {
            anchor: Position::new(0, 0),
            head: Position::new(1, 1),
        })
    );
}

/// Bug 4: `<C-v>jlc<text><Esc>` — after blockwise change the cursor
/// should sit on the last char of the inserted text (`col 1` for "ZZ"),
/// not at the block start (`col 0`). View result must still be correct.
#[test]
fn visual_block_change_cursor_on_last_inserted_char() {
    // "foo\nbar\nbaz\n", cursor (0,0). Block covers rows 0-1, cols 0-1.
    // `cZZ` replaces cols 0-1 on each row with "ZZ". View becomes
    // "ZZo\nZZr\nbaz\n". Cursor should be at (0,1) — last char of "ZZ".
    let mut e = editor_with("foo\nbar\nbaz\n");
    e.jump_cursor(0, 0);
    run_keys(&mut e, "<C-v>jlcZZ<Esc>");
    let lines = rope_to_lines_vec(&e.buffer().rope());
    assert_eq!(lines[0], "ZZo", "row 0 should be 'ZZo'");
    assert_eq!(lines[1], "ZZr", "row 1 should be 'ZZr'");
    assert_eq!(
        e.cursor(),
        (0, 1),
        "cursor should be on last char of inserted 'ZZ' (col 1)"
    );
}
