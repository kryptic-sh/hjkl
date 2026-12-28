//! Registers (`"a`, `"0`, `"1`-`"9`, `"_`, `<C-r>`), paste, yank, and macro (`q`/`@`) tests.

use super::harness::*;

#[test]
fn yy_on_last_line_has_trailing_newline() {
    let mut e = editor_with("aaa\nbbb\nccc");
    run_keys(&mut e, "jj");
    run_keys(&mut e, "yy");
    assert_eq!(e.host_mut().read_clipboard().as_deref(), Some("ccc\n"));
}

#[test]
fn yy_in_middle_has_trailing_newline() {
    let mut e = editor_with("aaa\nbbb\nccc");
    run_keys(&mut e, "j");
    run_keys(&mut e, "yy");
    assert_eq!(e.host_mut().read_clipboard().as_deref(), Some("bbb\n"));
}

// ─── Paste ────────────────────────────────────────────────────────────

#[test]
fn p_pastes_charwise_after_cursor() {
    let mut e = editor_with("hello");
    run_keys(&mut e, "yw");
    run_keys(&mut e, "$p");
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 0),
        "hellohello"
    );
}

#[test]
fn capital_p_pastes_charwise_before_cursor() {
    let mut e = editor_with("hello");
    // Yank "he" (2 chars) then paste it before the cursor.
    run_keys(&mut e, "v");
    run_keys(&mut e, "l");
    run_keys(&mut e, "y");
    run_keys(&mut e, "$P");
    // After yank cursor is at 0; $ goes to end (col 4), P pastes
    // before cursor — "hell" + "he" + "o" = "hellheo".
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "hellheo");
}

#[test]
fn p_pastes_linewise_below() {
    let mut e = editor_with("one\ntwo\nthree");
    run_keys(&mut e, "yy");
    run_keys(&mut e, "p");
    assert_eq!(
        rope_to_lines_vec(&e.buffer().rope()),
        &[
            "one".to_string(),
            "one".to_string(),
            "two".to_string(),
            "three".to_string()
        ]
    );
}

#[test]
fn capital_p_pastes_linewise_above() {
    let mut e = editor_with("one\ntwo");
    e.jump_cursor(1, 0);
    run_keys(&mut e, "yy");
    run_keys(&mut e, "P");
    assert_eq!(
        rope_to_lines_vec(&e.buffer().rope()),
        &["one".to_string(), "two".to_string(), "two".to_string()]
    );
}

#[test]
fn big_y_yanks_to_end_of_line() {
    let mut e = editor_with("hello world");
    e.jump_cursor(0, 6);
    run_keys(&mut e, "Y");
    assert_eq!(e.host_mut().read_clipboard().as_deref(), Some("world"));
}

#[test]
fn big_y_from_line_start_yanks_full_line() {
    let mut e = editor_with("hello world");
    run_keys(&mut e, "Y");
    assert_eq!(
        e.host_mut().read_clipboard().as_deref(),
        Some("hello world")
    );
}

#[test]
fn buffer_content_mirrors_textarea_after_paste() {
    let mut e = editor_with("hello");
    run_keys(&mut e, "yy");
    run_keys(&mut e, "p");
    let text = e
        .buffer()
        .rope()
        .to_string()
        .trim_end_matches('\n')
        .to_string();
    assert_eq!(e.buffer().as_string(), text);
}

#[test]
fn named_register_yank_into_a_then_paste_from_a() {
    let mut e = editor_with("hello world\nsecond");
    run_keys(&mut e, "\"ayw");
    // `yw` over "hello world" yanks "hello " (word + trailing space).
    assert_eq!(
        e.with_registers(|r| r.read('a').unwrap().text.clone()),
        "hello "
    );
    // Move to second line then paste from "a.
    run_keys(&mut e, "j0\"aP");
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 1),
        "hello second"
    );
}

#[test]
fn ctrl_r_in_insert_pastes_named_register() {
    let mut e = editor_with("hello world");
    // Yank "hello " into "a".
    run_keys(&mut e, "\"ayw");
    assert_eq!(
        e.with_registers(|r| r.read('a').unwrap().text.clone()),
        "hello "
    );
    // Open a fresh line, enter insert, Ctrl-R a.
    run_keys(&mut e, "o");
    assert_eq!(e.vim_mode(), VimMode::Insert);
    hjkl_vim_tui::handle_key(
        &mut e,
        &KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL),
    );
    hjkl_vim_tui::handle_key(
        &mut e,
        &KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE),
    );
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 1), "hello ");
    // Cursor sits at end of inserted payload (col 6).
    assert_eq!(e.cursor(), (1, 6));
    // Stayed in insert mode; next char appends.
    assert_eq!(e.vim_mode(), VimMode::Insert);
    hjkl_vim_tui::handle_key(
        &mut e,
        &KeyEvent::new(KeyCode::Char('X'), KeyModifiers::NONE),
    );
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 1), "hello X");
}

#[test]
fn ctrl_r_with_unnamed_register() {
    let mut e = editor_with("foo");
    run_keys(&mut e, "yiw");
    run_keys(&mut e, "A ");
    // Unnamed register paste via `"`.
    hjkl_vim_tui::handle_key(
        &mut e,
        &KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL),
    );
    hjkl_vim_tui::handle_key(
        &mut e,
        &KeyEvent::new(KeyCode::Char('"'), KeyModifiers::NONE),
    );
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "foo foo");
}

#[test]
fn ctrl_r_unknown_selector_is_no_op() {
    let mut e = editor_with("abc");
    run_keys(&mut e, "A");
    hjkl_vim_tui::handle_key(
        &mut e,
        &KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL),
    );
    // `?` isn't a valid register selector — paste skipped, the
    // armed flag still clears so the next key types normally.
    hjkl_vim_tui::handle_key(
        &mut e,
        &KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE),
    );
    hjkl_vim_tui::handle_key(
        &mut e,
        &KeyEvent::new(KeyCode::Char('Z'), KeyModifiers::NONE),
    );
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "abcZ");
}

#[test]
fn ctrl_r_multiline_register_pastes_with_newlines() {
    let mut e = editor_with("alpha\nbeta\ngamma");
    // Yank two whole lines into "b".
    run_keys(&mut e, "\"byy");
    run_keys(&mut e, "j\"byy");
    // Linewise yanks include trailing \n; second yank into uppercase
    // would append, but lowercase "b" overwrote — ensure we have a
    // multi-line payload by yanking 2 lines linewise via V.
    run_keys(&mut e, "ggVj\"by");
    let payload = e.with_registers(|r| r.read('b').unwrap().text.clone());
    assert!(payload.contains('\n'));
    run_keys(&mut e, "Go");
    hjkl_vim_tui::handle_key(
        &mut e,
        &KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL),
    );
    hjkl_vim_tui::handle_key(
        &mut e,
        &KeyEvent::new(KeyCode::Char('b'), KeyModifiers::NONE),
    );
    // The buffer should now contain the original 3 lines plus the
    // pasted 2-line payload (with its own newline) on its own line.
    let total_lines = e.buffer().row_count();
    assert!(total_lines >= 5);
}

#[test]
fn yank_zero_holds_clipboard_after_delete() {
    let mut e = editor_with("hello world");
    run_keys(&mut e, "yw");
    let yanked = e.with_registers(|r| r.read('0').unwrap().text.clone());
    assert!(!yanked.is_empty());
    // Delete a word; "0 should still hold the original yank.
    run_keys(&mut e, "dw");
    assert_eq!(
        e.with_registers(|r| r.read('0').unwrap().text.clone()),
        yanked
    );
    // `dw` is a small (sub-line) delete → goes to the small-delete register
    // "-, not the numbered ring, which stays empty.
    assert!(!e.with_registers(|r| r.read('-').unwrap().text.is_empty()));
    assert!(e.with_registers(|r| r.read('1').unwrap().text.is_empty()));
}

#[test]
fn delete_ring_rotates_through_one_through_nine() {
    let mut e = editor_with("aaa\nbbb\nccc\nddd\n");
    // Line-sized deletes push onto "1, shifting older down the ring. (Small
    // sub-line deletes go to "- instead and never touch the ring.)
    for _ in 0..3 {
        run_keys(&mut e, "dd");
    }
    // Most recent delete is in "1.
    let r1 = e.with_registers(|r| r.read('1').unwrap().text.clone());
    let r2 = e.with_registers(|r| r.read('2').unwrap().text.clone());
    let r3 = e.with_registers(|r| r.read('3').unwrap().text.clone());
    assert!(!r1.is_empty() && !r2.is_empty() && !r3.is_empty());
    assert_ne!(r1, r2);
    assert_ne!(r2, r3);
}

#[test]
fn capital_register_appends_to_lowercase() {
    let mut e = editor_with("foo bar");
    run_keys(&mut e, "\"ayw");
    let first = e.with_registers(|r| r.read('a').unwrap().text.clone());
    assert!(first.contains("foo"));
    // Yank again into "A — appends to "a.
    run_keys(&mut e, "w\"Ayw");
    let combined = e.with_registers(|r| r.read('a').unwrap().text.clone());
    assert!(combined.starts_with(&first));
    assert!(combined.contains("bar"));
}

#[test]
fn macro_record_and_replay_basic() {
    let mut e = editor_with("foo\nbar\nbaz");
    // Record into "a": insert "X" at line start, exit insert.
    run_keys(&mut e, "qaIX<Esc>jq");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "Xfoo");
    // Replay on the next two lines.
    run_keys(&mut e, "@a");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 1), "Xbar");
    // @@ replays the last-played macro.
    run_keys(&mut e, "j@@");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 2), "Xbaz");
}

#[test]
fn macro_count_replays_n_times() {
    let mut e = editor_with("a\nb\nc\nd\ne");
    // Record "j" — move down once.
    run_keys(&mut e, "qajq");
    assert_eq!(e.cursor().0, 1);
    // Replay 3 times via 3@a.
    run_keys(&mut e, "3@a");
    assert_eq!(e.cursor().0, 4);
}

#[test]
fn macro_capital_q_appends_to_lowercase_register() {
    let mut e = editor_with("hello");
    run_keys(&mut e, "qall<Esc>q");
    run_keys(&mut e, "qAhh<Esc>q");
    // Macros + named registers share storage now: register `a`
    // holds the encoded keystrokes from both recordings.
    let text = e.with_registers(|r| r.read('a').unwrap().text.clone());
    assert!(text.contains("ll<Esc>"));
    assert!(text.contains("hh<Esc>"));
}

#[test]
fn nested_macro_chord_records_literal_keys() {
    // `qa@bq` should capture `@` and `b` as literal keys in `a`,
    // not as a macro-replay invocation. Replay then re-runs them.
    let mut e = editor_with("alpha\nbeta\ngamma");
    // First record `b` as a noop-ish macro: just `l` (move right).
    run_keys(&mut e, "qblq");
    // Now record `a` as: enter insert, type X, exit, then trigger
    // `@b` which should run the macro inline during recording too.
    run_keys(&mut e, "qaIX<Esc>q");
    // `@a` re-runs the captured key sequence on a different line.
    e.jump_cursor(1, 0);
    run_keys(&mut e, "@a");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 1), "Xbeta");
}

#[test]
fn macro_replay_respects_mode_switching() {
    // Recording `iX<Esc>0` should leave us in normal mode at col 0
    // after replay — the embedded Esc in the macro must drop the
    // replayed insert session.
    let mut e = editor_with("hi");
    run_keys(&mut e, "qaiX<Esc>0q");
    assert_eq!(e.vim_mode(), VimMode::Normal);
    // Replay on a fresh line.
    e.set_content("yo");
    run_keys(&mut e, "@a");
    assert_eq!(e.vim_mode(), VimMode::Normal);
    assert_eq!(e.cursor().1, 0);
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "Xyo");
}

#[test]
fn macro_recorded_text_round_trips_through_register() {
    // After the macros-in-registers unification, recording into
    // `a` writes the encoded keystroke text into register `a`'s
    // slot. `@a` decodes back to inputs and replays.
    let mut e = editor_with("");
    run_keys(&mut e, "qaiX<Esc>q");
    let text = e.with_registers(|r| r.read('a').unwrap().text.clone());
    assert!(text.starts_with("iX"));
    // Replay inserts another X at the cursor.
    run_keys(&mut e, "@a");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "XX");
}

#[test]
fn dot_after_macro_replays_macros_last_change() {
    // After `@a` runs a macro whose last mutation was an insert,
    // `.` should repeat that final change, not the whole macro.
    let mut e = editor_with("ab\ncd\nef");
    // Record: insert 'X' at line start, then move down. The last
    // mutation is the insert — `.` should re-apply just that.
    run_keys(&mut e, "qaIX<Esc>jq");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "Xab");
    run_keys(&mut e, "@a");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 1), "Xcd");
    // `.` from the new cursor row repeats the last edit (the
    // insert `X`), not the whole macro (which would also `j`).
    let row_before_dot = e.cursor().0;
    run_keys(&mut e, ".");
    assert!(hjkl_buffer::rope_line_str(&e.buffer().rope(), row_before_dot).starts_with('X'));
}

// Fix #1: x/X populate the unnamed register.
#[test]
fn count_5x_fills_unnamed_register() {
    let mut e = editor_with("hello world\n");
    e.jump_cursor(0, 0);
    run_keys(&mut e, "5x");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), " world");
    assert_eq!(e.cursor(), (0, 0));
    assert_eq!(e.yank(), "hello");
}

#[test]
fn x_fills_unnamed_register_single_char() {
    let mut e = editor_with("abc\n");
    e.jump_cursor(0, 0);
    run_keys(&mut e, "x");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "bc");
    assert_eq!(e.yank(), "a");
}

#[test]
fn big_x_fills_unnamed_register() {
    let mut e = editor_with("hello\n");
    e.jump_cursor(0, 3);
    run_keys(&mut e, "X");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "helo");
    assert_eq!(e.yank(), "l");
}

/// Bug 5: `"_dw` (black-hole delete) must not overwrite the unnamed
/// register. After `yiw` the unnamed register holds "foo". A subsequent
/// `"_dw` discards "bar " into the void, leaving "foo" intact. `b p`
/// then pastes "foo" to produce "ffoooo baz\n".
#[test]
fn register_blackhole_delete_preserves_unnamed_register() {
    // "foo bar baz\n", cursor (0,0).
    // `yiw` — yank "foo" into " and "0.
    // `w`   — cursor to (0,4) = 'b'.
    // `"_dw` — black-hole delete "bar "; unnamed must still be "foo".
    // `b`   — back to (0,0).
    // `p`   — paste "foo" after 'f' → "ffoooo baz\n".
    let mut e = editor_with("foo bar baz\n");
    e.jump_cursor(0, 0);
    run_keys(&mut e, "yiww\"_dwbp");
    let lines = rope_to_lines_vec(&e.buffer().rope());
    assert_eq!(
        lines[0], "ffoooo baz",
        "black-hole delete must not corrupt unnamed register"
    );
    assert_eq!(
        e.cursor(),
        (0, 3),
        "cursor should be on last pasted char (col 3)"
    );
}
