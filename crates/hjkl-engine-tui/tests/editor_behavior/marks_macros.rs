//! Mark and macro controller API tests.

use super::harness::*;

// ── set_mark_at_cursor unit tests ─────────────────────────────────────────

#[test]
fn set_mark_at_cursor_alphabetic_records() {
    // `ma` at (0, 2) — mark 'a' must store (0, 2).
    let mut e = fresh_editor("hello");
    e.jump_cursor(0, 2);
    e.set_mark_at_cursor('a');
    assert_eq!(
        e.mark('a'),
        Some((0, 2)),
        "mark 'a' must record current pos"
    );
}

#[test]
fn set_mark_at_cursor_invalid_char_no_op() {
    // Invalid chars (digits, special) must not store a mark.
    let mut e = fresh_editor("hello");
    e.jump_cursor(0, 1);
    e.set_mark_at_cursor('1'); // digit — not alphanumeric in vim mark sense
    assert_eq!(e.mark('1'), None, "digit mark must be a no-op");
    e.set_mark_at_cursor('['); // special — only goto uses '[', not set_mark
    assert_eq!(
        e.mark('['),
        None,
        "bracket char must be a no-op for set_mark"
    );
}

#[test]
fn set_mark_at_cursor_special_left_bracket() {
    // Confirm '[' is NOT stored by set_mark_at_cursor (vim's `m[` is invalid).
    // The `[` mark is only set automatically by operator paths, not `m[`.
    let mut e = fresh_editor("hello");
    e.jump_cursor(0, 3);
    e.set_mark_at_cursor('[');
    assert_eq!(
        e.mark('['),
        None,
        "set_mark_at_cursor must reject '[' (vim: m[ is invalid)"
    );
}

// ── goto_mark_line unit tests ─────────────────────────────────────────────

#[test]
fn goto_mark_line_jumps_to_first_non_blank() {
    // Set mark 'a' at (1, 3), then jump back to (0, 0).
    // `'a` (linewise) must land on row 1, first non-blank column.
    let mut e = fresh_editor("hello\n  world\n");
    e.jump_cursor(1, 3);
    e.set_mark_at_cursor('a');
    e.jump_cursor(0, 0);
    e.goto_mark_line('a');
    assert_eq!(e.cursor().0, 1, "goto_mark_line must jump to mark row");
    // "  world" — first non-blank is col 2.
    assert_eq!(
        e.cursor().1,
        2,
        "goto_mark_line must land on first non-blank column"
    );
}

#[test]
fn goto_mark_line_unset_mark_no_op() {
    // Jumping to an unset mark must not move the cursor.
    let mut e = fresh_editor("hello\nworld\n");
    e.jump_cursor(1, 2);
    e.goto_mark_line('z'); // 'z' not set
    assert_eq!(e.cursor(), (1, 2), "unset mark jump must be a no-op");
}

#[test]
fn goto_mark_line_invalid_char_no_op() {
    // '!' is not a valid mark char — must not move cursor.
    let mut e = fresh_editor("hello\nworld\n");
    e.jump_cursor(0, 0);
    e.goto_mark_line('!');
    assert_eq!(e.cursor(), (0, 0), "invalid mark char must be a no-op");
}

// ── goto_mark_char unit tests ─────────────────────────────────────────────

#[test]
fn goto_mark_char_jumps_to_exact_pos() {
    // Set mark 'b' at (1, 4), then jump back to (0, 0).
    // `` `b `` (charwise) must land on (1, 4) exactly.
    let mut e = fresh_editor("hello\nworld\n");
    e.jump_cursor(1, 4);
    e.set_mark_at_cursor('b');
    e.jump_cursor(0, 0);
    e.goto_mark_char('b');
    assert_eq!(
        e.cursor(),
        (1, 4),
        "goto_mark_char must jump to exact mark position"
    );
}

#[test]
fn goto_mark_char_unset_mark_no_op() {
    // Jumping to an unset mark must not move the cursor.
    let mut e = fresh_editor("hello\nworld\n");
    e.jump_cursor(1, 1);
    e.goto_mark_char('x'); // 'x' not set
    assert_eq!(
        e.cursor(),
        (1, 1),
        "unset charwise mark jump must be a no-op"
    );
}

#[test]
fn goto_mark_char_invalid_char_no_op() {
    // '#' is not a valid mark char — must not move cursor.
    let mut e = fresh_editor("hello\nworld\n");
    e.jump_cursor(0, 2);
    e.goto_mark_char('#');
    assert_eq!(
        e.cursor(),
        (0, 2),
        "invalid charwise mark char must be a no-op"
    );
}

// ── Macro controller API tests (Phase 5b) ─────────────────────────────────

#[test]
fn start_macro_record_records_register() {
    let mut e = fresh_editor("hello");
    assert!(!e.is_recording_macro());
    e.start_macro_record('a');
    assert!(e.is_recording_macro());
    assert_eq!(e.recording_register(), Some('a'));
}

#[test]
fn start_macro_record_capital_seeds_existing() {
    // `qa` records "h", stop. Then `qA` should seed from existing 'a' reg.
    let mut e = fresh_editor("hello");
    e.start_macro_record('a');
    e.record_input(hjkl_engine::Input {
        key: hjkl_engine::Key::Char('h'),
        ..Default::default()
    });
    e.stop_macro_record();
    // Start capital 'A' — should seed from existing 'a' register.
    e.start_macro_record('A');
    // recording_keys should now contain 1 input (the seeded 'h').
    assert_eq!(
        e.recording_keys_len(),
        1,
        "capital record must seed from existing lowercase reg"
    );
}

#[test]
fn stop_macro_record_writes_register() {
    let mut e = fresh_editor("hello");
    e.start_macro_record('a');
    e.record_input(hjkl_engine::Input {
        key: hjkl_engine::Key::Char('h'),
        ..Default::default()
    });
    e.record_input(hjkl_engine::Input {
        key: hjkl_engine::Key::Char('l'),
        ..Default::default()
    });
    e.stop_macro_record();
    assert!(!e.is_recording_macro());
    // Register 'a' should contain "hl".
    let text = e
        .with_registers(|r| r.read('a').map(|s| s.text.clone()))
        .unwrap_or_default();
    assert_eq!(
        text, "hl",
        "stop_macro_record must write encoded keys to register"
    );
}

#[test]
fn is_recording_macro_reflects_state() {
    let mut e = fresh_editor("hello");
    assert!(!e.is_recording_macro());
    e.start_macro_record('b');
    assert!(e.is_recording_macro());
    e.stop_macro_record();
    assert!(!e.is_recording_macro());
}

#[test]
fn play_macro_returns_decoded_inputs() {
    let mut e = fresh_editor("hello");
    // Write "jj" into register 'a'.
    e.set_named_register_text('a', "jj".to_string());
    let inputs = e.play_macro('a');
    assert_eq!(inputs.len(), 2);
    assert_eq!(inputs[0].key, hjkl_engine::Key::Char('j'));
    assert_eq!(inputs[1].key, hjkl_engine::Key::Char('j'));
    assert!(e.is_replaying_macro(), "play_macro must set replaying flag");
    e.end_macro_replay();
    assert!(!e.is_replaying_macro());
}

#[test]
fn play_macro_at_uses_last_macro() {
    let mut e = fresh_editor("hello");
    e.set_named_register_text('a', "k".to_string());
    // Play 'a' first to set last_macro.
    let _ = e.play_macro('a');
    e.end_macro_replay();
    // Now `@@` should replay 'a' again.
    let inputs = e.play_macro('@');
    assert_eq!(inputs.len(), 1);
    assert_eq!(inputs[0].key, hjkl_engine::Key::Char('k'));
    e.end_macro_replay();
}

#[test]
fn play_macro_returns_one_iteration_regardless_of_count() {
    // Audit R2: the count in `3@a` is looped by the HOST — play_macro
    // itself returns a single iteration so a huge count prefix can never
    // materialize count x keys.len() inputs up front.
    let mut e = fresh_editor("hello");
    e.set_named_register_text('a', "j".to_string());
    let inputs = e.play_macro('a');
    assert_eq!(inputs.len(), 1, "play_macro must return one iteration");
    e.end_macro_replay();
}

#[test]
fn record_input_appends_when_recording() {
    let mut e = fresh_editor("hello");
    // Not recording: record_input is a no-op.
    e.record_input(hjkl_engine::Input {
        key: hjkl_engine::Key::Char('j'),
        ..Default::default()
    });
    assert_eq!(e.recording_keys_len(), 0);
    // Start recording: record_input appends.
    e.start_macro_record('a');
    e.record_input(hjkl_engine::Input {
        key: hjkl_engine::Key::Char('j'),
        ..Default::default()
    });
    e.record_input(hjkl_engine::Input {
        key: hjkl_engine::Key::Char('k'),
        ..Default::default()
    });
    assert_eq!(e.recording_keys_len(), 2);
    // During replay: record_input must NOT append.
    e.set_replaying_macro_raw(true);
    e.record_input(hjkl_engine::Input {
        key: hjkl_engine::Key::Char('l'),
        ..Default::default()
    });
    assert_eq!(
        e.recording_keys_len(),
        2,
        "record_input must skip during replay"
    );
    e.set_replaying_macro_raw(false);
    e.stop_macro_record();
}
