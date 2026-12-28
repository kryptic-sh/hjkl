//! Pending-state reducer, chord timeout, and Z-chord/fold tests.

use super::super::*;
use hjkl_vim::VimEditorExt;

// ── Dispatch-path tests (engine-pending bypass + always-forward Unbound) ──

/// Feed a terminal key through the same dispatch path used by the event_loop:
/// app pending-state reducer first, then engine-pending bypass, then trie,
/// then engine forwarding.
#[test]
fn gg_via_dispatch_jumps_to_top() {
    let mut app = App::new(None, false, None, None).unwrap();
    let lines: Vec<String> = (0..50).map(|i| format!("line {i}")).collect();
    seed_buffer(&mut app, &lines.join("\n"));
    app.active_editor_mut().jump_cursor(30, 0);
    assert_eq!(app.active_editor().cursor().0, 30);

    drive_key(&mut app, key(KeyCode::Char('g')));
    drive_key(&mut app, key(KeyCode::Char('g')));

    assert_eq!(
        app.active_editor().cursor().0,
        0,
        "gg through dispatch path must move cursor to top"
    );
}

#[test]
fn r_space_replaces_char_with_space() {
    // r<space> in Normal mode: `r` is now intercepted by the app keymap trie
    // and sets app-level pending state (hjkl-vim reducer). The engine is NOT
    // in chord-pending after `r`; the app holds the state. The second key
    // (`<space>`) is fed through hjkl_vim::step → Commit → replace_char_at.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "abc");
    app.active_editor_mut().jump_cursor(0, 1); // on 'b'

    drive_key(&mut app, key(KeyCode::Char('r')));
    // App-level pending state is set; engine is NOT chord-pending.
    assert!(
        app.pending_state.is_some(),
        "r must set app pending_state to Replace"
    );
    assert!(
        !app.active_editor().is_chord_pending(),
        "engine must NOT be in chord-pending after app-intercepted r"
    );
    drive_key(&mut app, key(KeyCode::Char(' ')));
    assert!(
        app.pending_state.is_none(),
        "pending_state cleared after commit"
    );

    let line = app.active_editor().buffer().as_string();
    assert_eq!(
        line, "a c",
        "r<space> must replace 'b' with ' ', got {line:?}"
    );
}

#[test]
fn f_with_leader_char_finds_it() {
    // f<space> when leader=space: f-pending state should swallow the
    // space char into the find-target slot, not let the trie eat it.
    // Since 2b-i, `f` is intercepted by the app trie → app pending_state;
    // the engine is NOT in chord-pending after `f`.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "a b c");
    app.active_editor_mut().jump_cursor(0, 0);

    drive_key(&mut app, key(KeyCode::Char('f')));
    // App-level pending state is set; engine is NOT chord-pending.
    assert!(
        app.pending_state.is_some(),
        "f must set app pending_state to Find"
    );
    assert!(
        !app.active_editor().is_chord_pending(),
        "engine must NOT be in chord-pending after app-intercepted f"
    );
    drive_key(&mut app, key(KeyCode::Char(' ')));

    // Cursor should now be on the first space (column 1).
    assert_eq!(app.active_editor().cursor(), (0, 1));
}

// ── Phase 2b-i: bare f/F/t/T through hjkl-vim reducer ────────────────────

#[test]
fn fx_finds_x_forward() {
    // `fx` in "abc x def" from col 0 → cursor on 'x' (col 4).
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "abc x def");
    app.active_editor_mut().jump_cursor(0, 0);

    drive_key(&mut app, key(KeyCode::Char('f')));
    assert!(
        app.pending_state.is_some(),
        "f must set app pending_state to Find"
    );
    drive_key(&mut app, key(KeyCode::Char('x')));
    assert!(
        app.pending_state.is_none(),
        "pending_state cleared after commit"
    );
    assert_eq!(
        app.active_editor().cursor(),
        (0, 4),
        "fx must land on 'x' at col 4"
    );
}

#[test]
fn fx_finds_x_backward() {
    // `Fx` in "abc x def" from end → cursor on 'x' (col 4).
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "abc x def");
    app.active_editor_mut().jump_cursor(0, 8); // on 'f'

    drive_key(&mut app, key(KeyCode::Char('F')));
    assert!(
        app.pending_state.is_some(),
        "F must set app pending_state to Find"
    );
    drive_key(&mut app, key(KeyCode::Char('x')));
    assert!(
        app.pending_state.is_none(),
        "pending_state cleared after commit"
    );
    assert_eq!(
        app.active_editor().cursor(),
        (0, 4),
        "Fx must land on 'x' at col 4"
    );
}

#[test]
fn tx_lands_before_x() {
    // `tx` in "abc x def" from col 0 → stops one before 'x' (col 3, the space).
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "abc x def");
    app.active_editor_mut().jump_cursor(0, 0);

    drive_key(&mut app, key(KeyCode::Char('t')));
    drive_key(&mut app, key(KeyCode::Char('x')));
    assert_eq!(
        app.active_editor().cursor(),
        (0, 3),
        "tx must stop one before 'x' at col 3"
    );
}

#[test]
fn tx_backward_lands_after_x() {
    // `Tx` in "abc x def" from end → stops one after 'x' (col 5, the space).
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "abc x def");
    app.active_editor_mut().jump_cursor(0, 8); // on 'f'

    drive_key(&mut app, key(KeyCode::Char('T')));
    drive_key(&mut app, key(KeyCode::Char('x')));
    assert_eq!(
        app.active_editor().cursor(),
        (0, 5),
        "Tx must stop one after 'x' at col 5"
    );
}

#[test]
fn fx_with_count_3() {
    // `3fx` in "xaxbxcxd" from col 0 → the 3rd 'x' after the cursor, at
    // col 6. The cursor's own 'x' does not count (vim's `searchc`).
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "xaxbxcxd");
    app.active_editor_mut().jump_cursor(0, 0);

    // View count via pending_count (mimicking the event_loop digit path).
    app.pending_count.try_accumulate('3');
    drive_key(&mut app, key(KeyCode::Char('f')));
    // dispatch_keymap reads pending_count when BeginPendingFind fires.
    assert!(
        matches!(
            app.pending_state,
            Some(hjkl_vim::PendingState::Find { count: 3, .. })
        ),
        "pending_state must carry count=3, got {:?}",
        app.pending_state
    );
    drive_key(&mut app, key(KeyCode::Char('x')));
    assert_eq!(
        app.active_editor().cursor(),
        (0, 6),
        "3fx must land on the 3rd 'x' after the cursor, at col 6"
    );
}

#[test]
fn fx_with_count_past_last_target_stays_put() {
    // `3fx` in "xaxbxc" from col 0: only two 'x' follow the cursor, so the
    // motion fails and the cursor stays (measured in nvim 0.12.5).
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "xaxbxc");
    app.active_editor_mut().jump_cursor(0, 0);
    app.pending_count.try_accumulate('3');
    drive_key(&mut app, key(KeyCode::Char('f')));
    drive_key(&mut app, key(KeyCode::Char('x')));
    assert_eq!(app.active_editor().cursor(), (0, 0));
}

#[test]
fn fx_then_esc_cancels() {
    // `f<Esc>` clears pending without moving cursor.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "abc x def");
    app.active_editor_mut().jump_cursor(0, 0);

    drive_key(&mut app, key(KeyCode::Char('f')));
    assert!(app.pending_state.is_some());
    drive_key(&mut app, key(KeyCode::Esc));
    assert!(
        app.pending_state.is_none(),
        "Esc must clear find pending_state"
    );
    // Cursor unchanged.
    assert_eq!(app.active_editor().cursor(), (0, 0));
}

#[test]
fn gj_via_dispatch_moves_down_display_line() {
    // gj is a display-line motion (same as j on non-wrapped lines).
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "line0\nline1\nline2");
    app.active_editor_mut().jump_cursor(0, 0);
    drive_key(&mut app, key(KeyCode::Char('g')));
    drive_key(&mut app, key(KeyCode::Char('j')));
    assert_eq!(
        app.active_editor().cursor().0,
        1,
        "gj must move down one row"
    );
}

// ── Phase 2b-ii: bare g<x> through hjkl-vim AfterG reducer ──────────────

#[test]
fn gg_jumps_top() {
    // gg from row 30 → row 0.
    let mut app = App::new(None, false, None, None).unwrap();
    let lines: Vec<String> = (0..50).map(|i| format!("line {i}")).collect();
    seed_buffer(&mut app, &lines.join("\n"));
    app.active_editor_mut().jump_cursor(30, 0);

    drive_key(&mut app, key(KeyCode::Char('g')));
    assert!(
        matches!(
            app.pending_state,
            Some(hjkl_vim::PendingState::AfterG { .. })
        ),
        "g must set pending_state=AfterG, got {:?}",
        app.pending_state
    );
    drive_key(&mut app, key(KeyCode::Char('g')));
    assert!(app.pending_state.is_none(), "pending cleared after gg");
    assert_eq!(app.active_editor().cursor().0, 0, "gg must jump to row 0");
}

#[test]
fn gg_with_count_5_jumps_line_5() {
    // 5gg → row 4 (0-indexed).
    let mut app = App::new(None, false, None, None).unwrap();
    let lines: Vec<String> = (0..20).map(|i| format!("line {i}")).collect();
    seed_buffer(&mut app, &lines.join("\n"));
    app.active_editor_mut().jump_cursor(0, 0);

    app.pending_count.try_accumulate('5');
    drive_key(&mut app, key(KeyCode::Char('g')));
    assert!(
        matches!(
            app.pending_state,
            Some(hjkl_vim::PendingState::AfterG { count: 5 })
        ),
        "pending_state must carry count=5, got {:?}",
        app.pending_state
    );
    drive_key(&mut app, key(KeyCode::Char('g')));
    assert_eq!(app.active_editor().cursor().0, 4, "5gg must land on row 4");
}

#[test]
fn gv_restores_last_visual() {
    // Enter visual, move, exit, then gv re-enters visual mode.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "hello world\n");
    // Enter visual and select a few chars.
    hjkl_vim_tui::handle_key(app.active_editor_mut(), &key(KeyCode::Char('v')));
    hjkl_vim_tui::handle_key(app.active_editor_mut(), &key(KeyCode::Char('l')));
    hjkl_vim_tui::handle_key(app.active_editor_mut(), &key(KeyCode::Char('l')));
    // Exit visual.
    hjkl_vim_tui::handle_key(app.active_editor_mut(), &key(KeyCode::Esc));
    assert_eq!(
        app.active_editor().vim_mode(),
        hjkl_engine::VimMode::Normal,
        "should be Normal after Esc"
    );
    // gv via AfterG reducer.
    drive_key(&mut app, key(KeyCode::Char('g')));
    drive_key(&mut app, key(KeyCode::Char('v')));
    assert_eq!(
        app.active_editor().vim_mode(),
        hjkl_engine::VimMode::Visual,
        "gv must re-enter Visual mode"
    );
}

#[test]
fn gj_screen_down() {
    // gj moves cursor down one display row.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "line0\nline1\nline2\n");
    app.active_editor_mut().jump_cursor(0, 0);

    drive_key(&mut app, key(KeyCode::Char('g')));
    drive_key(&mut app, key(KeyCode::Char('j')));
    assert_eq!(
        app.active_editor().cursor().0,
        1,
        "gj must move down to row 1"
    );
}

#[test]
fn gu_then_w_lowercases_word() {
    // gu<motion> operator: after 2c-v, gu sets reducer AfterOp(Lowercase)
    // instead of engine Pending::Op. The 'w' key flows through the reducer
    // (ApplyOpMotion) and calls apply_op_motion on the engine.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "HELLO world\n");
    app.active_editor_mut().jump_cursor(0, 0);

    drive_key(&mut app, key(KeyCode::Char('g')));
    drive_key(&mut app, key(KeyCode::Char('u')));
    // After gu the reducer owns the pending, not the engine FSM.
    assert!(
        matches!(
            app.pending_state,
            Some(hjkl_vim::PendingState::AfterOp {
                op: hjkl_vim::OperatorKind::Lowercase,
                ..
            })
        ),
        "gu must set reducer AfterOp(Lowercase), got {:?}",
        app.pending_state
    );
    assert!(
        !app.active_editor().is_chord_pending(),
        "engine must NOT be chord-pending after gu (reducer owns it)"
    );
    // Feed 'w' through the event loop (reducer dispatches ApplyOpMotion).
    drive_key(&mut app, key(KeyCode::Char('w')));
    assert!(app.pending_state.is_none(), "pending must clear after guw");
    let content = app.active_editor().buffer().as_string();
    assert!(
        content.starts_with("hello"),
        "gu+w must lowercase the word; got {content:?}"
    );
}

// ── Phase 2c-iii: OpTextObj reducer integration tests ────────────────────────

#[test]
fn diw_deletes_word_via_reducer() {
    // `diw` — d → AfterOp, i → Wait(OpTextObj{inner:true}), w → ApplyOpTextObj.
    // Reducer owns the full sequence; engine is not chord-pending.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "hello world");
    app.active_editor_mut().jump_cursor(0, 0);

    drive_key(&mut app, key(KeyCode::Char('d')));
    drive_key(&mut app, key(KeyCode::Char('i')));
    assert!(
        matches!(
            app.pending_state,
            Some(hjkl_vim::PendingState::OpTextObj {
                op: hjkl_vim::OperatorKind::Delete,
                inner: true,
                ..
            })
        ),
        "di must set OpTextObj(inner:true), got {:?}",
        app.pending_state
    );
    assert!(
        !app.active_editor().is_chord_pending(),
        "engine must NOT be chord-pending after reducer-owned di"
    );

    drive_key(&mut app, key(KeyCode::Char('w')));
    assert!(app.pending_state.is_none());

    let line = hjkl_buffer::rope_line_str(&app.active_editor().buffer().rope(), 0);
    assert!(
        !line.contains("hello"),
        "diw must delete 'hello', remaining: {line:?}"
    );
}

#[test]
fn daw_deletes_around_word_via_reducer() {
    // `daw` — d → AfterOp, a → Wait(OpTextObj{inner:false}), w → ApplyOpTextObj.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "hello world");
    app.active_editor_mut().jump_cursor(0, 0);

    drive_key(&mut app, key(KeyCode::Char('d')));
    drive_key(&mut app, key(KeyCode::Char('a')));
    assert!(
        matches!(
            app.pending_state,
            Some(hjkl_vim::PendingState::OpTextObj {
                op: hjkl_vim::OperatorKind::Delete,
                inner: false,
                ..
            })
        ),
        "da must set OpTextObj(inner:false), got {:?}",
        app.pending_state
    );
    assert!(
        !app.active_editor().is_chord_pending(),
        "engine must NOT be chord-pending after reducer-owned da"
    );

    drive_key(&mut app, key(KeyCode::Char('w')));
    assert!(app.pending_state.is_none());

    let line = hjkl_buffer::rope_line_str(&app.active_editor().buffer().rope(), 0);
    assert!(
        !line.contains("hello"),
        "daw must delete 'hello' and surrounding space, remaining: {line:?}"
    );
}

#[test]
fn di_quote_deletes_quoted_string() {
    // `di"` — deletes content inside double-quotes.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, r#"say "hello" now"#);
    // Position inside the quotes (on 'h').
    app.active_editor_mut().jump_cursor(0, 5);

    drive_chars(&mut app, r#"di""#);
    assert!(app.pending_state.is_none());

    let line = hjkl_buffer::rope_line_str(&app.active_editor().buffer().rope(), 0);
    assert!(
        !line.contains("hello"),
        r#"di" must delete text inside quotes, remaining: {line:?}"#
    );
    // The quote delimiters should remain.
    assert!(
        line.contains('"'),
        r#"di" must leave the quote delimiters, remaining: {line:?}"#
    );
}

#[test]
fn dap_deletes_paragraph_via_reducer() {
    // `dap` — delete around paragraph (first paragraph including trailing blank).
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "hello world\n\nfoo bar");
    app.active_editor_mut().jump_cursor(0, 0);

    drive_chars(&mut app, "dap");
    assert!(app.pending_state.is_none());

    let lines: Vec<_> = rope_to_lines_vec(&app.active_editor().buffer().rope());
    assert!(
        !lines.contains(&"hello world".to_string()),
        "dap must delete first paragraph, got {lines:?}"
    );
}

#[test]
fn guiw_uppercases_word_via_reducer() {
    // `gUiw` — g → AfterG (reducer), U → reducer AfterOp(Uppercase) (2c-v
    // intercept; engine NOT set to chord-pending). 'i' → reducer OpTextObj
    // (inner:true). 'w' → ApplyOpTextObj → apply_op_text_obj on engine.
    // Verifies gU + i/a + textobj flows fully through the reducer, NOT the
    // engine FSM.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "hello world");
    app.active_editor_mut().jump_cursor(0, 0);

    drive_key(&mut app, key(KeyCode::Char('g')));
    assert!(
        matches!(
            app.pending_state,
            Some(hjkl_vim::PendingState::AfterG { .. })
        ),
        "g must set AfterG"
    );

    // U → 2c-v intercept sets AfterOp(Uppercase) in reducer; engine stays idle.
    drive_key(&mut app, key(KeyCode::Char('U')));
    assert!(
        matches!(
            app.pending_state,
            Some(hjkl_vim::PendingState::AfterOp {
                op: hjkl_vim::OperatorKind::Uppercase,
                ..
            })
        ),
        "gU must set reducer AfterOp(Uppercase), got {:?}",
        app.pending_state
    );
    assert!(
        !app.active_editor().is_chord_pending(),
        "engine must NOT be chord-pending after 2c-v gU intercept"
    );

    // 'i' → reducer AfterOp → Wait(OpTextObj{inner:true}).
    drive_key(&mut app, key(KeyCode::Char('i')));
    assert!(
        matches!(
            app.pending_state,
            Some(hjkl_vim::PendingState::OpTextObj {
                op: hjkl_vim::OperatorKind::Uppercase,
                inner: true,
                ..
            })
        ),
        "i after gU must set reducer OpTextObj(inner:true), got {:?}",
        app.pending_state
    );
    assert!(
        !app.active_editor().is_chord_pending(),
        "engine must NOT be chord-pending (reducer owns text-obj)"
    );

    // 'w' → reducer OpTextObj → Commit(ApplyOpTextObj) → apply_op_text_obj.
    drive_key(&mut app, key(KeyCode::Char('w')));
    assert!(app.pending_state.is_none(), "pending must clear after gUiw");
    assert!(!app.active_editor().is_chord_pending());

    let line = hjkl_buffer::rope_line_str(&app.active_editor().buffer().rope(), 0);
    assert_eq!(
        line, "HELLO world",
        "gUiw must uppercase inner word 'hello', got {line:?}"
    );
}

#[test]
fn g_then_esc_cancels() {
    // g<Esc> clears pending without any cursor movement.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "abc\n");
    app.active_editor_mut().jump_cursor(0, 1);

    drive_key(&mut app, key(KeyCode::Char('g')));
    assert!(app.pending_state.is_some(), "g must set pending_state");
    drive_key(&mut app, key(KeyCode::Esc));
    assert!(
        app.pending_state.is_none(),
        "Esc must clear g pending_state"
    );
    assert_eq!(
        app.active_editor().cursor(),
        (0, 1),
        "cursor must not move on g<Esc>"
    );
}

// ── Ambiguous → timeout_resolve tests (#60) ─────────────────────────────

#[test]
fn ambiguous_chord_resolves_to_shorter_on_timeout() {
    // Bind both `q` (terminal) and `qd` (deeper). Pressing `q` returns
    // Ambiguous; resolve_chord_timeout must fire the shorter `q` binding.
    use crate::keymap_actions::AppAction;
    let mut app = App::new(None, false, None, None).unwrap();
    use hjkl_vim::Mode;
    app.app_keymap
        .add(Mode::Normal, "q", AppAction::OpenFilePicker, "file picker")
        .unwrap();
    app.app_keymap
        .add(
            Mode::Normal,
            "qd",
            AppAction::OpenBufferPicker,
            "buffer picker",
        )
        .unwrap();

    let mut replay: Vec<hjkl_keymap::KeyEvent> = Vec::new();
    let consumed = app.dispatch_keymap(
        hjkl_keymap::KeyEvent::new(
            hjkl_keymap::KeyCode::Char('q'),
            hjkl_keymap::KeyModifiers::NONE,
        ),
        1,
        &mut replay,
    );
    assert!(consumed, "q should be consumed (Ambiguous)");
    assert!(app.picker.is_none(), "no picker yet — waiting for timeout");

    let out = app
        .resolve_chord_timeout(hjkl_vim::Mode::Normal)
        .expect("chord was pending");
    assert!(out.is_empty(), "Match should leave nothing to replay");
    assert!(
        app.picker.is_some(),
        "shorter binding (file picker) must fire on timeout"
    );
}

#[test]
fn ambiguous_chord_fires_longer_on_fast_second_key() {
    // Same bindings as above. Pressing `q` then `d` quickly resolves to
    // the longer `qd` binding via the normal feed path.
    use crate::keymap_actions::AppAction;
    let mut app = App::new(None, false, None, None).unwrap();
    use hjkl_vim::Mode;
    app.app_keymap
        .add(Mode::Normal, "q", AppAction::OpenFilePicker, "file picker")
        .unwrap();
    app.app_keymap
        .add(
            Mode::Normal,
            "qd",
            AppAction::OpenBufferPicker,
            "buffer picker",
        )
        .unwrap();

    let mut replay: Vec<hjkl_keymap::KeyEvent> = Vec::new();
    app.dispatch_keymap(
        hjkl_keymap::KeyEvent::new(
            hjkl_keymap::KeyCode::Char('q'),
            hjkl_keymap::KeyModifiers::NONE,
        ),
        1,
        &mut replay,
    );
    app.dispatch_keymap(
        hjkl_keymap::KeyEvent::new(
            hjkl_keymap::KeyCode::Char('d'),
            hjkl_keymap::KeyModifiers::NONE,
        ),
        1,
        &mut replay,
    );
    assert!(app.picker.is_some(), "qd must fire buffer picker");
    assert_eq!(
        app.picker.as_ref().unwrap().title(),
        "buffers",
        "buffer picker title expected"
    );
}

#[test]
fn resolve_chord_timeout_returns_none_when_no_chord_pending() {
    let mut app = App::new(None, false, None, None).unwrap();
    assert!(
        app.resolve_chord_timeout(hjkl_vim::Mode::Normal).is_none(),
        "no pending chord → None"
    );
}

// ── hjkl-vim pending-state reducer integration (chunk 2a) ───────────────────

#[test]
fn pending_replace_with_count_replaces_five_chars() {
    // User types `5`, `r`, `X`: first 5 chars under cursor become `X`.
    // `5` is buffered as pending_count; `r` triggers BeginPendingReplace
    // (which reads pending_count → count=5); `X` commits via hjkl_vim::step.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "abcdefgh");
    app.active_editor_mut().jump_cursor(0, 0);

    // View the count digit `5` (simulates the event loop accumulating digits).
    app.pending_count.try_accumulate('5');
    // `r` → matched by trie → BeginPendingReplace reads pending_count (5).
    drive_key(&mut app, key(KeyCode::Char('r')));
    assert!(
        matches!(
            app.pending_state,
            Some(hjkl_vim::PendingState::Replace { count: 5 })
        ),
        "pending_state must be Replace {{ count: 5 }}, got {:?}",
        app.pending_state
    );
    // `X` → hjkl_vim::step → Commit(ReplaceChar { ch: 'X', count: 5 }).
    drive_key(&mut app, key(KeyCode::Char('X')));
    assert!(
        app.pending_state.is_none(),
        "pending_state must clear after commit"
    );

    let content = app.active_editor().buffer().as_string();
    assert_eq!(
        content, "XXXXXfgh",
        "5rX must replace first 5 chars with X, got {content:?}"
    );
}

#[test]
fn pending_replace_esc_cancels_without_mutation() {
    // `r` then `Esc`: pending state cancelled, buffer unchanged.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "abc");
    app.active_editor_mut().jump_cursor(0, 0);

    drive_key(&mut app, key(KeyCode::Char('r')));
    assert!(app.pending_state.is_some());
    drive_key(&mut app, key(KeyCode::Esc));
    assert!(app.pending_state.is_none(), "Esc must cancel pending state");

    let content = app.active_editor().buffer().as_string();
    assert_eq!(content, "abc", "buffer must be unchanged after cancel");
}

// ── Phase 2b-iii: Z-chord integration tests ─────────────────────────────

#[test]
fn zz_centers_cursor() {
    // `zz` in Normal mode: sets viewport_pinned, no crash.
    let mut app = App::new(None, false, None, None).unwrap();
    let lines: Vec<String> = (0..20).map(|i| format!("line {i}")).collect();
    seed_buffer(&mut app, &lines.join("\n"));
    app.active_editor_mut().jump_cursor(10, 0);

    drive_key(&mut app, key(KeyCode::Char('z')));
    assert!(
        app.pending_state.is_some(),
        "z must set AfterZ pending state"
    );
    drive_key(&mut app, key(KeyCode::Char('z')));
    assert!(
        app.pending_state.is_none(),
        "second key must commit and clear pending state"
    );
    // Cursor must not have moved (zz scrolls, doesn't jump).
    assert_eq!(
        app.active_editor().cursor().0,
        10,
        "zz must not move the cursor row"
    );
}

#[test]
fn zt_scrolls_top() {
    // `zt` commits without error and clears pending state.
    let mut app = App::new(None, false, None, None).unwrap();
    let lines: Vec<String> = (0..20).map(|i| format!("line {i}")).collect();
    seed_buffer(&mut app, &lines.join("\n"));
    app.active_editor_mut().jump_cursor(10, 0);

    drive_key(&mut app, key(KeyCode::Char('z')));
    drive_key(&mut app, key(KeyCode::Char('t')));

    assert!(
        app.pending_state.is_none(),
        "pending_state cleared after zt commit"
    );
    // Cursor must not have moved (zt scrolls, doesn't jump).
    assert_eq!(
        app.active_editor().cursor().0,
        10,
        "zt must not move the cursor row"
    );
}

#[test]
fn zo_opens_fold() {
    // `zo` opens a closed fold at cursor.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "a\nb\nc\nd");
    app.active_editor_mut().buffer_mut().add_fold(1, 2, true);
    app.active_editor_mut().jump_cursor(1, 0);

    drive_key(&mut app, key(KeyCode::Char('z')));
    drive_key(&mut app, key(KeyCode::Char('o')));

    assert!(
        app.pending_state.is_none(),
        "pending_state cleared after zo commit"
    );
    let folds = app.active_editor().buffer().folds();
    assert!(!folds[0].closed, "zo must open the fold at cursor");
}

#[test]
fn zm_closes_all_folds() {
    // `zM` closes all open folds.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "a\nb\nc\nd\ne\nf");
    app.active_editor_mut().buffer_mut().add_fold(0, 1, false);
    app.active_editor_mut().buffer_mut().add_fold(4, 5, false);

    drive_key(&mut app, key(KeyCode::Char('z')));
    drive_key(&mut app, key(KeyCode::Char('M')));

    let folds = app.active_editor().buffer().folds();
    assert!(folds.iter().all(|f| f.closed), "zM must close all folds");
}

#[test]
fn z_then_esc_cancels() {
    // `z` then Esc: pending state cancelled, no engine mutation.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "hello\nworld");
    app.active_editor_mut().jump_cursor(0, 0);

    drive_key(&mut app, key(KeyCode::Char('z')));
    assert!(
        app.pending_state.is_some(),
        "z must set AfterZ pending state"
    );
    drive_key(&mut app, key(KeyCode::Esc));
    assert!(
        app.pending_state.is_none(),
        "Esc must cancel AfterZ pending state"
    );
    // Cursor unmoved.
    assert_eq!(
        app.active_editor().cursor(),
        (0, 0),
        "cursor must not move on cancel"
    );
}

#[test]
fn zf_in_visual_creates_fold() {
    // `zf` in Visual mode (via drive_key) creates a fold over the selection.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "a\nb\nc\nd\ne");
    // Enter visual-line mode spanning rows 1..=3 via engine keys.
    app.active_editor_mut().jump_cursor(1, 0);
    // Feed `V` then `2j` via drive_key to set visual-line selection.
    drive_key(&mut app, key(KeyCode::Char('V')));
    drive_key(&mut app, key(KeyCode::Char('j')));
    drive_key(&mut app, key(KeyCode::Char('j')));
    // Now trigger z → f.
    drive_key(&mut app, key(KeyCode::Char('z')));
    drive_key(&mut app, key(KeyCode::Char('f')));

    let folds = app.active_editor().buffer().folds();
    assert_eq!(folds.len(), 1, "zf in visual must create exactly one fold");
    assert_eq!(
        folds[0].start_row, 1,
        "fold must start at visual anchor row"
    );
    assert_eq!(folds[0].end_row, 3, "fold must end at cursor row");
    assert!(folds[0].closed, "fold must be closed");
}

/// `:set foldmethod=marker` generates folds from `{{{` / `}}}` markers via a
/// pure text scan (grammar-independent — works on a plain scratch buffer).
#[test]
fn foldmethod_marker_generates_folds_from_markers() {
    let mut app = App::new(None, false, None, None).unwrap();
    // rows: 0 open, 1 body, 2 close, 3 tail
    seed_buffer(&mut app, "region {{{\nbody\nend }}}\ntail");
    app.dispatch_ex("set foldmethod=marker");
    // Drive the auto-fold pass (normally fired from the event loop).
    app.recompute_and_install();

    let folds = app.active_editor().buffer().folds();
    assert_eq!(
        folds.len(),
        1,
        "marker pair must produce exactly one fold, got {folds:?}"
    );
    assert_eq!(folds[0].start_row, 0, "fold starts on the `{{{{{{` row");
    assert_eq!(folds[0].end_row, 2, "fold ends on the `}}}}}}` row");
}

/// `:set foldmethod=manual` must NOT auto-generate folds from markers.
#[test]
fn foldmethod_manual_ignores_markers() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "region {{{\nbody\nend }}}\ntail");
    app.dispatch_ex("set foldmethod=manual");
    app.recompute_and_install();

    assert!(
        app.active_editor().buffer().folds().is_empty(),
        "manual foldmethod must not generate marker folds"
    );
}

/// Switching to `foldmethod=manual` drops folds the auto engine created under
/// the previous method. Vim recomputes folds when foldmethod changes, and
/// `manual` starts from none; the arm used to do nothing at all, so marker or
/// expr folds stayed on screen and `zR`/`zM` still operated on them.
#[test]
fn foldmethod_manual_clears_auto_folds_from_the_previous_method() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "region {{{\nbody\nend }}}\ntail");
    app.dispatch_ex("set foldmethod=marker");
    app.recompute_and_install();
    assert_eq!(
        app.active_editor().buffer().folds().len(),
        1,
        "precondition: marker mode must have produced the fold"
    );

    app.dispatch_ex("set foldmethod=manual");
    app.recompute_and_install();
    assert!(
        app.active_editor().buffer().folds().is_empty(),
        "auto folds must not survive the switch to manual"
    );
}

/// A `zf` fold must survive the auto-fold pass, even when the auto engine
/// wants the same start row: `set_auto_folds` used to overwrite it, which both
/// changed the user's extent and handed the fold to the engine to wipe on the
/// next reparse.
#[test]
fn manual_fold_survives_an_auto_fold_at_the_same_start_row() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "region {{{\nbody\nend }}}\ntail");
    // `zf`-style fold covering one row MORE than the marker pair would.
    app.active_editor_mut().buffer_mut().add_fold(0, 3, false);
    app.dispatch_ex("set foldmethod=marker");
    app.recompute_and_install();

    let folds = app.active_editor().buffer().folds();
    assert_eq!(folds.len(), 1, "no second fold on the same row: {folds:?}");
    assert_eq!(folds[0].end_row, 3, "the manual extent must be kept");
    assert!(!folds[0].auto_generated, "it must still be a manual fold");
}

/// The auto-fold pass must settle: with no edits, repeated recomputes must not
/// keep bumping `dirty_gen`. `set_auto_folds` bumped unconditionally, so the
/// caller's "once per edit" guard saw a new generation every frame and re-ran
/// the whole extraction — and `dirty_gen` also keys the syntax render cache,
/// so every frame re-highlighted the viewport too.
#[test]
fn auto_fold_pass_settles_instead_of_bumping_every_frame() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "region {{{\nbody\nend }}}\ntail");
    app.dispatch_ex("set foldmethod=marker");
    app.recompute_and_install();
    let settled = app.active_editor().buffer().dirty_gen();
    let fold_gen = app.active_editor().buffer().fold_gen();
    assert_eq!(
        app.active_editor().buffer().folds().len(),
        1,
        "precondition: a fold must exist, or nothing is being re-derived"
    );

    for _ in 0..5 {
        app.recompute_and_install();
    }
    assert_eq!(
        app.active_editor().buffer().dirty_gen(),
        settled,
        "an unchanged fold set must not bump dirty_gen"
    );
    assert_eq!(
        app.active_editor().buffer().fold_gen(),
        fold_gen,
        "an unchanged fold set must not bump fold_gen"
    );
}

/// `foldmethod=marker` also recognizes the universal `#region` / `#endregion`
/// convention, alongside the configured `foldmarker` pair — no extra config.
#[test]
fn foldmethod_marker_recognizes_region_markers() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("set foldmethod=marker");
    // VS Code / Visual Studio style region, in a comment leader.
    seed_buffer(
        &mut app,
        "// #region Setup\nlet a = 1;\nlet b = 2;\n// #endregion\ntail",
    );
    app.recompute_and_install();

    let folds = app.active_editor().buffer().folds();
    assert_eq!(
        folds.len(),
        1,
        "#region/#endregion must fold under foldmethod=marker, got {folds:?}"
    );
    assert_eq!(folds[0].start_row, 0);
    assert_eq!(folds[0].end_row, 3);
}

/// `:set foldmarker=open,close` customizes the marker pair: the custom pair
/// (`[[[`/`]]]`) folds while the vim default (`{{{`) does not.
#[test]
fn foldmarker_custom_pair_overrides_default() {
    let mut app = App::new(None, false, None, None).unwrap();
    // Set options BEFORE seeding so the buffer's final dirty_gen advance (which
    // gates the auto-fold pass) happens with the custom marker already in place.
    app.dispatch_ex("set foldmethod=marker");
    app.dispatch_ex("set foldmarker=[[[,]]]");
    // Custom-marked block; the default `{{{` does not appear.
    seed_buffer(&mut app, "open [[[\nbody\nclose ]]]\ntail");
    app.recompute_and_install();

    let folds = app.active_editor().buffer().folds();
    assert_eq!(
        folds.len(),
        1,
        "custom foldmarker must fold the [[[ / ]]] block, got {folds:?}"
    );
    assert_eq!(folds[0].start_row, 0);
    assert_eq!(folds[0].end_row, 2);

    // The default `{{{` must NOT fold under the custom marker setting.
    seed_buffer(&mut app, "open {{{\nbody\nclose }}}\ntail");
    app.recompute_and_install();
    assert!(
        app.active_editor().buffer().folds().is_empty(),
        "default {{{{{{ must not fold when foldmarker is [[[ / ]]]"
    );
}

/// A malformed `foldmarker` (no comma) falls back to the vim default so the
/// standard `{{{` / `}}}` markers keep working.
#[test]
fn foldmarker_malformed_falls_back_to_default() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("set foldmethod=marker");
    app.dispatch_ex("set foldmarker=nocomma");
    seed_buffer(&mut app, "open {{{\nbody\nclose }}}\ntail");
    app.recompute_and_install();

    let folds = app.active_editor().buffer().folds();
    assert_eq!(
        folds.len(),
        1,
        "malformed foldmarker must fall back to default {{{{{{ / }}}}}}, got {folds:?}"
    );
}

// ── Phase 2c-i: AfterOp integration tests ────────────────────────────────────

/// Helper: drive a sequence of chars through drive_key.
#[test]
fn dw_deletes_word_via_reducer() {
    // `dw` via reducer path: `d` → BeginPendingAfterOp(Delete),
    //                        `w` → ApplyOpMotion(Delete, 'w', 1).
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "hello world");
    app.active_editor_mut().jump_cursor(0, 0);

    drive_key(&mut app, key(KeyCode::Char('d')));
    assert!(
        matches!(
            app.pending_state,
            Some(hjkl_vim::PendingState::AfterOp {
                op: hjkl_vim::OperatorKind::Delete,
                count1: 1,
                inner_count: 0,
            })
        ),
        "d must set AfterOp(Delete) pending, got {:?}",
        app.pending_state
    );
    drive_key(&mut app, key(KeyCode::Char('w')));
    assert!(
        app.pending_state.is_none(),
        "pending must clear after commit"
    );

    let line = hjkl_buffer::rope_line_str(&app.active_editor().buffer().rope(), 0);
    assert_eq!(line, "world", "dw must delete 'hello ', got {line:?}");
}

#[test]
fn dd_deletes_line_via_reducer() {
    // `dd` via reducer: `d` → AfterOp, `d` → ApplyOpDouble.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "line1\nline2\nline3");
    app.active_editor_mut().jump_cursor(0, 0);

    drive_chars(&mut app, "dd");
    assert!(app.pending_state.is_none());

    let lines: Vec<_> = rope_to_lines_vec(&app.active_editor().buffer().rope());
    assert_eq!(lines, vec!["line2", "line3"], "dd must delete line1");
}

#[test]
fn d3w_deletes_three_words_via_reducer() {
    // `d3w`: `d` → AfterOp(count1=1), `3` → Wait(inner_count=3), `w` →
    //        ApplyOpMotion(Delete, 'w', total=3).
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "one two three four");
    app.active_editor_mut().jump_cursor(0, 0);

    drive_key(&mut app, key(KeyCode::Char('d')));
    drive_key(&mut app, key(KeyCode::Char('3')));
    assert!(
        matches!(
            app.pending_state,
            Some(hjkl_vim::PendingState::AfterOp { inner_count: 3, .. })
        ),
        "after d3, inner_count must be 3, got {:?}",
        app.pending_state
    );
    drive_key(&mut app, key(KeyCode::Char('w')));
    assert!(app.pending_state.is_none());

    let line = hjkl_buffer::rope_line_str(&app.active_editor().buffer().rope(), 0);
    assert_eq!(
        line, "four",
        "d3w must delete 'one two three ', got {line:?}"
    );
}

#[test]
fn two_dd_deletes_two_lines_via_reducer() {
    // `2dd`: count1=2 buffered via pending_count, `d` → AfterOp(count1=2),
    //        `d` → ApplyOpDouble(total=2).
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "line1\nline2\nline3");
    app.active_editor_mut().jump_cursor(0, 0);
    app.pending_count.try_accumulate('2');

    drive_key(&mut app, key(KeyCode::Char('d')));
    assert!(
        matches!(
            app.pending_state,
            Some(hjkl_vim::PendingState::AfterOp { count1: 2, .. })
        ),
        "count1 must be 2, got {:?}",
        app.pending_state
    );
    drive_key(&mut app, key(KeyCode::Char('d')));
    assert!(app.pending_state.is_none());

    let lines: Vec<_> = rope_to_lines_vec(&app.active_editor().buffer().rope());
    assert_eq!(
        lines,
        vec!["line3"],
        "2dd must delete two lines, got {lines:?}"
    );
}

#[test]
fn cw_changes_to_word_end() {
    // `cw` — Change + 'w' motion. The cw→ce quirk must be applied so that
    // only "hello" is consumed, not "hello " (trailing space preserved).
    // After cw, editor enters Insert mode.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "hello world");
    app.active_editor_mut().jump_cursor(0, 0);

    drive_chars(&mut app, "cw");
    assert!(app.pending_state.is_none());

    // Must be in Insert mode (change enters insert).
    assert_eq!(
        app.active_editor().vim_mode(),
        hjkl_engine::VimMode::Insert,
        "cw must enter Insert mode"
    );
    // The space before "world" should still be present as the first char.
    let line = hjkl_buffer::rope_line_str(&app.active_editor().buffer().rope(), 0);
    assert!(
        line.starts_with(' ') || line == " world",
        "cw quirk: trailing space must be preserved, got {line:?}"
    );
}

#[test]
fn dip_text_object_via_reducer() {
    // `dip` — d → AfterOp, i → Wait(OpTextObj{inner:true}), p → ApplyOpTextObj.
    // After Phase 2c-iii, the reducer owns the full sequence; engine is NOT
    // chord-pending at any point after 'i'.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "hello world\n\nfoo bar");
    app.active_editor_mut().jump_cursor(0, 0);

    drive_key(&mut app, key(KeyCode::Char('d')));
    drive_key(&mut app, key(KeyCode::Char('i')));
    // Reducer now owns state: OpTextObj. Engine must NOT be chord-pending.
    assert!(
        matches!(
            app.pending_state,
            Some(hjkl_vim::PendingState::OpTextObj {
                op: hjkl_vim::OperatorKind::Delete,
                inner: true,
                ..
            })
        ),
        "after di, reducer must hold OpTextObj(Delete,inner=true), got {:?}",
        app.pending_state
    );
    assert!(
        !app.active_editor().is_chord_pending(),
        "engine must NOT be chord-pending after reducer-owned di"
    );

    // 'p' → reducer commits ApplyOpTextObj → engine::apply_op_text_obj.
    drive_key(&mut app, key(KeyCode::Char('p')));
    assert!(
        app.pending_state.is_none(),
        "pending must clear after ApplyOpTextObj commit"
    );
    assert!(!app.active_editor().is_chord_pending());

    // First paragraph (lines 0..0) should be deleted; remaining: empty line + "foo bar".
    let lines: Vec<_> = rope_to_lines_vec(&app.active_editor().buffer().rope());
    assert!(
        !lines.contains(&"hello world".to_string()),
        "dip must delete first paragraph, got {lines:?}"
    );
}

#[test]
fn dgg_deletes_to_top() {
    // `dgg` — d → AfterOp, g → Wait(OpG) [reducer owns state], g → ApplyOpG.
    // Phase 2c-iv: engine is NOT in chord-pending after `dg`; reducer holds
    // PendingState::OpG and dispatches the second 'g' as ApplyOpG.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "line1\nline2\nline3");
    app.active_editor_mut().jump_cursor(2, 0); // start on line3.

    drive_key(&mut app, key(KeyCode::Char('d')));
    assert!(
        matches!(
            app.pending_state,
            Some(hjkl_vim::PendingState::AfterOp {
                op: hjkl_vim::OperatorKind::Delete,
                ..
            })
        ),
        "d must set AfterOp(Delete), got {:?}",
        app.pending_state
    );

    drive_key(&mut app, key(KeyCode::Char('g')));
    // Reducer transitions to OpG — engine is NOT chord-pending (reducer owns state).
    assert!(
        matches!(
            app.pending_state,
            Some(hjkl_vim::PendingState::OpG {
                op: hjkl_vim::OperatorKind::Delete,
                total_count: 1,
            })
        ),
        "after dg, reducer must be in OpG state, got {:?}",
        app.pending_state
    );
    assert!(
        !app.active_editor().is_chord_pending(),
        "engine must NOT be chord-pending after dg (reducer owns OpG)"
    );

    drive_key(&mut app, key(KeyCode::Char('g')));
    assert!(
        app.pending_state.is_none(),
        "pending must clear after ApplyOpG commit"
    );
    // dgg should delete lines 0..=2 (all three lines).
    let lines: Vec<_> = rope_to_lines_vec(&app.active_editor().buffer().rope());
    assert!(
        lines.is_empty() || lines == vec![""],
        "dgg from line3 must delete all lines, got {lines:?}"
    );
}

#[test]
fn dfx_deletes_to_x_via_reducer() {
    // `dfx` via reducer path (Phase 2c-ii):
    //   `d` → AfterOp, `f` → Wait(OpFind{forward,!till}), `x` → ApplyOpFind.
    // After Phase 2c-ii, the reducer holds state through 'x'; engine is NOT
    // chord-pending at any point in this flow.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "hello x world");
    app.active_editor_mut().jump_cursor(0, 0);

    drive_key(&mut app, key(KeyCode::Char('d')));
    assert!(
        matches!(
            app.pending_state,
            Some(hjkl_vim::PendingState::AfterOp {
                op: hjkl_vim::OperatorKind::Delete,
                ..
            })
        ),
        "d must set AfterOp(Delete), got {:?}",
        app.pending_state
    );

    drive_key(&mut app, key(KeyCode::Char('f')));
    assert!(
        matches!(
            app.pending_state,
            Some(hjkl_vim::PendingState::OpFind {
                op: hjkl_vim::OperatorKind::Delete,
                forward: true,
                till: false,
                ..
            })
        ),
        "df must transition to OpFind(forward, !till), got {:?}",
        app.pending_state
    );
    assert!(
        !app.active_editor().is_chord_pending(),
        "engine must NOT be in chord-pending after reducer-owned df"
    );

    drive_key(&mut app, key(KeyCode::Char('x')));
    assert!(
        app.pending_state.is_none(),
        "pending must clear after ApplyOpFind commit"
    );
    assert!(!app.active_editor().is_chord_pending());

    // "hello x" (inclusive) should be deleted.
    let line = hjkl_buffer::rope_line_str(&app.active_editor().buffer().rope(), 0);
    assert_eq!(line, " world", "dfx must delete 'hello x', got {line:?}");
}

// ── Phase 2c-ii: OpFind reducer integration tests ─────────────────────────

#[test]
fn dtx_stops_before_x_via_reducer() {
    // `dtx` — d → AfterOp, t → Wait(OpFind{forward,till}), x → ApplyOpFind.
    // Deletes up to but not including 'x'.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "hello x world");
    app.active_editor_mut().jump_cursor(0, 0);

    drive_chars(&mut app, "dtx");
    assert!(app.pending_state.is_none());

    let line = hjkl_buffer::rope_line_str(&app.active_editor().buffer().rope(), 0);
    assert_eq!(
        line, "x world",
        "dtx must delete 'hello ' leaving 'x world', got {line:?}"
    );
}

#[test]
fn two_d_3fx_total_count_6() {
    // `2d3fx`: count1=2, inner_count=3 → total=6. In "xaxbxcxdxexfxg" from
    // col 0, the 6th 'x' after the cursor is at col 12 (the cursor's own 'x'
    // does not count). dfx with count=6 deletes col 0 through col 12.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "xaxbxcxdxexfxg");
    app.active_editor_mut().jump_cursor(0, 0);

    app.pending_count.try_accumulate('2');
    drive_key(&mut app, key(KeyCode::Char('d')));
    assert!(
        matches!(
            app.pending_state,
            Some(hjkl_vim::PendingState::AfterOp { count1: 2, .. })
        ),
        "count1 must be 2 after pending_count+d, got {:?}",
        app.pending_state
    );

    drive_key(&mut app, key(KeyCode::Char('3')));
    assert!(
        matches!(
            app.pending_state,
            Some(hjkl_vim::PendingState::AfterOp { inner_count: 3, .. })
        ),
        "inner_count must accumulate to 3, got {:?}",
        app.pending_state
    );

    drive_key(&mut app, key(KeyCode::Char('f')));
    assert!(
        matches!(
            app.pending_state,
            Some(hjkl_vim::PendingState::OpFind {
                total_count: 6,
                forward: true,
                till: false,
                ..
            })
        ),
        "OpFind total_count must be 6 (2*3), got {:?}",
        app.pending_state
    );

    drive_key(&mut app, key(KeyCode::Char('x')));
    assert!(app.pending_state.is_none());

    let line = hjkl_buffer::rope_line_str(&app.active_editor().buffer().rope(), 0);
    assert_eq!(line, "g", "2d3fx must delete through 6th 'x', got {line:?}");
}

#[test]
fn df_then_esc_cancels_via_reducer() {
    // `df<Esc>` — OpFind on Esc → Cancel; buffer unchanged.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "hello x world");
    app.active_editor_mut().jump_cursor(0, 0);

    drive_key(&mut app, key(KeyCode::Char('d')));
    drive_key(&mut app, key(KeyCode::Char('f')));
    assert!(
        matches!(
            app.pending_state,
            Some(hjkl_vim::PendingState::OpFind { .. })
        ),
        "df must set OpFind, got {:?}",
        app.pending_state
    );

    drive_key(&mut app, key(KeyCode::Esc));
    assert!(
        app.pending_state.is_none(),
        "Esc must cancel OpFind pending"
    );

    // View unchanged.
    let line = hjkl_buffer::rope_line_str(&app.active_editor().buffer().rope(), 0);
    assert_eq!(
        line, "hello x world",
        "buffer must be unchanged after df<Esc>"
    );
}

#[test]
fn cfx_changes_to_x_via_reducer() {
    // `cfx` — c → AfterOp, f → OpFind{Change,forward,!till}, x → ApplyOpFind.
    // Change+Find (cf<x>) stays as Change+Find; no cw→ce style quirk applies.
    // After cfx the editor enters Insert mode.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "hello x world");
    app.active_editor_mut().jump_cursor(0, 0);

    drive_chars(&mut app, "cfx");
    assert!(app.pending_state.is_none());

    assert_eq!(
        app.active_editor().vim_mode(),
        hjkl_engine::VimMode::Insert,
        "cfx must enter Insert mode"
    );
    // "hello x" was deleted; buffer should have " world" remaining.
    let line = hjkl_buffer::rope_line_str(&app.active_editor().buffer().rope(), 0);
    assert_eq!(line, " world", "cfx must delete 'hello x', got {line:?}");
}

#[test]
fn gufx_uppercases_via_reducer() {
    // `gUfx` — g → AfterG (reducer), U → reducer AfterOp(Uppercase) (2c-v
    // intercept). 'f' → reducer OpFind(forward:true, till:false). 'x' →
    // Commit(ApplyOpFind) → apply_op_find on engine.
    // Verifies gU + f/F/t/T + target flows fully through the reducer.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "hello x world");
    app.active_editor_mut().jump_cursor(0, 0);

    drive_key(&mut app, key(KeyCode::Char('g')));
    assert!(
        matches!(
            app.pending_state,
            Some(hjkl_vim::PendingState::AfterG { .. })
        ),
        "g must set AfterG"
    );

    // U → 2c-v intercept: reducer AfterOp(Uppercase); engine stays idle.
    drive_key(&mut app, key(KeyCode::Char('U')));
    assert!(
        matches!(
            app.pending_state,
            Some(hjkl_vim::PendingState::AfterOp {
                op: hjkl_vim::OperatorKind::Uppercase,
                ..
            })
        ),
        "gU must set reducer AfterOp(Uppercase), got {:?}",
        app.pending_state
    );
    assert!(
        !app.active_editor().is_chord_pending(),
        "engine must NOT be chord-pending after 2c-v gU intercept"
    );

    // 'f' → reducer AfterOp → Wait(OpFind{forward:true, till:false}).
    drive_key(&mut app, key(KeyCode::Char('f')));
    assert!(
        matches!(
            app.pending_state,
            Some(hjkl_vim::PendingState::OpFind {
                op: hjkl_vim::OperatorKind::Uppercase,
                forward: true,
                till: false,
                ..
            })
        ),
        "f after gU must set reducer OpFind(forward:true), got {:?}",
        app.pending_state
    );
    assert!(
        !app.active_editor().is_chord_pending(),
        "engine must NOT be chord-pending (reducer owns find)"
    );

    // 'x' → reducer OpFind → Commit(ApplyOpFind) → apply_op_find.
    drive_key(&mut app, key(KeyCode::Char('x')));
    assert!(app.pending_state.is_none(), "pending must clear after gUfx");
    assert!(!app.active_editor().is_chord_pending());

    let line = hjkl_buffer::rope_line_str(&app.active_editor().buffer().rope(), 0);
    assert_eq!(
        line, "HELLO X world",
        "gUfx must uppercase 'hello x', got {line:?}"
    );
}

#[test]
fn d_then_esc_cancels() {
    // `d` + Esc: pending state cancelled, buffer unchanged.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "hello");
    app.active_editor_mut().jump_cursor(0, 0);

    drive_key(&mut app, key(KeyCode::Char('d')));
    assert!(app.pending_state.is_some(), "d must set pending state");
    drive_key(&mut app, key(KeyCode::Esc));
    assert!(app.pending_state.is_none(), "Esc must cancel pending");

    let line = hjkl_buffer::rope_line_str(&app.active_editor().buffer().rope(), 0);
    assert_eq!(line, "hello", "buffer must be unchanged after cancel");
}

#[test]
fn y_dollar_yanks_to_eol() {
    // `y$`: yank to end-of-line. View unchanged, cursor stays.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "hello world");
    app.active_editor_mut().jump_cursor(0, 0);

    drive_key(&mut app, key(KeyCode::Char('y')));
    assert!(
        matches!(
            app.pending_state,
            Some(hjkl_vim::PendingState::AfterOp {
                op: hjkl_vim::OperatorKind::Yank,
                ..
            })
        ),
        "y must set AfterOp(Yank)"
    );
    drive_key(&mut app, key(KeyCode::Char('$')));
    assert!(app.pending_state.is_none(), "pending must clear after y$");

    // View unchanged (yank is non-destructive).
    let line = hjkl_buffer::rope_line_str(&app.active_editor().buffer().rope(), 0);
    assert_eq!(line, "hello world", "y$ must not modify buffer");
}

#[test]
fn g_uw_uppercases_word_via_reducer() {
    // `gUw` — g → AfterG (reducer), U → AfterOp(Uppercase) (2c-v intercept;
    // engine NOT set to chord-pending). 'w' → ApplyOpMotion(Uppercase,'w') →
    // apply_op_motion on engine.
    // Verifies the chord-initiated gUw path now flows fully through the reducer.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "hello world");
    app.active_editor_mut().jump_cursor(0, 0);

    drive_key(&mut app, key(KeyCode::Char('g')));
    assert!(
        matches!(
            app.pending_state,
            Some(hjkl_vim::PendingState::AfterG { .. })
        ),
        "g must set AfterG pending, got {:?}",
        app.pending_state
    );
    // U → 2c-v intercept: reducer AfterOp(Uppercase); engine stays idle.
    drive_key(&mut app, key(KeyCode::Char('U')));
    assert!(
        matches!(
            app.pending_state,
            Some(hjkl_vim::PendingState::AfterOp {
                op: hjkl_vim::OperatorKind::Uppercase,
                ..
            })
        ),
        "gU must set reducer AfterOp(Uppercase), got {:?}",
        app.pending_state
    );
    assert!(
        !app.active_editor().is_chord_pending(),
        "engine must NOT be chord-pending (reducer owns op-pending)"
    );
    // w → reducer dispatches ApplyOpMotion(Uppercase,'w') → apply_op_motion.
    drive_key(&mut app, key(KeyCode::Char('w')));
    assert!(app.pending_state.is_none(), "pending must clear after gUw");
    assert!(!app.active_editor().is_chord_pending());

    let line = hjkl_buffer::rope_line_str(&app.active_editor().buffer().rope(), 0);
    assert_eq!(
        line, "HELLO world",
        "gUw must uppercase first word, got {line:?}"
    );
}

// ── Phase 2c-iv OpG integration tests ────────────────────────────────────────

#[test]
fn dgg_deletes_to_top_via_reducer() {
    // `dgg` full round-trip via reducer OpG path.
    // d → AfterOp, g → Wait(OpG), g → Commit(ApplyOpG{'g'}) → delete to top.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "aaa\nbbb\nccc");
    app.active_editor_mut().jump_cursor(2, 0); // cursor on "ccc".

    drive_chars(&mut app, "dgg");
    assert!(app.pending_state.is_none(), "pending must clear after dgg");
    assert!(!app.active_editor().is_chord_pending());

    let lines: Vec<_> = rope_to_lines_vec(&app.active_editor().buffer().rope());
    assert!(
        lines.is_empty() || lines == vec![""],
        "dgg from last line must delete all content, got {lines:?}"
    );
}

#[test]
fn dge_deletes_word_end_back_via_reducer() {
    // `dge` round-trip: d → AfterOp, g → Wait(OpG), e → Commit(ApplyOpG{'e'}).
    // engine::apply_op_g with 'e' → Motion::WordEndBack. With cursor at col 0
    // there's nothing behind, so just verify reducer state machine and no panic.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "hello world");
    app.active_editor_mut().jump_cursor(0, 0);

    drive_key(&mut app, key(KeyCode::Char('d')));
    assert!(app.pending_state.is_some(), "d sets AfterOp");

    drive_key(&mut app, key(KeyCode::Char('g')));
    assert!(
        matches!(app.pending_state, Some(hjkl_vim::PendingState::OpG { .. })),
        "g transitions to OpG, got {:?}",
        app.pending_state
    );

    drive_key(&mut app, key(KeyCode::Char('e')));
    // Reducer commits ApplyOpG; engine applies WordEndBack. No panic expected.
    assert!(app.pending_state.is_none(), "pending clears after dge");
    assert!(!app.active_editor().is_chord_pending());
}

#[test]
fn dgj_deletes_screen_down_via_reducer() {
    // `dgj` round-trip: d → AfterOp, g → Wait(OpG), j → Commit(ApplyOpG{'j'}).
    // engine::apply_op_g with 'j' → Motion::ScreenDown.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "line1\nline2\nline3");
    app.active_editor_mut().jump_cursor(0, 0); // cursor on line1.

    drive_chars(&mut app, "dgj");
    assert!(app.pending_state.is_none(), "pending clears after dgj");

    let lines: Vec<_> = rope_to_lines_vec(&app.active_editor().buffer().rope());
    // dgj deletes current line + screen-line below (same as next line here).
    assert_eq!(
        lines,
        vec!["line3"],
        "dgj must delete line1+line2, got {lines:?}"
    );
}

#[test]
fn dg_then_esc_cancels_via_reducer() {
    // `dg<Esc>` — OpG reducer cancels on Esc; buffer unchanged.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "unchanged");
    app.active_editor_mut().jump_cursor(0, 0);

    drive_key(&mut app, key(KeyCode::Char('d')));
    drive_key(&mut app, key(KeyCode::Char('g')));
    assert!(
        matches!(app.pending_state, Some(hjkl_vim::PendingState::OpG { .. })),
        "must be in OpG state before Esc"
    );

    drive_key(&mut app, key(KeyCode::Esc));
    assert!(app.pending_state.is_none(), "Esc must cancel OpG");

    let line = hjkl_buffer::rope_line_str(&app.active_editor().buffer().rope(), 0);
    assert_eq!(
        line, "unchanged",
        "buffer must be unchanged after cancel, got {line:?}"
    );
}

#[test]
fn g_ugg_uppercases_to_top_via_reducer() {
    // `gUgg` — g → AfterG (reducer), U → AfterOp(Uppercase) (2c-v intercept),
    // g → reducer OpG (AfterOp 'g' branch), g → Commit(ApplyOpG{'g'}) →
    // apply_op_g(Uppercase, 'g') → uppercase to file-top (FileTop motion).
    // Verifies the full gUgg path now flows through the reducer OpG sub-state.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "hello\nworld\nfoo");
    app.active_editor_mut().jump_cursor(2, 0); // cursor on "foo".

    drive_key(&mut app, key(KeyCode::Char('g')));
    assert!(
        matches!(
            app.pending_state,
            Some(hjkl_vim::PendingState::AfterG { .. })
        ),
        "g must set AfterG"
    );

    // U → 2c-v intercept: reducer AfterOp(Uppercase); engine stays idle.
    drive_key(&mut app, key(KeyCode::Char('U')));
    assert!(
        matches!(
            app.pending_state,
            Some(hjkl_vim::PendingState::AfterOp {
                op: hjkl_vim::OperatorKind::Uppercase,
                ..
            })
        ),
        "gU must set reducer AfterOp(Uppercase), got {:?}",
        app.pending_state
    );
    assert!(
        !app.active_editor().is_chord_pending(),
        "engine must NOT be chord-pending after 2c-v gU intercept"
    );

    // g → reducer AfterOp → Wait(OpG{Uppercase}).
    drive_key(&mut app, key(KeyCode::Char('g')));
    assert!(
        matches!(
            app.pending_state,
            Some(hjkl_vim::PendingState::OpG {
                op: hjkl_vim::OperatorKind::Uppercase,
                ..
            })
        ),
        "g after gU must set reducer OpG(Uppercase), got {:?}",
        app.pending_state
    );
    assert!(
        !app.active_editor().is_chord_pending(),
        "engine must NOT be chord-pending (reducer owns OpG)"
    );

    // g → reducer OpG → Commit(ApplyOpG{Uppercase,'g'}) → apply_op_g → FileTop.
    drive_key(&mut app, key(KeyCode::Char('g')));
    assert!(app.pending_state.is_none(), "pending must clear after gUgg");
    assert!(
        !app.active_editor().is_chord_pending(),
        "engine chord must complete"
    );

    // All three lines should be uppercased.
    let lines: Vec<_> = rope_to_lines_vec(&app.active_editor().buffer().rope());
    assert!(
        lines.iter().all(|l| l.chars().all(|c| !c.is_lowercase())),
        "gUgg must uppercase all lines to top, got {lines:?}"
    );
}

// ── Phase 2c-v: chord-init reducer bridge integration tests ──────────────────

#[test]
fn g_uu_uppercases_line_via_reducer() {
    // `gUU` — doubled form: g → AfterG, U → AfterOp(Uppercase), U →
    // ApplyOpDouble(Uppercase, 1) → apply_op_double → uppercase current line.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "hello world");
    app.active_editor_mut().jump_cursor(0, 0);

    drive_chars(&mut app, "gUU");

    assert!(app.pending_state.is_none(), "pending must clear after gUU");
    assert!(!app.active_editor().is_chord_pending());

    let line = hjkl_buffer::rope_line_str(&app.active_editor().buffer().rope(), 0);
    assert_eq!(
        line, "HELLO WORLD",
        "gUU must uppercase entire line, got {line:?}"
    );
}

#[test]
fn guu_lowercases_line_via_reducer() {
    // `guu` — doubled form: g → AfterG, u → AfterOp(Lowercase), u →
    // ApplyOpDouble(Lowercase, 1) → apply_op_double → lowercase current line.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "HELLO WORLD");
    app.active_editor_mut().jump_cursor(0, 0);

    drive_chars(&mut app, "guu");

    assert!(app.pending_state.is_none(), "pending must clear after guu");
    assert!(!app.active_editor().is_chord_pending());

    let line = hjkl_buffer::rope_line_str(&app.active_editor().buffer().rope(), 0);
    assert_eq!(
        line, "hello world",
        "guu must lowercase entire line, got {line:?}"
    );
}

#[test]
fn g_tilde_tilde_toggles_line_via_reducer() {
    // `g~~` — doubled form: g → AfterG, ~ → AfterOp(ToggleCase), ~ →
    // ApplyOpDouble(ToggleCase, 1) → apply_op_double → toggle case of current line.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "Hello World");
    app.active_editor_mut().jump_cursor(0, 0);

    drive_chars(&mut app, "g~~");

    assert!(app.pending_state.is_none(), "pending must clear after g~~");
    assert!(!app.active_editor().is_chord_pending());

    let line = hjkl_buffer::rope_line_str(&app.active_editor().buffer().rope(), 0);
    assert_eq!(
        line, "hELLO wORLD",
        "g~~ must toggle case of entire line, got {line:?}"
    );
}

#[test]
fn gqq_reflows_line_via_reducer() {
    // `gqq` — doubled form: g → AfterG, q → AfterOp(Reflow), q →
    // ApplyOpDouble(Reflow, 1) → apply_op_double → reflow current line.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "hello world");
    app.active_editor_mut().jump_cursor(0, 0);

    drive_chars(&mut app, "gqq");

    // Reflow with default textwidth (79+) on a short line leaves it as-is.
    assert!(app.pending_state.is_none(), "pending must clear after gqq");
    assert!(!app.active_editor().is_chord_pending());
    // Line should still exist and not be empty.
    let line = hjkl_buffer::rope_line_str(&app.active_editor().buffer().rope(), 0);
    assert!(
        !line.is_empty(),
        "gqq must not delete short line, got {line:?}"
    );
}

#[test]
fn gw_reflows_long_line_to_textwidth_cursor_stable() {
    // `gw$` — reflow line to textwidth but cursor stays at (0, 3).
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "aaa bbb ccc ddd eee fff\n");
    app.active_editor_mut().settings_mut().textwidth = 10;
    app.active_editor_mut().jump_cursor(0, 3);

    drive_chars(&mut app, "gw$");

    assert!(app.pending_state.is_none(), "pending must clear after gw$");
    // Line reflowed — should now be multiple lines.
    let rope = app.active_editor().buffer().rope();
    let line_count = rope.len_lines();
    assert!(
        line_count > 1,
        "gw$ must reflow long line into multiple lines; got {line_count} lines"
    );
    // Cursor must stay at original row 0, col 3.
    let (row, col) = app.active_editor().cursor();
    assert_eq!(row, 0, "gw$ must keep cursor on row 0; got row {row}");
    assert_eq!(col, 3, "gw$ must keep cursor at col 3; got col {col}");
}

#[test]
fn gw_preserves_cursor_when_gq_would_move_it() {
    // Run `gq$` and `gw$` from cursor col 5; assert gw keeps col while gq
    // resets it to 0 (reflow_rows restores cursor to top-of-range col 0).
    let buf = "aaa bbb ccc ddd eee fff\n";
    let tw = 10usize;
    let initial_col = 5usize;

    // --- gq run ---
    let mut app_gq = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app_gq, buf);
    app_gq.active_editor_mut().settings_mut().textwidth = tw;
    app_gq.active_editor_mut().jump_cursor(0, initial_col);
    drive_chars(&mut app_gq, "gq$");
    let (_gq_row, gq_col) = app_gq.active_editor().cursor();

    // --- gw run ---
    let mut app_gw = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app_gw, buf);
    app_gw.active_editor_mut().settings_mut().textwidth = tw;
    app_gw.active_editor_mut().jump_cursor(0, initial_col);
    drive_chars(&mut app_gw, "gw$");
    let (gw_row, gw_col) = app_gw.active_editor().cursor();

    // After gq$ reflow_rows restores cursor to (top, 0) — col 0.
    // After gw$ the cursor stays at original col 5.
    assert_eq!(
        gq_col, 0,
        "gq$ must leave cursor at col 0 (reflow_rows restores to top); got col {gq_col}"
    );
    assert_eq!(gw_row, 0, "gw$ must keep cursor on row 0; got row {gw_row}");
    assert_eq!(
        gw_col, initial_col,
        "gw$ must keep cursor at col {initial_col}; got col {gw_col}"
    );
    // The critical invariant: gw and gq produce different cursor columns.
    assert_ne!(
        gw_col, gq_col,
        "gw$ and gq$ must produce different cursor positions (gw keeps original col)"
    );
}

#[test]
fn gw_follows_character_when_line_wraps() {
    // Cursor at col 20 in "abcdefgh ijklmnopqrstuvwxyz", tw=8.
    // After reflow: line 0 = "abcdefgh", line 1 = "ijklmnopqrstuvwxyz".
    // The char at col 20 was 't'. In line 1: i=0..t=11.
    // gw must move cursor to row 1, col 11 (character-preserving like nvim).
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "abcdefgh ijklmnopqrstuvwxyz\n");
    app.active_editor_mut().settings_mut().textwidth = 8;
    app.active_editor_mut().jump_cursor(0, 20);

    drive_chars(&mut app, "gw$");

    let (row, col) = app.active_editor().cursor();
    // Character 't' moves to row 1, col 11 after the wrap.
    assert_eq!(
        row, 1,
        "gw$ must follow 't' to row 1 after wrap; got row {row}"
    );
    assert_eq!(
        col, 11,
        "gw$ must place cursor at col 11 (position of 't' in row 1); got col {col}"
    );
}

#[test]
fn gww_reflows_current_line_cursor_stable() {
    // `gww` — doubled form: reflows current line but keeps cursor in place.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "aaa bbb ccc ddd eee fff\n");
    app.active_editor_mut().settings_mut().textwidth = 10;
    app.active_editor_mut().jump_cursor(0, 3);

    drive_chars(&mut app, "gww");

    assert!(app.pending_state.is_none(), "pending must clear after gww");
    let rope = app.active_editor().buffer().rope();
    let line_count = rope.len_lines();
    assert!(
        line_count > 1,
        "gww must reflow long line into multiple lines; got {line_count} lines"
    );
    let (row, col) = app.active_editor().cursor();
    assert_eq!(row, 0, "gww must keep cursor on row 0; got {row}");
    assert_eq!(col, 3, "gww must keep cursor at col 3; got {col}");
}

#[test]
fn two_g_uw_uppercases_two_words_via_reducer() {
    // `2gUw` — count carry: 2 is the count_prefix passed into AfterG, then
    // AfterOp(Uppercase, count1:2), then w → ApplyOpMotion(Uppercase,'w', total:2).
    // Engine uppercases 2 words forward.
    //
    // Note: the test helper drive_key does not replicate the event_loop's
    // count-buffering (pending_count). We directly seed AfterG{count:2} to
    // test the count-carry path without plumbing the full event loop.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "hello world foo");
    app.active_editor_mut().jump_cursor(0, 0);

    // Directly seed AfterG with count=2 (simulates 2g in the real event loop).
    app.pending_state = Some(hjkl_vim::PendingState::AfterG { count: 2 });

    // U → 2c-v intercept: AfterOp(Uppercase, count1:2).
    drive_key(&mut app, key(KeyCode::Char('U')));
    assert!(
        matches!(
            app.pending_state,
            Some(hjkl_vim::PendingState::AfterOp {
                op: hjkl_vim::OperatorKind::Uppercase,
                count1: 2,
                ..
            })
        ),
        "2gU must set AfterOp(Uppercase, count1:2), got {:?}",
        app.pending_state
    );
    drive_key(&mut app, key(KeyCode::Char('w')));
    assert!(app.pending_state.is_none(), "pending must clear after 2gUw");

    let line = hjkl_buffer::rope_line_str(&app.active_editor().buffer().rope(), 0);
    // 2gUw should uppercase 2 words from cursor: "HELLO WORLD foo".
    assert!(
        line.starts_with("HELLO WORLD"),
        "2gUw must uppercase first 2 words, got {line:?}"
    );
}

#[test]
fn engine_pending_none_after_g_u_in_reducer_path() {
    // After 2c-v: `gU` must set reducer AfterOp(Uppercase) and leave engine
    // Pending as None (not Pending::Op). This is the key invariant of 2c-v.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "hello world");
    app.active_editor_mut().jump_cursor(0, 0);

    drive_key(&mut app, key(KeyCode::Char('g')));
    drive_key(&mut app, key(KeyCode::Char('U')));

    // Reducer holds AfterOp(Uppercase).
    assert!(
        matches!(
            app.pending_state,
            Some(hjkl_vim::PendingState::AfterOp {
                op: hjkl_vim::OperatorKind::Uppercase,
                ..
            })
        ),
        "gU must set reducer AfterOp(Uppercase), got {:?}",
        app.pending_state
    );
    // Engine must NOT be in any chord-pending state.
    assert!(
        !app.active_editor().is_chord_pending(),
        "engine Pending must be None after 2c-v gU intercept"
    );
}

#[test]
fn visual_g_u_uppercases_selection() {
    // In Visual mode, gU applies directly to the selection via engine FSM.
    // This test verifies that our 2c-v intercept does NOT affect visual-mode
    // gU (which executes inline, not through op-pending).
    //
    // In the real event loop for visual mode: 'g' is intercepted by the trie
    // (BeginPendingAfterG) which sets pending_state=AfterG, then 'U' is NOT
    // handled by the Normal-mode pending_state block (vim_mode=Visual), so it
    // falls through directly to the engine. The engine in visual mode applies
    // Uppercase to the selection when it sees 'g' (Pending::G) then 'U'.
    //
    // In this test we simulate via direct engine handle_key calls (as in the
    // real event loop's visual mode path where trie handles 'g' out-of-band
    // and 'U' reaches the engine directly).
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "hello world");
    app.active_editor_mut().jump_cursor(0, 0);

    // Enter visual mode and select "hello" (5 chars).
    hjkl_vim_tui::handle_key(app.active_editor_mut(), &key(KeyCode::Char('v')));
    for _ in 0..4 {
        hjkl_vim_tui::handle_key(app.active_editor_mut(), &key(KeyCode::Char('l')));
    }
    assert_eq!(
        app.active_editor().vim_mode(),
        hjkl_engine::VimMode::Visual,
        "must be in Visual mode"
    );

    // In visual mode: 'g' goes through engine FSM (pending_state not in visual path),
    // engine sets Pending::G. Then 'U' → engine Pending::G + 'U' → Uppercase selection.
    hjkl_vim_tui::handle_key(app.active_editor_mut(), &key(KeyCode::Char('g')));
    hjkl_vim_tui::handle_key(app.active_editor_mut(), &key(KeyCode::Char('U')));

    // Should be back in Normal mode after visual-mode gU.
    assert_eq!(
        app.active_editor().vim_mode(),
        hjkl_engine::VimMode::Normal,
        "gU in visual must return to Normal mode"
    );

    let line = hjkl_buffer::rope_line_str(&app.active_editor().buffer().rope(), 0);
    assert!(
        line.starts_with("HELLO"),
        "visual gU must uppercase selection 'hello', got {line:?}"
    );
}
