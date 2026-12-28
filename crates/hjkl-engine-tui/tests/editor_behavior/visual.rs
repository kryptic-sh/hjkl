//! Visual-mode primitive tests.

use super::harness::*;

// ── Phase 6.3: visual-mode primitive tests (kryptic-sh/hjkl#89) ──────────

// ── Visual entry ─────────────────────────────────────────────────────────

#[test]
fn enter_visual_char_lands_in_visual_at_cursor() {
    let mut e = normal_editor("hello world");
    e.jump_cursor(0, 3);
    e.enter_visual_char();
    assert_eq!(e.vim_mode(), hjkl_engine::VimMode::Visual);
    // Anchor should be at the cursor position we entered from.
    assert_eq!(e.visual_anchor(), (0, 3));
}

#[test]
fn enter_visual_line_lands_in_visual_line() {
    let mut e = normal_editor("hello\nworld");
    e.jump_cursor(1, 2);
    e.enter_visual_line();
    assert_eq!(e.vim_mode(), hjkl_engine::VimMode::VisualLine);
    // Line anchor should be the current row.
    assert_eq!(e.visual_line_anchor(), 1);
}

#[test]
fn enter_visual_block_lands_in_visual_block() {
    let mut e = normal_editor("hello\nworld");
    e.jump_cursor(0, 2);
    e.enter_visual_block();
    assert_eq!(e.vim_mode(), hjkl_engine::VimMode::VisualBlock);
    // Block anchor and vcol should match the cursor column.
    assert_eq!(e.block_anchor(), (0, 2));
    assert_eq!(e.block_vcol(), 2);
}

// ── Visual exit ──────────────────────────────────────────────────────────

#[test]
fn exit_visual_to_normal_sets_marks_and_returns_to_normal() {
    let mut e = normal_editor("hello world");
    // Enter charwise visual at col 2, extend to col 5.
    e.jump_cursor(0, 2);
    e.enter_visual_char();
    e.jump_cursor(0, 5);
    e.exit_visual_to_normal();
    assert_eq!(e.vim_mode(), hjkl_engine::VimMode::Normal);
    // `<` = (0, 2), `>` = (0, 5).
    assert_eq!(e.mark('<'), Some((0, 2)));
    assert_eq!(e.mark('>'), Some((0, 5)));
}

#[test]
fn exit_visual_to_normal_stores_last_visual() {
    let mut e = normal_editor("hello world");
    e.jump_cursor(0, 1);
    e.enter_visual_char();
    e.jump_cursor(0, 4);
    e.exit_visual_to_normal();
    // last_visual should be set so gv can restore it.
    assert!(e.last_visual().is_some());
    let lv = e.last_visual().unwrap();
    assert_eq!(lv.anchor, (0, 1));
    assert_eq!(lv.cursor, (0, 4));
}

#[test]
fn exit_visual_line_sets_marks_at_line_boundaries() {
    let mut e = normal_editor("alpha\nbeta\ngamma");
    e.enter_visual_line(); // row 0
    e.jump_cursor(1, 3);
    e.exit_visual_to_normal();
    assert_eq!(e.vim_mode(), hjkl_engine::VimMode::Normal);
    // `<` snaps to (min_row, 0), `>` snaps to (max_row, last_col).
    assert_eq!(e.mark('<'), Some((0, 0)));
    let last_col_of_beta = "beta".chars().count() - 1;
    assert_eq!(e.mark('>'), Some((1, last_col_of_beta)));
}

// ── visual_o_toggle ───────────────────────────────────────────────────────

#[test]
fn visual_o_toggle_swaps_anchor_and_cursor_charwise() {
    let mut e = normal_editor("hello world");
    // Enter visual at col 0, extend to col 4.
    e.enter_visual_char(); // anchor = (0,0)
    e.jump_cursor(0, 4); // cursor at col 4
    // Selection bounds before toggle: anchor=0, cursor=4.
    let pre_anchor = e.visual_anchor();
    let pre_cursor = e.cursor();
    e.visual_o_toggle();
    // After toggle: cursor jumps to old anchor, anchor = old cursor.
    assert_eq!(e.cursor(), pre_anchor, "cursor should move to old anchor");
    assert_eq!(
        e.visual_anchor(),
        pre_cursor,
        "anchor should take old cursor position"
    );
    // Mode is unchanged.
    assert_eq!(e.vim_mode(), hjkl_engine::VimMode::Visual);
}

#[test]
fn visual_o_toggle_double_returns_to_start() {
    let mut e = normal_editor("hello world");
    e.enter_visual_char();
    e.jump_cursor(0, 4);
    let anchor0 = e.visual_anchor();
    let cursor0 = e.cursor();
    e.visual_o_toggle();
    e.visual_o_toggle();
    // Two toggles restore original positions.
    assert_eq!(e.visual_anchor(), anchor0);
    assert_eq!(e.cursor(), cursor0);
}

#[test]
fn visual_o_toggle_linewise_swaps_anchor_row() {
    let mut e = normal_editor("alpha\nbeta\ngamma");
    e.enter_visual_line(); // anchor row = 0
    e.jump_cursor(2, 0); // cursor on row 2
    e.visual_o_toggle();
    // Cursor should jump to old anchor row.
    assert_eq!(e.cursor().0, 0, "cursor row should be old anchor row");
    // Anchor row should now be the old cursor row.
    assert_eq!(e.visual_line_anchor(), 2);
}

// ── reenter_last_visual ───────────────────────────────────────────────────

#[test]
fn reenter_last_visual_after_vdollar_esc_restores() {
    let mut e = normal_editor("hello world");
    // v$ then Esc via FSM to store a real last_visual.
    e.enter_visual_char(); // anchor = (0,0)
    e.jump_cursor(0, 5); // move cursor to col 5 to create a range
    e.exit_visual_to_normal();
    // Should be back to Normal.
    assert_eq!(e.vim_mode(), hjkl_engine::VimMode::Normal);
    // gv — should restore Visual mode.
    e.reenter_last_visual();
    assert_eq!(e.vim_mode(), hjkl_engine::VimMode::Visual);
    // Cursor should be at the stored last position (col 5).
    assert_eq!(e.cursor().1, 5);
}

#[test]
fn reenter_last_visual_noop_when_no_history() {
    let mut e = normal_editor("hello");
    // No prior visual — should be a no-op, not a panic.
    e.reenter_last_visual();
    assert_eq!(e.vim_mode(), hjkl_engine::VimMode::Normal);
}

// ── set_mode ─────────────────────────────────────────────────────────────

#[test]
fn set_mode_insert_flips_vim_mode_to_insert() {
    let mut e = normal_editor("hello");
    e.set_mode(hjkl_engine::VimMode::Insert);
    assert_eq!(e.vim_mode(), hjkl_engine::VimMode::Insert);
}

#[test]
fn set_mode_roundtrip_normal_insert_normal() {
    let mut e = normal_editor("hello");
    e.set_mode(hjkl_engine::VimMode::Insert);
    assert_eq!(e.vim_mode(), hjkl_engine::VimMode::Insert);
    e.set_mode(hjkl_engine::VimMode::Normal);
    assert_eq!(e.vim_mode(), hjkl_engine::VimMode::Normal);
}

#[test]
fn set_mode_visual_variants() {
    let mut e = normal_editor("hello");
    e.set_mode(hjkl_engine::VimMode::Visual);
    assert_eq!(e.vim_mode(), hjkl_engine::VimMode::Visual);
    e.set_mode(hjkl_engine::VimMode::VisualLine);
    assert_eq!(e.vim_mode(), hjkl_engine::VimMode::VisualLine);
    e.set_mode(hjkl_engine::VimMode::VisualBlock);
    assert_eq!(e.vim_mode(), hjkl_engine::VimMode::VisualBlock);
    e.set_mode(hjkl_engine::VimMode::Normal);
    assert_eq!(e.vim_mode(), hjkl_engine::VimMode::Normal);
}
