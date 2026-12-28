//! Doc-coord mouse primitive tests.

use super::harness::*;

// ── doc-coord mouse primitives (Phase 1 — issue #114) ──────────────────

#[test]
fn mouse_click_doc_moves_cursor_to_doc_coords() {
    let mut e = hjkl_vim::vim_editor(
        hjkl_buffer::View::new(),
        hjkl_engine::types::DefaultHost::new(),
        hjkl_engine::types::Options::default(),
    );
    e.set_content("hello\nworld");
    e.mouse_click_doc(1, 2);
    assert_eq!(e.cursor(), (1, 2));
}

#[test]
fn mouse_click_doc_normal_mode_clamps_past_eol_to_last_char() {
    let mut e = hjkl_vim::vim_editor(
        hjkl_buffer::View::new(),
        hjkl_engine::types::DefaultHost::new(),
        hjkl_engine::types::Options::default(),
    );
    e.set_content("hello");
    // Normal mode (default after construction): "hello" has 5 chars,
    // past-EOL click clamps to col=4 (last char 'o' — never on the
    // implicit \n, vim/neovim convention).
    e.mouse_click_doc(0, 99);
    assert_eq!(e.cursor(), (0, 4));
}

#[test]
fn mouse_click_doc_normal_mode_clamps_past_eol_multibyte() {
    let mut e = hjkl_vim::vim_editor(
        hjkl_buffer::View::new(),
        hjkl_engine::types::DefaultHost::new(),
        hjkl_engine::types::Options::default(),
    );
    // 5 chars, 6 bytes — clamping must be char-counted, not byte-counted.
    e.set_content("héllo");
    e.mouse_click_doc(0, 99);
    assert_eq!(e.cursor(), (0, 4));
}

#[test]
fn mouse_click_doc_insert_mode_allows_one_past_eol() {
    let mut e = hjkl_vim::vim_editor(
        hjkl_buffer::View::new(),
        hjkl_engine::types::DefaultHost::new(),
        hjkl_engine::types::Options::default(),
    );
    e.set_content("hello");
    e.enter_insert_i(1);
    // Insert mode allows the one-past-EOL position (col=5 for 5-char
    // line) — that's the canonical insert-here sentinel.
    e.mouse_click_doc(0, 99);
    assert_eq!(e.cursor(), (0, 5));
}

#[test]
fn mouse_click_doc_resets_sticky_col() {
    let mut e = hjkl_vim::vim_editor(
        hjkl_buffer::View::new(),
        hjkl_engine::types::DefaultHost::new(),
        hjkl_engine::types::Options::default(),
    );
    e.set_content("aaaaa\nbb\naaaaa");
    // Pretend a previous keyboard motion put intended col at 4 (e.g.
    // user navigated $ on row 0).
    e.set_sticky_col(Some(4));
    // Click on row 1, col 1 (the second 'b' on a short line).
    e.mouse_click_doc(1, 1);
    assert_eq!(e.cursor(), (1, 1));
    assert_eq!(
        e.sticky_col(),
        Some(1),
        "click must reset sticky_col so a subsequent j/k uses the clicked column \
         as the intended visual column (not the previous keyboard-tracked col)"
    );
}

#[test]
fn mouse_click_doc_exits_visual_mode() {
    use hjkl_engine::VimMode;
    let mut e = hjkl_vim::vim_editor(
        hjkl_buffer::View::new(),
        hjkl_engine::types::DefaultHost::new(),
        hjkl_engine::types::Options::default(),
    );
    e.set_content("hello");
    e.enter_visual_char();
    assert_eq!(e.vim_mode(), VimMode::Visual);
    e.mouse_click_doc(0, 2);
    assert_eq!(e.vim_mode(), VimMode::Normal);
    assert_eq!(e.cursor(), (0, 2));
}

#[test]
fn set_cursor_doc_clamps_past_last_row() {
    let mut e = hjkl_vim::vim_editor(
        hjkl_buffer::View::new(),
        hjkl_engine::types::DefaultHost::new(),
        hjkl_engine::types::Options::default(),
    );
    e.set_content("one\ntwo");
    // doc has 2 rows (0 and 1); row 99 clamps to 1.
    e.set_cursor_doc(99, 0);
    assert_eq!(e.cursor(), (1, 0));
}

#[test]
fn mouse_begin_drag_enters_visual_char() {
    use hjkl_engine::VimMode;
    let mut e = hjkl_vim::vim_editor(
        hjkl_buffer::View::new(),
        hjkl_engine::types::DefaultHost::new(),
        hjkl_engine::types::Options::default(),
    );
    e.set_content("hello");
    e.mouse_begin_drag();
    assert_eq!(e.vim_mode(), VimMode::Visual);
}

#[test]
fn mouse_extend_drag_doc_moves_cursor_leaving_visual_anchor() {
    use hjkl_engine::VimMode;
    let mut e = hjkl_vim::vim_editor(
        hjkl_buffer::View::new(),
        hjkl_engine::types::DefaultHost::new(),
        hjkl_engine::types::Options::default(),
    );
    e.set_content("hello world");
    e.mouse_begin_drag(); // anchor at (0,0)
    e.mouse_extend_drag_doc(0, 5);
    assert_eq!(e.vim_mode(), VimMode::Visual);
    assert_eq!(e.cursor(), (0, 5));
}
