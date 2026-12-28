//! Marks (`m`, `'`, `` ` ``, `[`/`]`, global marks) and jumplist/changelist FSM tests.

use super::harness::*;

// ─── Jumplist tests ───────────────────────────────────────────────

#[test]
fn ctrl_o_returns_to_pre_g_position() {
    let mut e = editor_with_rows(50, 20);
    e.jump_cursor(5, 2);
    run_keys(&mut e, "G");
    assert_eq!(e.cursor().0, 49);
    run_keys(&mut e, "<C-o>");
    assert_eq!(e.cursor(), (5, 2));
}

#[test]
fn ctrl_i_redoes_jump_after_ctrl_o() {
    let mut e = editor_with_rows(50, 20);
    e.jump_cursor(5, 2);
    run_keys(&mut e, "G");
    let post = e.cursor();
    run_keys(&mut e, "<C-o>");
    run_keys(&mut e, "<C-i>");
    assert_eq!(e.cursor(), post);
}

#[test]
fn new_jump_clears_forward_stack() {
    let mut e = editor_with_rows(50, 20);
    e.jump_cursor(5, 2);
    run_keys(&mut e, "G");
    run_keys(&mut e, "<C-o>");
    run_keys(&mut e, "gg");
    run_keys(&mut e, "<C-i>");
    assert_eq!(e.cursor().0, 0);
}

#[test]
fn ctrl_o_on_empty_stack_is_noop() {
    let mut e = editor_with_rows(10, 20);
    e.jump_cursor(3, 1);
    run_keys(&mut e, "<C-o>");
    assert_eq!(e.cursor(), (3, 1));
}

#[test]
fn asterisk_search_pushes_jump() {
    let mut e = editor_with("foo bar\nbaz foo end");
    e.jump_cursor(0, 0);
    run_keys(&mut e, "*");
    let after = e.cursor();
    assert_ne!(after, (0, 0));
    run_keys(&mut e, "<C-o>");
    assert_eq!(e.cursor(), (0, 0));
}

#[test]
fn h_viewport_jump_is_recorded() {
    let mut e = editor_with_rows(100, 10);
    e.jump_cursor(50, 0);
    e.set_viewport_top(45);
    let pre = e.cursor();
    run_keys(&mut e, "H");
    assert_ne!(e.cursor(), pre);
    run_keys(&mut e, "<C-o>");
    assert_eq!(e.cursor(), pre);
}

#[test]
fn j_k_motion_does_not_push_jump() {
    let mut e = editor_with_rows(50, 20);
    e.jump_cursor(5, 0);
    run_keys(&mut e, "jjj");
    run_keys(&mut e, "<C-o>");
    assert_eq!(e.cursor().0, 8);
}

#[test]
fn jumplist_caps_at_100() {
    let mut e = editor_with_rows(200, 20);
    for i in 0..101 {
        e.jump_cursor(i, 0);
        run_keys(&mut e, "G");
    }
    assert!(e.jump_back_list().len() <= 100);
}

#[test]
fn tab_acts_as_ctrl_i() {
    let mut e = editor_with_rows(50, 20);
    e.jump_cursor(5, 2);
    run_keys(&mut e, "G");
    let post = e.cursor();
    run_keys(&mut e, "<C-o>");
    hjkl_vim_tui::handle_key(&mut e, &KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
    assert_eq!(e.cursor(), post);
}

// ─── Mark tests ───────────────────────────────────────────────────

#[test]
fn ma_then_backtick_a_jumps_exact() {
    let mut e = editor_with_rows(50, 20);
    e.jump_cursor(5, 3);
    run_keys(&mut e, "ma");
    e.jump_cursor(20, 0);
    run_keys(&mut e, "`a");
    assert_eq!(e.cursor(), (5, 3));
}

#[test]
fn ma_then_apostrophe_a_lands_on_first_non_blank() {
    let mut e = editor_with_rows(50, 20);
    // "  line5" — first non-blank is col 2.
    e.jump_cursor(5, 6);
    run_keys(&mut e, "ma");
    e.jump_cursor(30, 4);
    run_keys(&mut e, "'a");
    assert_eq!(e.cursor(), (5, 2));
}

#[test]
fn goto_mark_pushes_jumplist() {
    let mut e = editor_with_rows(50, 20);
    e.jump_cursor(10, 2);
    run_keys(&mut e, "mz");
    e.jump_cursor(3, 0);
    run_keys(&mut e, "`z");
    assert_eq!(e.cursor(), (10, 2));
    run_keys(&mut e, "<C-o>");
    assert_eq!(e.cursor(), (3, 0));
}

#[test]
fn goto_missing_mark_is_noop() {
    let mut e = editor_with_rows(50, 20);
    e.jump_cursor(3, 1);
    run_keys(&mut e, "`q");
    assert_eq!(e.cursor(), (3, 1));
}

#[test]
fn uppercase_mark_stored_under_uppercase_key() {
    let mut e = editor_with_rows(50, 20);
    e.jump_cursor(5, 3);
    run_keys(&mut e, "mA");
    // Uppercase marks now live in global_marks (cross-buffer), not the
    // buffer-local `marks` map. The buffer_id defaults to 0 for a fresh editor.
    let gm = e.global_mark('A');
    assert!(gm.is_some(), "global mark 'A' should be set");
    let (_bid, row, col) = gm.unwrap();
    assert_eq!(row, 5);
    assert_eq!(col, 3);
    // Lowercase map is unaffected.
    assert!(e.mark('a').is_none());
}

#[test]
fn mark_survives_document_shrink_via_clamp() {
    let mut e = editor_with_rows(50, 20);
    e.jump_cursor(40, 4);
    run_keys(&mut e, "mx");
    // Shrink the buffer to 10 rows.
    e.set_content("a\nb\nc\nd\ne");
    run_keys(&mut e, "`x");
    // Mark clamped to last row, col 0 (short line).
    let (r, _) = e.cursor();
    assert!(r <= 4);
}

#[test]
fn g_semicolon_walks_back_through_edits() {
    // B7: the changelist records the PRE-edit cursor position (where the
    // change started), not wherever the cursor ended up after typing —
    // verified against real nvim (see the `mutate_edit` comment at the
    // changelist push site, and crates/hjkl-compat-oracle/corpus/
    // tier2_jumps.toml's `changelist_semicolon_*` cases). Both edits here
    // are single-char `i`-inserts starting at col 0, so the entry sits at
    // (row, 0), not (row, 1) — a `i`-insert doesn't shift the insertion
    // point itself, only the cursor after typing.
    let mut e = editor_with("alpha\nbeta\ngamma");
    e.jump_cursor(0, 0);
    run_keys(&mut e, "iX<Esc>");
    e.jump_cursor(2, 0);
    run_keys(&mut e, "iY<Esc>");
    // First g; lands on the most recent entry's exact cell.
    run_keys(&mut e, "g;");
    assert_eq!(e.cursor(), (2, 0));
    // Second g; walks to the older entry.
    run_keys(&mut e, "g;");
    assert_eq!(e.cursor(), (0, 0));
    // Past the oldest — no-op.
    run_keys(&mut e, "g;");
    assert_eq!(e.cursor(), (0, 0));
}

#[test]
fn g_comma_walks_forward_after_g_semicolon() {
    // See `g_semicolon_walks_back_through_edits` — entries record the
    // pre-edit (insertion) position, not the post-typing cursor.
    let mut e = editor_with("a\nb\nc");
    e.jump_cursor(0, 0);
    run_keys(&mut e, "iX<Esc>");
    e.jump_cursor(2, 0);
    run_keys(&mut e, "iY<Esc>");
    run_keys(&mut e, "g;");
    run_keys(&mut e, "g;");
    assert_eq!(e.cursor(), (0, 0));
    run_keys(&mut e, "g,");
    assert_eq!(e.cursor(), (2, 0));
}

#[test]
fn new_edit_during_walk_trims_forward_entries() {
    // See `g_semicolon_walks_back_through_edits` — entries record the
    // pre-edit (insertion) position, not the post-typing cursor.
    let mut e = editor_with("a\nb\nc\nd");
    e.jump_cursor(0, 0);
    run_keys(&mut e, "iX<Esc>"); // entry 0 → (0, 0)
    e.jump_cursor(2, 0);
    run_keys(&mut e, "iY<Esc>"); // entry 1 → (2, 0)
    // Walk back twice to land on entry 0.
    run_keys(&mut e, "g;");
    run_keys(&mut e, "g;");
    assert_eq!(e.cursor(), (0, 0));
    // New edit while walking discards entries forward of the cursor.
    run_keys(&mut e, "iZ<Esc>");
    // No newer entry left to walk to.
    run_keys(&mut e, "g,");
    // Cursor stays where the latest edit landed it.
    assert_ne!(e.cursor(), (2, 0));
}

#[test]
fn capital_mark_set_and_jump() {
    let mut e = editor_with("alpha\nbeta\ngamma\ndelta");
    e.jump_cursor(2, 1);
    run_keys(&mut e, "mA");
    // Move away.
    e.jump_cursor(0, 0);
    // Jump back via `'A`.
    run_keys(&mut e, "'A");
    // Linewise jump → row preserved, col first non-blank (here 0).
    assert_eq!(e.cursor().0, 2);
}

#[test]
fn capital_mark_survives_set_content() {
    let mut e = editor_with("first buffer line\nsecond");
    e.jump_cursor(1, 3);
    run_keys(&mut e, "mA");
    // Swap buffer content (host loading a different tab).
    e.set_content("totally different content\non many\nrows of text");
    // `'A` should still jump to (1, 3) — it survived the swap.
    e.jump_cursor(0, 0);
    run_keys(&mut e, "'A");
    assert_eq!(e.cursor().0, 1);
}

// capital_mark_shows_in_marks_listing moved to
// crates/hjkl-editor/tests/vim_ex_integration.rs (depends on the
// ex `marks` command).

#[test]
fn capital_mark_shifts_with_edit() {
    let mut e = editor_with("a\nb\nc\nd");
    e.jump_cursor(3, 0);
    run_keys(&mut e, "mA");
    // Delete the first row — `A` should shift up to row 2.
    e.jump_cursor(0, 0);
    run_keys(&mut e, "dd");
    e.jump_cursor(0, 0);
    run_keys(&mut e, "'A");
    assert_eq!(e.cursor().0, 2);
}

// ── Global mark (cross-buffer) engine unit tests ───────────────────────────

#[test]
fn global_mark_same_buffer_jump_returns_same_buffer() {
    let mut e = editor_with("alpha\nbeta\ngamma");
    e.set_current_buffer_id(42);
    e.jump_cursor(2, 1);
    run_keys(&mut e, "mA");
    // Verify the mark is stored in global_marks with the correct buffer_id.
    let gm = e.global_mark('A');
    assert!(gm.is_some());
    let (bid, row, col) = gm.unwrap();
    assert_eq!(bid, 42);
    assert_eq!(row, 2);
    assert_eq!(col, 1);
    // Jump to same buffer — try_goto_mark_line returns SameBuffer.
    e.jump_cursor(0, 0);
    let jump = e.try_goto_mark_line('A');
    assert_eq!(jump, hjkl_engine::MarkJump::SameBuffer);
    assert_eq!(e.cursor().0, 2);
}

#[test]
fn global_mark_cross_buffer_returns_cross_buffer() {
    let mut e = editor_with("alpha\nbeta\ngamma");
    // Set the mark with buffer_id=99.
    e.set_current_buffer_id(99);
    e.jump_cursor(1, 3);
    run_keys(&mut e, "mB");
    // Switch "current" buffer to a different id.
    e.set_current_buffer_id(7);
    // Jump should return CrossBuffer because 99 != 7.
    let jump = e.try_goto_mark_char('B');
    match jump {
        hjkl_engine::MarkJump::CrossBuffer {
            buffer_id,
            row,
            col,
        } => {
            assert_eq!(buffer_id, 99);
            assert_eq!(row, 1);
            assert_eq!(col, 3);
        }
        other => panic!("expected CrossBuffer, got {other:?}"),
    }
}

#[test]
fn global_mark_unset_returns_unset() {
    let mut e = editor_with("hello");
    let jump = e.try_goto_mark_line('Z');
    assert_eq!(jump, hjkl_engine::MarkJump::Unset);
}

#[test]
fn global_mark_shifts_after_edit_in_same_buffer() {
    let mut e = editor_with("a\nb\nc\nd\ne");
    e.set_current_buffer_id(1);
    e.jump_cursor(4, 0);
    run_keys(&mut e, "mC"); // global mark C at row 4
    // Delete row 0 — mark should shift to row 3.
    e.jump_cursor(0, 0);
    run_keys(&mut e, "dd");
    let (_, row, _) = e
        .global_mark('C')
        .expect("global mark C should still exist");
    assert_eq!(row, 3, "global mark should shift up by 1 after dd at row 0");
}

#[test]
fn mark_below_delete_shifts_up() {
    let mut e = editor_with("a\nb\nc\nd\ne");
    // Set mark `a` on row 3 (the `d`).
    e.jump_cursor(3, 0);
    run_keys(&mut e, "ma");
    // Go back to row 0 and `dd`.
    e.jump_cursor(0, 0);
    run_keys(&mut e, "dd");
    // Mark `a` should now point at row 2 — its content stayed `d`.
    e.jump_cursor(0, 0);
    run_keys(&mut e, "'a");
    assert_eq!(e.cursor().0, 2);
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 2), "d");
}

#[test]
fn mark_on_deleted_row_is_dropped() {
    let mut e = editor_with("a\nb\nc\nd");
    // Mark `a` on row 1 (`b`).
    e.jump_cursor(1, 0);
    run_keys(&mut e, "ma");
    // Delete row 1.
    run_keys(&mut e, "dd");
    // The row that held `a` is gone; `'a` should be a no-op now.
    e.jump_cursor(2, 0);
    run_keys(&mut e, "'a");
    // Cursor stays on row 2 — `'a` no-ops on missing marks.
    assert_eq!(e.cursor().0, 2);
}

#[test]
fn mark_above_edit_unchanged() {
    let mut e = editor_with("a\nb\nc\nd\ne");
    // Mark `a` on row 0.
    e.jump_cursor(0, 0);
    run_keys(&mut e, "ma");
    // Delete row 3.
    e.jump_cursor(3, 0);
    run_keys(&mut e, "dd");
    // Mark `a` should still point at row 0.
    e.jump_cursor(2, 0);
    run_keys(&mut e, "'a");
    assert_eq!(e.cursor().0, 0);
}

#[test]
fn mark_shifts_down_after_insert() {
    let mut e = editor_with("a\nb\nc");
    // Mark `a` on row 2 (`c`).
    e.jump_cursor(2, 0);
    run_keys(&mut e, "ma");
    // Open a new line above row 0 with `O\nfoo<Esc>`.
    e.jump_cursor(0, 0);
    run_keys(&mut e, "Onew<Esc>");
    // View is now ["new", "a", "b", "c"]; mark `a` should track
    // the original content row → 3.
    e.jump_cursor(0, 0);
    run_keys(&mut e, "'a");
    assert_eq!(e.cursor().0, 3);
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 3), "c");
}

// ─── Search / jumplist interaction ───────────────────────────────

#[test]
fn forward_search_commit_pushes_jump() {
    let mut e = editor_with("alpha beta\nfoo target end\nmore");
    e.jump_cursor(0, 0);
    run_keys(&mut e, "/target<CR>");
    // Cursor moved to the match.
    assert_ne!(e.cursor(), (0, 0));
    // Ctrl-o returns to the pre-search position.
    run_keys(&mut e, "<C-o>");
    assert_eq!(e.cursor(), (0, 0));
}

#[test]
fn search_commit_no_match_does_not_push_jump() {
    let mut e = editor_with("alpha beta\nfoo end");
    e.jump_cursor(0, 3);
    let pre_len = e.jump_back_list().len();
    run_keys(&mut e, "/zzznotfound<CR>");
    // No match → cursor stays, jumplist shouldn't grow.
    assert_eq!(e.jump_back_list().len(), pre_len);
}

#[test]
fn dot_mark_jumps_to_last_edit_position() {
    let mut e = editor_with("alpha\nbeta\ngamma\ndelta");
    e.jump_cursor(2, 0);
    // Insert at line 2 — sets last_edit_pos.
    run_keys(&mut e, "iX<Esc>");
    let after_edit = e.cursor();
    // Move away.
    run_keys(&mut e, "gg");
    assert_eq!(e.cursor().0, 0);
    // `'.` jumps back to the edit's row (linewise variant).
    run_keys(&mut e, "'.");
    assert_eq!(e.cursor().0, after_edit.0);
}

#[test]
fn quote_quote_returns_to_pre_jump_position() {
    let mut e = editor_with_rows(50, 20);
    e.jump_cursor(10, 2);
    let before = e.cursor();
    // `G` is a big jump — pushes (10, 2) onto jump_back.
    run_keys(&mut e, "G");
    assert_ne!(e.cursor(), before);
    // `''` jumps back to the pre-jump position (linewise).
    run_keys(&mut e, "''");
    assert_eq!(e.cursor().0, before.0);
}

#[test]
fn backtick_backtick_restores_exact_pre_jump_pos() {
    let mut e = editor_with_rows(50, 20);
    e.jump_cursor(7, 3);
    let before = e.cursor();
    run_keys(&mut e, "G");
    run_keys(&mut e, "``");
    assert_eq!(e.cursor(), before);
}

// ─── Special marks `[` / `]` (vim `:h '[` / `:h ']`) ────────────────────

#[test]
fn yiw_sets_lbr_rbr_marks_around_word() {
    // `yiw` on "hello" — charwise exclusive range. `[` = col 0,
    // `]` = col 4 (last char of "hello").
    let mut e = editor_with("hello world");
    run_keys(&mut e, "yiw");
    let lo = e.mark('[').expect("'[' must be set after yiw");
    let hi = e.mark(']').expect("']' must be set after yiw");
    assert_eq!(lo, (0, 0), "'[ should be first char of yanked word");
    assert_eq!(hi, (0, 4), "'] should be last char of yanked word");
}

#[test]
fn yj_linewise_sets_marks_at_line_edges() {
    // `yj` yanks 2 lines linewise. `[` = (0, 0), `]` = (1, last_col).
    // "bbbbb" is 5 chars — last_col = 4.
    let mut e = editor_with("aaaaa\nbbbbb\nccc");
    run_keys(&mut e, "yj");
    let lo = e.mark('[').expect("'[' must be set after yj");
    let hi = e.mark(']').expect("']' must be set after yj");
    assert_eq!(lo, (0, 0), "'[ snaps to (top_row, 0) for linewise yank");
    assert_eq!(
        hi,
        (1, 4),
        "'] snaps to (bot_row, last_col) for linewise yank"
    );
}

#[test]
fn dd_sets_lbr_rbr_marks_to_cursor() {
    // `dd` on the first of two lines — post-delete cursor is row 0.
    // Both marks must park there (vim `:h '[` delete rule).
    let mut e = editor_with("aaa\nbbb");
    run_keys(&mut e, "dd");
    let lo = e.mark('[').expect("'[' must be set after dd");
    let hi = e.mark(']').expect("']' must be set after dd");
    assert_eq!(lo, hi, "after delete both marks are at the same position");
    assert_eq!(lo.0, 0, "post-delete cursor row should be 0");
}

#[test]
fn dw_sets_lbr_rbr_marks_to_cursor() {
    // `dw` on "hello world" — deletes "hello ". Post-delete cursor
    // stays at col 0. Both marks land there.
    let mut e = editor_with("hello world");
    run_keys(&mut e, "dw");
    let lo = e.mark('[').expect("'[' must be set after dw");
    let hi = e.mark(']').expect("']' must be set after dw");
    assert_eq!(lo, hi, "after delete both marks are at the same position");
    assert_eq!(lo, (0, 0), "post-dw cursor is at col 0");
}

#[test]
fn cw_then_esc_sets_lbr_at_start_rbr_at_inserted_text_end() {
    // `cw` on "hello world" → deletes "hello", enters insert, types
    // "foo", then Esc. `[` = start of change = (0,0). `]` = last
    // typed char = (0,2) ("foo" spans cols 0-2; cursor is at col 2
    // during finish_insert_session, before the Esc step-back).
    let mut e = editor_with("hello world");
    run_keys(&mut e, "cwfoo<Esc>");
    let lo = e.mark('[').expect("'[' must be set after cw");
    let hi = e.mark(']').expect("']' must be set after cw");
    assert_eq!(lo, (0, 0), "'[ should be start of change");
    // "foo" is 3 chars; cursor was at col 3 (past end) at finish_insert_session
    // before step-back. `]` = col 3 (the position during finish).
    assert_eq!(hi.0, 0, "'] should be on row 0");
    assert!(hi.1 >= 2, "'] should be at or past last char of 'foo'");
}

#[test]
fn cw_with_no_insertion_sets_marks_at_change_start() {
    // `cw<Esc>` with no chars typed. Both marks land at the change
    // start (cursor parks at col 0 after cut).
    let mut e = editor_with("hello world");
    run_keys(&mut e, "cw<Esc>");
    let lo = e.mark('[').expect("'[' must be set after cw<Esc>");
    let hi = e.mark(']').expect("']' must be set after cw<Esc>");
    assert_eq!(lo.0, 0, "'[ should be on row 0");
    assert_eq!(hi.0, 0, "'] should be on row 0");
    // Both marks at the same position when nothing was typed.
    assert_eq!(lo, hi, "marks coincide when insert is empty");
}

#[test]
fn p_charwise_sets_marks_around_pasted_text() {
    // `yiw` yanks "abc", then `p` pastes after the cursor.
    // `[` = first pasted char position, `]` = last pasted char.
    let mut e = editor_with("abc xyz");
    run_keys(&mut e, "yiw"); // yank "abc" (exclusive, last yanked = col 2)
    run_keys(&mut e, "p"); // paste after cursor (at col 1, the 'b')
    let lo = e.mark('[').expect("'[' set after charwise paste");
    let hi = e.mark(']').expect("']' set after charwise paste");
    assert!(lo <= hi, "'[ must not exceed ']'");
    // The pasted text is "abc" (3 chars). Marks bracket exactly 3 cols.
    assert_eq!(
        hi.1.wrapping_sub(lo.1),
        2,
        "'] - '[ should span 2 cols for a 3-char paste"
    );
}

#[test]
fn p_linewise_sets_marks_at_line_edges() {
    // Yank 2 lines linewise (`yj`), paste below (`p`).
    // `[` = (target_row, 0), `]` = (target_row+1, last_col_of_second_line).
    let mut e = editor_with("aaa\nbbb\nccc");
    run_keys(&mut e, "yj"); // yank rows 0-1 linewise
    run_keys(&mut e, "j"); // cursor to row 1
    run_keys(&mut e, "p"); // paste below row 1
    let lo = e.mark('[').expect("'[' set after linewise paste");
    let hi = e.mark(']').expect("']' set after linewise paste");
    assert_eq!(lo.1, 0, "'[ col must be 0 for linewise paste");
    assert!(hi.0 > lo.0, "'] row must be below '[ row for 2-line paste");
    assert_eq!(hi.0 - lo.0, 1, "exactly 1 row gap for a 2-line payload");
}

#[test]
fn backtick_lbr_v_backtick_rbr_reselects_yanked_text() {
    // Vim idiom: after `yiw`, `` `[v`] `` re-selects exactly the
    // yanked word in charwise visual. The marks must bracket the
    // yanked text end-to-end for this idiom to work.
    let mut e = editor_with("hello world");
    run_keys(&mut e, "yiw"); // yank "hello"
    // Jump to `[`, enter visual, jump to `]`.
    // run_keys uses backtick as a plain char in goto-mark-char path.
    run_keys(&mut e, "`[v`]");
    // Cursor should now be on col 4 (last char of "hello").
    assert_eq!(
        e.cursor(),
        (0, 4),
        "visual `[v`] should land on last yanked char"
    );
    // The mode should be Visual (selection active).
    assert_eq!(
        e.vim_mode(),
        hjkl_engine::VimMode::Visual,
        "should be in Visual mode"
    );
}

/// Bug 1: `` `. `` after `iX<Esc>` should land at the *start* of the
/// insert (col 0), not one past the last inserted char. vim's `:h '.`
/// says the mark is the position where the last change was made.
#[test]
fn mark_dot_jump_to_last_edit_pre_edit_cursor() {
    // "hello\nworld\n", cursor (0,0). `iX<Esc>` inserts "X" at col 0;
    // dot mark should land on col 0 (change start), not col 1 (post-insert).
    let mut e = editor_with("hello\nworld\n");
    e.jump_cursor(0, 0);
    run_keys(&mut e, "iX<Esc>j`.");
    assert_eq!(
        e.cursor(),
        (0, 0),
        "dot mark should jump to the change-start (col 0), not post-insert col"
    );
}
