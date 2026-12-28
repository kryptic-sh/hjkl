//! Viewport scrolling (`<C-d>`, `<C-u>`, `<C-f>`, `<C-b>`, `H`/`M`/`L`, `scrolloff`) FSM tests.

use super::harness::*;

#[test]
fn ctrl_scroll_keys_do_not_panic() {
    // Viewport-less test: just exercise the code paths so a regression
    // in the scroll dispatch surfaces as a panic or assertion failure.
    let mut e = editor_with(
        (0..50)
            .map(|i| format!("line{i}"))
            .collect::<Vec<_>>()
            .join("\n")
            .as_str(),
    );
    run_keys(&mut e, "<C-f>");
    run_keys(&mut e, "<C-b>");
    // No explicit assert beyond "didn't panic".
    assert!(e.buffer().row_count() > 0);
}

// ─── Viewport scroll / jump tests ─────────────────────────────────

#[test]
fn ctrl_d_moves_cursor_half_page_down() {
    let mut e = editor_with_rows(100, 20);
    run_keys(&mut e, "<C-d>");
    assert_eq!(e.cursor().0, 10);
}

#[test]
fn scrolloff_wrap_keeps_cursor_off_bottom_edge() {
    // 10 doc rows, each wraps to 3 segments → 30 screen rows.
    // Viewport height 12, margin = SCROLLOFF.min(11/2) = 5,
    // max bottom = 11 - 5 = 6. Plenty of headroom past row 4.
    let lines = ["aaaabbbbcccc"; 10];
    let mut e = editor_with_wrap_lines(&lines, 12, 4);
    e.jump_cursor(4, 0);
    e.ensure_cursor_in_scrolloff();
    let csr = e.buffer().cursor_screen_row(e.host().viewport()).unwrap();
    assert!(csr <= 6, "csr={csr}");
}

#[test]
fn scrolloff_wrap_keeps_cursor_off_top_edge() {
    let lines = ["aaaabbbbcccc"; 10];
    let mut e = editor_with_wrap_lines(&lines, 12, 4);
    // Force top down then bring cursor up so the top-edge margin
    // path runs.
    e.jump_cursor(7, 0);
    e.ensure_cursor_in_scrolloff();
    e.jump_cursor(2, 0);
    e.ensure_cursor_in_scrolloff();
    let csr = e.buffer().cursor_screen_row(e.host().viewport()).unwrap();
    // SCROLLOFF.min((height - 1) / 2) = 5.min(5) = 5.
    assert!(csr >= 5, "csr={csr}");
}

#[test]
fn scrolloff_wrap_clamps_top_at_buffer_end() {
    let lines = ["aaaabbbbcccc"; 5];
    let mut e = editor_with_wrap_lines(&lines, 12, 4);
    e.jump_cursor(4, 11);
    e.ensure_cursor_in_scrolloff();
    // max_top_for_height(12) on 15 screen rows: row 4 (3 segs) +
    // row 3 (3 segs) + row 2 (3 segs) + row 1 (3 segs) = 12 —
    // max_top = row 1. Margin can't be honoured at EOF (matches
    // vim's behaviour — scrolloff is a soft constraint).
    let top = e.host().viewport().top_row;
    assert_eq!(top, 1);
}

#[test]
fn ctrl_u_moves_cursor_half_page_up() {
    let mut e = editor_with_rows(100, 20);
    e.jump_cursor(50, 0);
    run_keys(&mut e, "<C-u>");
    assert_eq!(e.cursor().0, 40);
}

#[test]
fn ctrl_f_moves_cursor_full_page_down() {
    let mut e = editor_with_rows(100, 20);
    run_keys(&mut e, "<C-f>");
    // One full page ≈ h - 2 (overlap).
    assert_eq!(e.cursor().0, 18);
}

#[test]
fn ctrl_b_moves_cursor_full_page_up() {
    let mut e = editor_with_rows(100, 20);
    e.jump_cursor(50, 0);
    run_keys(&mut e, "<C-b>");
    assert_eq!(e.cursor().0, 32);
}

#[test]
fn ctrl_d_lands_on_first_non_blank() {
    let mut e = editor_with_rows(100, 20);
    run_keys(&mut e, "<C-d>");
    // "  line10" — first non-blank is col 2.
    assert_eq!(e.cursor().1, 2);
}

#[test]
fn ctrl_d_clamps_at_end_of_buffer() {
    let mut e = editor_with_rows(5, 20);
    run_keys(&mut e, "<C-d>");
    assert_eq!(e.cursor().0, 4);
}

#[test]
fn capital_h_jumps_to_viewport_top() {
    let mut e = editor_with_rows(100, 10);
    e.jump_cursor(50, 0);
    e.set_viewport_top(45);
    let top = e.host().viewport().top_row;
    run_keys(&mut e, "H");
    assert_eq!(e.cursor().0, top);
    assert_eq!(e.cursor().1, 2);
}

#[test]
fn capital_l_jumps_to_viewport_bottom() {
    let mut e = editor_with_rows(100, 10);
    e.jump_cursor(50, 0);
    e.set_viewport_top(45);
    let top = e.host().viewport().top_row;
    run_keys(&mut e, "L");
    assert_eq!(e.cursor().0, top + 9);
}

#[test]
fn capital_m_jumps_to_viewport_middle() {
    let mut e = editor_with_rows(100, 10);
    e.jump_cursor(50, 0);
    e.set_viewport_top(45);
    let top = e.host().viewport().top_row;
    run_keys(&mut e, "M");
    // 10-row viewport: middle is top + 4.
    assert_eq!(e.cursor().0, top + 4);
}

#[test]
fn g_capital_m_lands_at_line_midpoint() {
    let mut e = editor_with("hello world!"); // 12 chars
    run_keys(&mut e, "gM");
    // floor(12 / 2) = 6.
    assert_eq!(e.cursor(), (0, 6));
}

#[test]
fn g_capital_m_on_empty_line_stays_at_zero() {
    let mut e = editor_with("");
    run_keys(&mut e, "gM");
    assert_eq!(e.cursor(), (0, 0));
}

#[test]
fn g_capital_m_uses_current_line_only() {
    // Each line's midpoint is independent of others.
    let mut e = editor_with("a\nlonglongline"); // line 1: 12 chars
    e.jump_cursor(1, 0);
    run_keys(&mut e, "gM");
    assert_eq!(e.cursor(), (1, 6));
}

#[test]
fn capital_h_count_offsets_from_top() {
    let mut e = editor_with_rows(100, 10);
    e.jump_cursor(50, 0);
    e.set_viewport_top(45);
    let top = e.host().viewport().top_row;
    run_keys(&mut e, "3H");
    assert_eq!(e.cursor().0, top + 2);
}
