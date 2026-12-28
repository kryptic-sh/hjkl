//! Insert-mode primitive tests.

use super::harness::*;

// ── Phase 6.1 insert-mode primitive tests (kryptic-sh/hjkl#87) ────────────

/// Helper: enter insert mode via the public bridge, then call the method under test.
fn enter_insert(e: &mut Editor) {
    e.enter_insert_i(1);
    assert_eq!(e.vim_mode(), hjkl_engine::VimMode::Insert);
}

#[test]
fn insert_char_basic() {
    let mut e = fresh_editor("hello");
    enter_insert(&mut e);
    e.insert_char('X');
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "Xhello");
    assert!(e.take_dirty());
}

#[test]
fn insert_newline_splits_line() {
    let mut e = fresh_editor("hello");
    // Move to col 3 so we split "hel" | "lo".
    e.jump_cursor(0, 3);
    enter_insert(&mut e);
    e.insert_newline();
    let lines = rope_to_lines_vec(&e.buffer().rope());
    assert_eq!(lines[0], "hel");
    assert_eq!(lines[1], "lo");
}

#[test]
fn insert_tab_expandtab_inserts_spaces() {
    let mut e = fresh_editor("");
    // Default options: expandtab=true, softtabstop=4, tabstop=4.
    enter_insert(&mut e);
    e.insert_tab();
    // At col 0 with sts=4: 4 spaces inserted.
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "    ");
}

#[test]
fn insert_tab_real_tab_when_noexpandtab() {
    let opts = hjkl_engine::types::Options {
        expandtab: false,
        ..hjkl_engine::types::Options::default()
    };
    let mut e = hjkl_vim::vim_editor(
        hjkl_buffer::View::new(),
        hjkl_engine::types::DefaultHost::new(),
        opts,
    );
    e.set_content("");
    enter_insert(&mut e);
    e.insert_tab();
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "\t");
}

#[test]
fn insert_backspace_single_char() {
    // Cursor at col 3 in "hello", backspace deletes 'l'.
    let mut e = fresh_editor("hello");
    e.jump_cursor(0, 3);
    enter_insert(&mut e);
    e.insert_backspace();
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "helo");
}

#[test]
fn insert_backspace_softtabstop() {
    // With sts=4, expandtab: 4 spaces at col 4 → one backspace deletes all 4.
    let mut e = fresh_editor("    hello");
    e.jump_cursor(0, 4);
    enter_insert(&mut e);
    e.insert_backspace();
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "hello");
}

#[test]
fn insert_backspace_join_up() {
    // At col 0 on row 1, backspace joins with the previous line.
    let mut e = fresh_editor("foo\nbar");
    e.jump_cursor(1, 0);
    enter_insert(&mut e);
    e.insert_backspace();
    // Two rows merged into one.
    assert_eq!(e.buffer().row_count(), 1);
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "foobar");
}

#[test]
fn leave_insert_steps_back_col() {
    // Esc in insert mode should move the cursor one cell left (vim convention).
    let mut e = fresh_editor("hello");
    e.jump_cursor(0, 3);
    enter_insert(&mut e);
    // Type one char so cursor is at col 4, then call leave_insert_to_normal.
    e.insert_char('X');
    // cursor is now at col 4 (after the inserted 'X').
    let pre_col = e.cursor().1;
    e.leave_insert_to_normal();
    assert_eq!(e.vim_mode(), hjkl_engine::VimMode::Normal);
    // Cursor stepped back one.
    assert_eq!(e.cursor().1, pre_col - 1);
}

#[test]
fn insert_ctrl_w_word_back() {
    // Ctrl-W deletes from cursor back to word start.
    // "hello world" — cursor at end of "world" (col 11).
    let mut e = fresh_editor("hello world");
    // Normal mode clamps cursor to col 10 (last char); jump_cursor doesn't clamp.
    e.jump_cursor(0, 11);
    enter_insert(&mut e);
    e.insert_ctrl_w();
    // "world" (5 chars) deleted, leaving "hello ".
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "hello ");
}

#[test]
fn insert_ctrl_u_deletes_to_line_start() {
    let mut e = fresh_editor("hello world");
    e.jump_cursor(0, 5);
    enter_insert(&mut e);
    e.insert_ctrl_u();
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), " world");
}

#[test]
fn insert_ctrl_h_single_backspace() {
    // Ctrl-H is an alias for Backspace in insert mode.
    let mut e = fresh_editor("hello");
    e.jump_cursor(0, 3);
    enter_insert(&mut e);
    e.insert_ctrl_h();
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "helo");
}

#[test]
fn insert_ctrl_h_join_up() {
    let mut e = fresh_editor("foo\nbar");
    e.jump_cursor(1, 0);
    enter_insert(&mut e);
    e.insert_ctrl_h();
    assert_eq!(e.buffer().row_count(), 1);
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "foobar");
}

#[test]
fn insert_ctrl_t_indents_current_line() {
    let mut e = hjkl_vim::vim_editor(
        hjkl_buffer::View::new(),
        hjkl_engine::types::DefaultHost::new(),
        hjkl_engine::types::Options {
            shiftwidth: 4,
            ..hjkl_engine::types::Options::default()
        },
    );
    e.set_content("hello");
    enter_insert(&mut e);
    e.insert_ctrl_t();
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 0),
        "    hello"
    );
}

#[test]
fn insert_ctrl_d_outdents_current_line() {
    let mut e = hjkl_vim::vim_editor(
        hjkl_buffer::View::new(),
        hjkl_engine::types::DefaultHost::new(),
        hjkl_engine::types::Options {
            shiftwidth: 4,
            ..hjkl_engine::types::Options::default()
        },
    );
    e.set_content("    hello");
    enter_insert(&mut e);
    e.insert_ctrl_d();
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "hello");
}

#[test]
fn insert_ctrl_o_arm_sets_one_shot_normal() {
    let mut e = fresh_editor("hello");
    enter_insert(&mut e);
    e.insert_ctrl_o_arm();
    // Mode should flip to Normal (one-shot).
    assert_eq!(e.vim_mode(), hjkl_engine::VimMode::Normal);
}

#[test]
fn insert_ctrl_r_arm_sets_pending_register() {
    let mut e = fresh_editor("hello");
    enter_insert(&mut e);
    e.insert_ctrl_r_arm();
    // pending register flag set; mode stays Insert.
    assert_eq!(e.vim_mode(), hjkl_engine::VimMode::Insert);
    assert!(e.insert_pending_register());
}

#[test]
fn insert_delete_removes_char_under_cursor() {
    let mut e = fresh_editor("hello");
    e.jump_cursor(0, 2);
    enter_insert(&mut e);
    e.insert_delete();
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "helo");
}

#[test]
fn insert_delete_joins_lines_at_eol() {
    let mut e = fresh_editor("foo\nbar");
    // Position at end of row 0 (col 3 = past last char).
    e.jump_cursor(0, 3);
    enter_insert(&mut e);
    e.insert_delete();
    assert_eq!(e.buffer().row_count(), 1);
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "foobar");
}

#[test]
fn insert_arrow_left_moves_cursor() {
    let mut e = fresh_editor("hello");
    e.jump_cursor(0, 3);
    enter_insert(&mut e);
    e.insert_arrow(hjkl_engine::InsertDir::Left);
    assert_eq!(e.cursor().1, 2);
}

#[test]
fn insert_arrow_right_moves_cursor() {
    let mut e = fresh_editor("hello");
    e.jump_cursor(0, 2);
    enter_insert(&mut e);
    e.insert_arrow(hjkl_engine::InsertDir::Right);
    assert_eq!(e.cursor().1, 3);
}

#[test]
fn insert_arrow_up_moves_cursor() {
    let mut e = fresh_editor("foo\nbar");
    e.jump_cursor(1, 0);
    enter_insert(&mut e);
    e.insert_arrow(hjkl_engine::InsertDir::Up);
    assert_eq!(e.cursor().0, 0);
}

#[test]
fn insert_arrow_down_moves_cursor() {
    let mut e = fresh_editor("foo\nbar");
    e.jump_cursor(0, 0);
    enter_insert(&mut e);
    e.insert_arrow(hjkl_engine::InsertDir::Down);
    assert_eq!(e.cursor().0, 1);
}

#[test]
fn insert_home_moves_to_line_start() {
    let mut e = fresh_editor("hello");
    e.jump_cursor(0, 4);
    enter_insert(&mut e);
    e.insert_home();
    assert_eq!(e.cursor().1, 0);
}

#[test]
fn insert_end_moves_to_line_end() {
    let mut e = fresh_editor("hello");
    e.jump_cursor(0, 0);
    enter_insert(&mut e);
    e.insert_end();
    // move_line_end lands on the last char (col 4) for "hello".
    assert_eq!(e.cursor().1, 4);
}

#[test]
fn insert_pageup_does_not_panic() {
    let mut e = fresh_editor("line1\nline2\nline3");
    e.jump_cursor(2, 0);
    enter_insert(&mut e);
    // Viewport height 0 → no crash (viewport_h saturates to 1 row effectively).
    e.insert_pageup(24);
}

#[test]
fn insert_pagedown_does_not_panic() {
    let mut e = fresh_editor("line1\nline2\nline3");
    e.jump_cursor(0, 0);
    enter_insert(&mut e);
    e.insert_pagedown(24);
}

#[test]
fn leave_insert_to_normal_exits_mode() {
    let mut e = fresh_editor("hello");
    enter_insert(&mut e);
    e.leave_insert_to_normal();
    assert_eq!(e.vim_mode(), hjkl_engine::VimMode::Normal);
}

#[test]
fn insert_backspace_at_buffer_start_is_noop() {
    let mut e = fresh_editor("hello");
    e.jump_cursor(0, 0);
    enter_insert(&mut e);
    // No previous char and no previous row — should not panic.
    e.insert_backspace();
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "hello");
}

#[test]
fn insert_delete_at_buffer_end_is_noop() {
    let mut e = fresh_editor("hello");
    // Cursor at col 5 (past last char index of 4), no next row.
    e.jump_cursor(0, 5);
    enter_insert(&mut e);
    // col 5 >= line_chars (5), no next row → no-op.
    e.insert_delete();
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "hello");
}
