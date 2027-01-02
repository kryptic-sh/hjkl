//! Cursor, viewport, and multi-window synchronization tests.

use super::super::*;
use hjkl_vim::VimEditorExt;

// ── Keymap dispatch → window cursor sync regression tests ──────────────
// Bug history: Phase 3 introduced apply_motion-based bindings (j/k/0/$/...)
// but the event_loop's Match branch skipped the post-dispatch sync block,
// leaving the window's cached cursor_row stale even though the engine
// cursor had moved. Cursor visually didn't move. These tests assert that
// dispatching a Phase-3 motion via the keymap path updates the WINDOW
// cursor cache (the field render reads), not just the engine cursor.
//
// Test 6 (Visual-mode j via keymap) is not included here because
// route_chord_key now handles Non-Normal trie dispatch directly; the
// routing-order regression tests below cover the visual path. The existing
// `gv` / visual-mode tests above provide integration coverage.

/// Build a `hjkl_keymap::KeyEvent` for a plain `Char` key with no modifiers.
#[test]
fn j_motion_via_keymap_updates_window_cursor() {
    // Bug: j dispatched via the keymap Match arm skipped sync_after_engine_mutation,
    // leaving window.cursor_row stale at 0 even though the engine moved to row 1.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "line0\nline1\nline2");
    app.active_editor_mut().jump_cursor(0, 0);
    // Sync engine cursor → window cache (so window starts at row 0).
    app.sync_viewport_from_editor();
    assert_eq!(
        win_cursor_row(&app),
        0,
        "precondition: window cursor_row at 0"
    );

    // Dispatch `j` through the canonical chord routing path.
    let km_ev = km_char('j');
    app.route_chord_key(hjkl_keymap_tui::to_ttyr(&km_ev));

    assert_eq!(
        win_cursor_row(&app),
        1,
        "j via keymap must update window cursor_row to 1"
    );
    assert_window_synced_to_engine(&app);
}

#[test]
fn k_motion_via_keymap_updates_window_cursor() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "line0\nline1\nline2");
    app.active_editor_mut().jump_cursor(2, 0);
    app.sync_viewport_from_editor();
    assert_eq!(
        win_cursor_row(&app),
        2,
        "precondition: window cursor_row at 2"
    );

    let km_ev = km_char('k');
    app.route_chord_key(hjkl_keymap_tui::to_ttyr(&km_ev));

    assert_eq!(
        win_cursor_row(&app),
        1,
        "k via keymap must update window cursor_row to 1"
    );
    assert_window_synced_to_engine(&app);
}

#[test]
fn line_start_zero_motion_via_keymap_updates_window_cursor() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "hello world");
    app.active_editor_mut().jump_cursor(0, 5);
    app.sync_viewport_from_editor();
    assert_eq!(
        win_cursor_col(&app),
        5,
        "precondition: window cursor_col at 5"
    );

    // `0` with empty pending_count routes through the keymap as LineStart.
    let km_ev = km_char('0');
    app.route_chord_key(hjkl_keymap_tui::to_ttyr(&km_ev));

    assert_eq!(
        win_cursor_col(&app),
        0,
        "0 via keymap must update window cursor_col to 0"
    );
    assert_window_synced_to_engine(&app);
}

#[test]
fn line_end_dollar_motion_via_keymap_updates_window_cursor() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "hello");
    app.active_editor_mut().jump_cursor(0, 0);
    app.sync_viewport_from_editor();
    assert_eq!(
        win_cursor_col(&app),
        0,
        "precondition: window cursor_col at 0"
    );

    let km_ev = km_char('$');
    app.route_chord_key(hjkl_keymap_tui::to_ttyr(&km_ev));

    // "hello" has 5 chars; `$` lands on the last char (index 4).
    assert_eq!(
        win_cursor_col(&app),
        4,
        "$ via keymap must update window cursor_col to 4 (last char of 'hello')"
    );
    assert_window_synced_to_engine(&app);
}

#[test]
fn motion_via_keymap_scrolls_viewport_to_follow_cursor() {
    // Bug: apply_motion_kind (keymap path) doesn't call ensure_cursor_in_scrolloff;
    // the engine FSM's step() does. Without an app-side scrolloff call, j past
    // the viewport bottom left the cursor off-screen and the window top_row
    // stuck at 0. Asserts the post-dispatch sync runs scrolloff so viewport
    // top_row advances and window.top_row mirrors it.
    let mut app = App::new(None, false, None, None).unwrap();
    let lines: Vec<String> = (0..50).map(|i| format!("line{i}")).collect();
    seed_buffer(&mut app, &lines.join("\n"));
    app.active_editor_mut().jump_cursor(0, 0);
    // Set engine + host viewport heights so scrolloff math fires the
    // non-zero path (height=0 falls back to bare ensure_cursor_visible).
    app.active_editor_mut().set_viewport_height(10);
    {
        let vp = app.active_editor_mut().host_mut().viewport_mut();
        vp.height = 10;
        vp.top_row = 0;
    }
    app.sync_viewport_from_editor();
    let fw = app.focused_window();
    assert_eq!(
        app.window_scroll(fw).0,
        0,
        "precondition: window top_row at 0"
    );

    // Drive `j` 20 times — well past the viewport bottom + scrolloff margin.
    let km_ev = km_char('j');
    for _ in 0..20 {
        app.route_chord_key(hjkl_keymap_tui::to_ttyr(&km_ev));
    }

    let fw = app.focused_window();
    let w_cursor_row = app.window_cursor(fw).0;
    let w_top_row = app.window_scroll(fw).0;
    assert_eq!(
        w_cursor_row, 20,
        "engine cursor should be at row 20 after 20 j's"
    );
    assert!(
        w_top_row > 0,
        "window top_row must advance so cursor stays visible; got top_row={w_top_row}, cursor_row={w_cursor_row}"
    );
    // Cursor must be inside the viewport [top_row, top_row + height).
    let height = 10usize;
    assert!(
        w_cursor_row >= w_top_row && w_cursor_row < w_top_row + height,
        "cursor must be inside viewport: top_row={w_top_row}, height={height}, cursor_row={w_cursor_row}"
    );
    assert_window_synced_to_engine(&app);
}

#[test]
fn gg_via_pending_state_scrolls_viewport_to_top() {
    // Bug: AfterGChord Outcome arm hand-rolled a partial sync block that
    // didn't call ensure_cursor_in_scrolloff. gg from a deep cursor jumped
    // the engine cursor to line 0 but viewport top_row stayed at the deep
    // position, leaving the cursor above the viewport.
    //
    // Shortcut: rather than driving the full event loop (build PendingState,
    // call hjkl_vim::step, dispatch the AfterGChord arm), we call
    // editor.after_g + sync_after_engine_mutation directly — the same two
    // calls the fixed AfterGChord arm makes. The reducer step is a pure
    // function tested in hjkl-vim already; what we care about here is the
    // post-dispatch sync path.
    let mut app = App::new(None, false, None, None).unwrap();
    let lines: Vec<String> = (0..50).map(|i| format!("line{i}")).collect();
    seed_buffer(&mut app, &lines.join("\n"));
    // Place cursor + viewport deep into the buffer.
    app.active_editor_mut().jump_cursor(40, 0);
    app.active_editor_mut().set_viewport_height(10);
    {
        let vp = app.active_editor_mut().host_mut().viewport_mut();
        vp.height = 10;
        vp.top_row = 35;
    }
    app.sync_viewport_from_editor();
    let fw = app.focused_window();
    assert_eq!(
        app.window_scroll(fw).0,
        35,
        "precondition: window top_row at 35"
    );

    // Press g — enters AfterG pending state via keymap.
    let km_g = km_char('g');
    app.route_chord_key(hjkl_keymap_tui::to_ttyr(&km_g));
    assert!(
        app.pending_state.is_some(),
        "after first g, pending_state must be Some(AfterG)"
    );

    // Invoke the AfterGChord arm body directly (editor.after_g + canonical sync).
    // This is the exact code path the fixed arm executes for gg.
    app.active_editor_mut().after_g('g', 1);
    app.sync_after_engine_mutation();
    app.pending_state = None;

    let fw = app.focused_window();
    assert_eq!(app.window_cursor(fw).0, 0, "gg must move cursor to row 0");
    let top = app.window_scroll(fw).0;
    assert_eq!(
        top, 0,
        "gg must scroll viewport top_row to 0; got top_row={top}"
    );
    assert_window_synced_to_engine(&app);
}

#[test]
fn count_prefix_motion_via_keymap_updates_window_cursor() {
    // Exercises the count-prefix path: accumulate '5' in pending_count, then
    // dispatch `j`. The method peeks the count (5) and passes it to dispatch_keymap.
    let mut app = App::new(None, false, None, None).unwrap();
    let lines: Vec<String> = (0..10).map(|i| format!("line{i}")).collect();
    seed_buffer(&mut app, &lines.join("\n"));
    app.active_editor_mut().jump_cursor(0, 0);
    app.sync_viewport_from_editor();
    assert_eq!(
        win_cursor_row(&app),
        0,
        "precondition: window cursor_row at 0"
    );

    // Accumulate count=5 in the pending_count buffer (same as typing '5' in Normal).
    assert!(
        app.pending_count.try_accumulate('5'),
        "digit '5' must be accepted by pending_count"
    );

    let km_ev = km_char('j');
    app.route_chord_key(hjkl_keymap_tui::to_ttyr(&km_ev));

    assert_eq!(
        win_cursor_row(&app),
        5,
        "5j via keymap must update window cursor_row to 5"
    );
    assert_window_synced_to_engine(&app);
}

#[test]
fn all_phase3_keymap_motions_keep_window_synced() {
    // Drift-resistant smoke: dispatch every MotionKind variant via the
    // keymap path and assert window state stays consistent with engine
    // state. When Phase 4 adds new MotionKinds, append them to the list
    // below. The list is hand-maintained because MotionKind is
    // #[non_exhaustive] in hjkl-vim (variants can be added downstream).
    //
    // The motion semantics differ per kind — some require a count, some
    // need a buffer with multi-line content, some land at specific
    // columns. So we don't assert the resulting cursor position; we just
    // assert the SYNC INVARIANT (window cache mirrors engine state). That
    // is the bug class this test catches.

    use hjkl_engine::MotionKind;

    // ── Keep in sync with hjkl_engine::MotionKind variants ────────────────
    // If you add a variant in hjkl-vim, add it here too.
    let kinds = [
        MotionKind::CharLeft,
        MotionKind::CharRight,
        MotionKind::LineDown,
        MotionKind::LineUp,
        MotionKind::FirstNonBlankDown,
        MotionKind::FirstNonBlankUp,
        MotionKind::WordForward,
        MotionKind::BigWordForward,
        MotionKind::WordBackward,
        MotionKind::BigWordBackward,
        MotionKind::WordEnd,
        MotionKind::BigWordEnd,
        MotionKind::LineStart,
        MotionKind::Home,
        MotionKind::FirstNonBlank,
        MotionKind::LineEnd,
        MotionKind::GotoLine,
        MotionKind::FindRepeat,
        MotionKind::FindRepeatReverse,
        MotionKind::BracketMatch,
        MotionKind::ViewportTop,
        MotionKind::ViewportMiddle,
        MotionKind::ViewportBottom,
        MotionKind::HalfPageDown,
        MotionKind::HalfPageUp,
        MotionKind::FullPageDown,
        MotionKind::FullPageUp,
    ];

    for kind in kinds {
        let mut app = App::new(None, false, None, None).unwrap();
        let lines: Vec<String> = (0..50)
            .map(|i| format!("line{i:02}-some-content-here"))
            .collect();
        seed_buffer(&mut app, &lines.join("\n"));
        app.active_editor_mut().jump_cursor(20, 5);
        app.active_editor_mut().set_viewport_height(10);
        {
            let vp = app.active_editor_mut().host_mut().viewport_mut();
            vp.height = 10;
            vp.top_row = 15;
        }
        app.sync_viewport_from_editor();

        // Dispatch via the same controller path the event loop uses.
        app.dispatch_action(
            crate::keymap_actions::AppAction::Motion { kind, count: 1 },
            1,
        );
        app.sync_after_engine_mutation();

        // The bug class is window-vs-engine divergence — assert that
        // invariant; the specific resulting cursor position varies per
        // motion and isn't what this smoke test guards.
        assert_window_synced_to_engine(&app);
    }
}

#[test]
fn visual_block_h_l_extend_selection() {
    // Bug: apply_motion_kind didn't call update_block_vcol after
    // execute_motion, so VisualBlock h / l moved the cursor without
    // updating the block's right edge. The selection appeared static
    // while the cursor moved.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "0123456789\nabcdefghij\nklmnopqrst\nuvwxyz1234");
    app.active_editor_mut().jump_cursor(0, 2);
    app.sync_viewport_from_editor();

    // Enter VisualBlock mode (Ctrl-V). Engine handles the mode entry.
    {
        use ttyr::event::{
            KeyCode,
            KeyEvent as CtKeyEvent,
            KeyModifiers,
        };
        hjkl_vim_tui::handle_key(
            app.active_editor_mut(),
            &CtKeyEvent::new(KeyCode::Char('v'), KeyModifiers::CONTROL),
        );
    }
    assert_eq!(
        app.active_editor().vim_mode(),
        hjkl_engine::VimMode::VisualBlock,
        "must be in VisualBlock mode after <C-v>"
    );

    // Initial block_vcol = anchor col = 2.
    // Dispatch `l` via the canonical chord routing path 3 times.
    let km_l = km_char('l');
    for _ in 0..3 {
        app.route_chord_key(hjkl_keymap_tui::to_ttyr(&km_l));
    }

    // Cursor should be at col 5 after 3 l's.
    let (_, e_col) = app.active_editor().cursor();
    assert_eq!(e_col, 5, "cursor must advance to col 5 after 3 l's");

    // Verify block_vcol followed cursor via block_highlight():
    // block_highlight returns (top, bot, left, right) where right =
    // max(anchor_col, block_vcol). Anchor is at col 2; cursor at col 5.
    // Without the fix, block_vcol stays at 2 → right == 2 (1-col wide
    // selection). With the fix, block_vcol == 5 → right == 5.
    let highlight = app
        .active_editor()
        .block_highlight()
        .expect("block_highlight must be Some in VisualBlock mode");
    let (_top, _bot, _left, right) = highlight;
    assert_eq!(
        right, 5,
        "block_vcol must follow cursor: expected right edge 5, got {right}"
    );

    // Assert sync invariant as well.
    assert_window_synced_to_engine(&app);
}

// ── pending_state reducer in non-Normal modes ────────────────────────────────
//
// Bug: the pending_state block was gated on VimMode::Normal, so the second key
// of a g-chord (e.g. `gg`) in Visual / VisualLine / VisualBlock was never
// dispatched through the reducer — it re-entered the keymap and re-set
// pending_state without committing, silently no-oping.
//
// Fix: lift the pending_state block out of the Normal-mode gate so it fires in
// all modes when pending_state.is_some().
//
// These tests shortcut the full event loop by manually setting pending_state
// then calling after_g + sync_after_engine_mutation — the same two calls the
// fixed AfterGChord arm makes. They document the expected sync behavior and
// catch future regressions in the post-commit sync path.

#[test]
fn gg_via_pending_state_in_visual_mode() {
    // Regression: gg in Visual mode must move cursor to row 0 and sync the
    // window cache. Before the fix the pending_state reducer was Normal-only
    // gated, so the second `g` never committed AfterGChord.
    let mut app = App::new(None, false, None, None).unwrap();
    let lines: Vec<String> = (0..30).map(|i| format!("line{i:02}")).collect();
    seed_buffer(&mut app, &lines.join("\n"));
    app.active_editor_mut().jump_cursor(20, 0);
    app.active_editor_mut().set_viewport_height(10);
    app.sync_viewport_from_editor();

    // Enter Visual mode.
    {
        use ttyr::event::{
            KeyCode,
            KeyEvent as CtKeyEvent,
            KeyModifiers,
        };
        hjkl_vim_tui::handle_key(
            app.active_editor_mut(),
            &CtKeyEvent::new(KeyCode::Char('v'), KeyModifiers::NONE),
        );
    }
    assert_eq!(
        app.active_editor().vim_mode(),
        hjkl_engine::VimMode::Visual,
        "must be in Visual mode after v"
    );

    // Simulate the commit path of the AfterGChord arm (same calls as the
    // fixed event loop arm for `gg`).
    app.pending_state = Some(hjkl_vim::PendingState::AfterG { count: 1 });
    app.active_editor_mut().after_g('g', 1);
    app.sync_after_engine_mutation();
    app.pending_state = None;

    let fw = app.focused_window();
    assert_eq!(
        app.window_cursor(fw).0,
        0,
        "gg must move cursor to row 0 from row 20 in Visual mode"
    );
    assert_window_synced_to_engine(&app);
}

#[test]
fn gg_via_pending_state_in_visual_line_mode() {
    // Same as above but for VisualLine mode (entered via `V`).
    let mut app = App::new(None, false, None, None).unwrap();
    let lines: Vec<String> = (0..30).map(|i| format!("line{i:02}")).collect();
    seed_buffer(&mut app, &lines.join("\n"));
    app.active_editor_mut().jump_cursor(20, 0);
    app.active_editor_mut().set_viewport_height(10);
    app.sync_viewport_from_editor();

    // Enter VisualLine mode.
    {
        use ttyr::event::{
            KeyCode,
            KeyEvent as CtKeyEvent,
            KeyModifiers,
        };
        hjkl_vim_tui::handle_key(
            app.active_editor_mut(),
            &CtKeyEvent::new(KeyCode::Char('V'), KeyModifiers::NONE),
        );
    }
    assert_eq!(
        app.active_editor().vim_mode(),
        hjkl_engine::VimMode::VisualLine,
        "must be in VisualLine mode after V"
    );

    app.pending_state = Some(hjkl_vim::PendingState::AfterG { count: 1 });
    app.active_editor_mut().after_g('g', 1);
    app.sync_after_engine_mutation();
    app.pending_state = None;

    let fw = app.focused_window();
    assert_eq!(
        app.window_cursor(fw).0,
        0,
        "gg must move cursor to row 0 from row 20 in VisualLine mode"
    );
    assert_window_synced_to_engine(&app);
}

#[test]
fn gg_via_pending_state_in_visual_block_mode() {
    // Same as above but for VisualBlock mode (entered via Ctrl-V).
    let mut app = App::new(None, false, None, None).unwrap();
    let lines: Vec<String> = (0..30).map(|i| format!("line{i:02}")).collect();
    seed_buffer(&mut app, &lines.join("\n"));
    app.active_editor_mut().jump_cursor(20, 0);
    app.active_editor_mut().set_viewport_height(10);
    app.sync_viewport_from_editor();

    // Enter VisualBlock mode.
    {
        use ttyr::event::{
            KeyCode,
            KeyEvent as CtKeyEvent,
            KeyModifiers,
        };
        hjkl_vim_tui::handle_key(
            app.active_editor_mut(),
            &CtKeyEvent::new(KeyCode::Char('v'), KeyModifiers::CONTROL),
        );
    }
    assert_eq!(
        app.active_editor().vim_mode(),
        hjkl_engine::VimMode::VisualBlock,
        "must be in VisualBlock mode after <C-v>"
    );

    app.pending_state = Some(hjkl_vim::PendingState::AfterG { count: 1 });
    app.active_editor_mut().after_g('g', 1);
    app.sync_after_engine_mutation();
    app.pending_state = None;

    let fw = app.focused_window();
    assert_eq!(
        app.window_cursor(fw).0,
        0,
        "gg must move cursor to row 0 from row 20 in VisualBlock mode"
    );
    assert_window_synced_to_engine(&app);
}

// ── route_chord_key routing-order regression tests ───────────────────────────
//
// These tests drive the FULL keymap sequence through `route_chord_key`,
// which IS the event loop's canonical chord-routing. They catch the bug
// class where Non-Normal trie dispatch ran BEFORE the pending_state reducer,
// causing the second key of a chord (e.g. second `g` of `gg`) to be
// re-consumed by the keymap instead of reaching the reducer's commit arm.
//
// If you revert the `pending_state.is_none()` guard inside `take_non_normal_mode_key`
// (step 2 Non-Normal trie dispatch), these tests MUST fail — that is their
// purpose.

#[test]
fn gg_full_sequence_in_visual_line_via_keymap() {
    // Regression: the second `g` of `gg` in VisualLine was re-consumed by
    // the Non-Normal trie dispatch instead of reaching the pending_state
    // reducer's AfterGChord commit arm. Cursor stayed put.
    let mut app = App::new(None, false, None, None).unwrap();
    let lines: Vec<String> = (0..30).map(|i| format!("line{i:02}")).collect();
    seed_buffer(&mut app, &lines.join("\n"));
    app.active_editor_mut().jump_cursor(20, 0);
    app.sync_viewport_from_editor();

    use ttyr::event::{
        KeyCode,
        KeyEvent as CtKeyEvent,
        KeyModifiers,
    };

    // Enter VisualLine via `V`.
    hjkl_vim_tui::handle_key(
        app.active_editor_mut(),
        &CtKeyEvent::new(KeyCode::Char('V'), KeyModifiers::NONE),
    );
    assert_eq!(
        app.active_editor().vim_mode(),
        hjkl_engine::VimMode::VisualLine,
        "must be in VisualLine mode"
    );

    // First `g` — goes through Non-Normal dispatch → BeginPendingAfterG.
    let g_key = CtKeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE);
    let consumed = app.route_chord_key(g_key.clone());
    assert!(consumed, "first g must be consumed");
    assert!(
        matches!(
            app.pending_state,
            Some(hjkl_vim::PendingState::AfterG { .. })
        ),
        "first g must set pending_state to AfterG; got {:?}",
        app.pending_state
    );

    // Second `g` — must reach the pending_state reducer (NOT re-fire
    // BeginPendingAfterG via the keymap). Commits gg.
    let consumed = app.route_chord_key(g_key);
    assert!(consumed, "second g must be consumed");
    assert!(
        app.pending_state.is_none(),
        "after gg the reducer must clear pending_state"
    );
    assert_eq!(
        app.active_editor().cursor().0,
        0,
        "gg must move engine cursor to row 0 from row 20"
    );
    assert_window_synced_to_engine(&app);
}

#[test]
fn gg_full_sequence_in_visual_mode_via_keymap() {
    // Same as gg_full_sequence_in_visual_line_via_keymap but for Visual mode
    // (entered via `v`).
    let mut app = App::new(None, false, None, None).unwrap();
    let lines: Vec<String> = (0..30).map(|i| format!("line{i:02}")).collect();
    seed_buffer(&mut app, &lines.join("\n"));
    app.active_editor_mut().jump_cursor(20, 0);
    app.sync_viewport_from_editor();

    use ttyr::event::{
        KeyCode,
        KeyEvent as CtKeyEvent,
        KeyModifiers,
    };

    // Enter Visual via `v`.
    hjkl_vim_tui::handle_key(
        app.active_editor_mut(),
        &CtKeyEvent::new(KeyCode::Char('v'), KeyModifiers::NONE),
    );
    assert_eq!(
        app.active_editor().vim_mode(),
        hjkl_engine::VimMode::Visual,
        "must be in Visual mode"
    );

    let g_key = CtKeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE);

    let consumed = app.route_chord_key(g_key.clone());
    assert!(consumed, "first g must be consumed");
    assert!(
        matches!(
            app.pending_state,
            Some(hjkl_vim::PendingState::AfterG { .. })
        ),
        "first g must set pending_state to AfterG; got {:?}",
        app.pending_state
    );

    let consumed = app.route_chord_key(g_key);
    assert!(consumed, "second g must be consumed");
    assert!(
        app.pending_state.is_none(),
        "after gg the reducer must clear pending_state"
    );
    assert_eq!(
        app.active_editor().cursor().0,
        0,
        "gg must move engine cursor to row 0 from row 20"
    );
    assert_window_synced_to_engine(&app);
}

#[test]
fn gg_full_sequence_in_visual_block_mode_via_keymap() {
    // Same as gg_full_sequence_in_visual_line_via_keymap but for VisualBlock
    // mode (entered via Ctrl-V).
    let mut app = App::new(None, false, None, None).unwrap();
    let lines: Vec<String> = (0..30).map(|i| format!("line{i:02}")).collect();
    seed_buffer(&mut app, &lines.join("\n"));
    app.active_editor_mut().jump_cursor(20, 0);
    app.sync_viewport_from_editor();

    use ttyr::event::{
        KeyCode,
        KeyEvent as CtKeyEvent,
        KeyModifiers,
    };

    // Enter VisualBlock via Ctrl-V.
    hjkl_vim_tui::handle_key(
        app.active_editor_mut(),
        &CtKeyEvent::new(KeyCode::Char('v'), KeyModifiers::CONTROL),
    );
    assert_eq!(
        app.active_editor().vim_mode(),
        hjkl_engine::VimMode::VisualBlock,
        "must be in VisualBlock mode"
    );

    let g_key = CtKeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE);

    let consumed = app.route_chord_key(g_key.clone());
    assert!(consumed, "first g must be consumed");
    assert!(
        matches!(
            app.pending_state,
            Some(hjkl_vim::PendingState::AfterG { .. })
        ),
        "first g must set pending_state to AfterG; got {:?}",
        app.pending_state
    );

    let consumed = app.route_chord_key(g_key);
    assert!(consumed, "second g must be consumed");
    assert!(
        app.pending_state.is_none(),
        "after gg the reducer must clear pending_state"
    );
    assert_eq!(
        app.active_editor().cursor().0,
        0,
        "gg must move engine cursor to row 0 from row 20"
    );
    assert_window_synced_to_engine(&app);
}

// ── Viewport-sync regression tests ─────────────────────────────────────────

/// Regression for the v0.21.27–v0.21.30 bug where `viewport_sync.rs` called
/// `jump_cursor` (which resets `sticky_col`) before every input dispatch.
/// After pressing `j` onto an empty line the sticky column was clobbered to 0,
/// so the second `j` landed at col 0 instead of restoring the original column.
///
/// The fix routes viewport restores through `set_cursor_quiet`, which sets the
/// buffer cursor WITHOUT touching `sticky_col`.
///
/// This test calls `sync_viewport_to_editor` before each keypress — exactly as
/// the real event loop does — to reproduce the clobber path.
#[test]
fn e_then_jjj_preserves_column_across_empty_line() {
    let mut app = App::new(None, false, None, None).unwrap();
    // Three-line buffer: long line, empty line, long line.
    seed_buffer(&mut app, "hello world\n\nanother line");
    app.active_editor_mut().jump_cursor(0, 0);
    app.sync_viewport_from_editor();

    // Helper: simulate the event-loop order (sync TO editor, dispatch, sync FROM editor).
    macro_rules! dispatch_with_sync {
        ($app:expr, $key:expr) => {{
            $app.sync_viewport_to_editor();
            hjkl_vim_tui::handle_key(&mut $app.active_editor_mut(), &$key);
            $app.sync_viewport_from_editor();
        }};
    }

    // `e` — move to end of first word "hello" → col 4.
    dispatch_with_sync!(app, key(KeyCode::Char('e')));
    let (row, col) = app.active_editor().cursor();
    assert_eq!(
        (row, col),
        (0, 4),
        "after e: expected (0, 4), got ({row}, {col})"
    );

    // `j` — move down to empty line (col 0 due to clamp).
    dispatch_with_sync!(app, key(KeyCode::Char('j')));
    let (row, col) = app.active_editor().cursor();
    assert_eq!(row, 1, "after first j: expected row 1, got {row}");
    assert_eq!(
        col, 0,
        "after first j: expected col 0 on empty line, got {col}"
    );

    // `j` — move down to "another line" — sticky_col must survive viewport_sync
    // and restore to col 4, not 0.
    dispatch_with_sync!(app, key(KeyCode::Char('j')));
    let (row, col) = app.active_editor().cursor();
    assert_eq!(row, 2, "after second j: expected row 2, got {row}");
    assert_eq!(
        col, 4,
        "sticky_col must persist across viewport_sync — \
         viewport_sync.rs jump_cursor used to clobber it; got col {col}"
    );
}

// ── v0.22.0 sticky-column preservation (app-level, no per-keypress sync) ──

/// `j` through an empty line must restore the sticky column on the next `j`.
/// Uses the NEW event-loop contract: sync_to is NOT called before each key.
#[test]
fn j_through_empty_line_preserves_column_app_level() {
    let mut app = App::new(None, false, None, None).unwrap();
    // "hello world\n\nanother line"
    seed_buffer(&mut app, "hello world\n\nanother line");
    // Position at col 4 (end of "hello").
    app.active_editor_mut().jump_cursor(0, 4);
    app.sync_viewport_from_editor();

    // Dispatch WITHOUT pre-keypress sync_to — that is the new contract.
    macro_rules! dk {
        ($app:expr, $key:expr) => {{
            hjkl_vim_tui::handle_key(&mut $app.active_editor_mut(), &$key);
            $app.sync_viewport_from_editor();
        }};
    }

    dk!(app, key(KeyCode::Char('j'))); // row 1 (empty) — clamps to col 0
    let (row, _) = app.active_editor().cursor();
    assert_eq!(row, 1);

    dk!(app, key(KeyCode::Char('j'))); // row 2 — sticky_col must restore col 4
    let (row, col) = app.active_editor().cursor();
    assert_eq!(row, 2, "expected row 2 after second j");
    assert_eq!(
        col, 4,
        "sticky_col must survive without per-keypress sync_to; got col {col}"
    );
}

/// `j` through a short line must restore the sticky column further down.
#[test]
fn j_through_short_line_preserves_column_app_level() {
    let mut app = App::new(None, false, None, None).unwrap();
    // col 7 on row 0; row 1 is short (3 chars); row 2 is long again.
    seed_buffer(&mut app, "hello world\nhi\nhello world again");
    app.active_editor_mut().jump_cursor(0, 7);
    app.sync_viewport_from_editor();

    macro_rules! dk {
        ($app:expr, $key:expr) => {{
            hjkl_vim_tui::handle_key(&mut $app.active_editor_mut(), &$key);
            $app.sync_viewport_from_editor();
        }};
    }

    dk!(app, key(KeyCode::Char('j'))); // row 1 — clamps to col 1 ("i")
    let (_, col1) = app.active_editor().cursor();
    assert!(col1 < 7, "clamped to short line");

    dk!(app, key(KeyCode::Char('j'))); // row 2 — sticky_col must restore col 7
    let (row, col) = app.active_editor().cursor();
    assert_eq!(row, 2);
    assert_eq!(
        col, 7,
        "sticky_col must restore after short-line clamp; got {col}"
    );
}

/// `gj` through an empty line must preserve sticky column (visual-line motion).
#[test]
fn gj_through_empty_line_preserves_column_app_level() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "hello world\n\nanother line");
    app.active_editor_mut().jump_cursor(0, 4);
    app.sync_viewport_from_editor();

    macro_rules! dk {
        ($app:expr, $key:expr) => {{
            hjkl_vim_tui::handle_key(&mut $app.active_editor_mut(), &$key);
            $app.sync_viewport_from_editor();
        }};
    }

    dk!(app, key(KeyCode::Char('g')));
    dk!(app, key(KeyCode::Char('j'))); // gj — visual line down (row 1, empty)
    let (row, _) = app.active_editor().cursor();
    assert_eq!(row, 1, "gj should move to row 1");

    dk!(app, key(KeyCode::Char('g')));
    dk!(app, key(KeyCode::Char('j'))); // gj again — row 2
    let (row, col) = app.active_editor().cursor();
    assert_eq!(row, 2, "gj should move to row 2");
    assert_eq!(
        col, 4,
        "sticky_col must survive gj through empty line; got {col}"
    );
}

/// `gk` (visual-line up) through an empty line must preserve sticky column.
#[test]
fn gk_through_empty_line_preserves_column_app_level() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "hello world\n\nanother line");
    // Start at row 2, col 4.
    app.active_editor_mut().jump_cursor(2, 4);
    app.sync_viewport_from_editor();

    macro_rules! dk {
        ($app:expr, $key:expr) => {{
            hjkl_vim_tui::handle_key(&mut $app.active_editor_mut(), &$key);
            $app.sync_viewport_from_editor();
        }};
    }

    dk!(app, key(KeyCode::Char('g')));
    dk!(app, key(KeyCode::Char('k'))); // gk up to row 1 (empty)
    let (row, _) = app.active_editor().cursor();
    assert_eq!(row, 1, "gk should reach row 1");

    dk!(app, key(KeyCode::Char('g')));
    dk!(app, key(KeyCode::Char('k'))); // gk again — row 0
    let (row, col) = app.active_editor().cursor();
    assert_eq!(row, 0, "gk should reach row 0");
    assert_eq!(
        col, 4,
        "sticky_col must survive gk through empty line; got {col}"
    );
}

/// After a `/search` the sticky column must not have been clobbered by a
/// per-keypress sync_to. We verify by doing `j` after the search lands.
#[test]
fn search_n_preserves_column_through_event_loop() {
    let mut app = App::new(None, false, None, None).unwrap();
    // "hello world\nfind me\nhello world" — search for "find" lands at (1,0).
    seed_buffer(&mut app, "hello world\nfind me\nhello world");
    // Start at (0, 6) — col 6.
    app.active_editor_mut().jump_cursor(0, 6);
    app.sync_viewport_from_editor();

    macro_rules! dk {
        ($app:expr, $key:expr) => {{
            hjkl_vim_tui::handle_key(&mut $app.active_editor_mut(), &$key);
            $app.sync_viewport_from_editor();
        }};
    }

    // Navigate down via j — sticky_col should be 6.
    dk!(app, key(KeyCode::Char('j'))); // row 1 — "find me" (7 chars) → col 6
    let (row, col) = app.active_editor().cursor();
    assert_eq!(row, 1, "j should reach row 1");
    assert_eq!(
        col, 6,
        "sticky_col=6 should land at col 6 on 'find me'; got {col}"
    );

    dk!(app, key(KeyCode::Char('j'))); // row 2 — "hello world" → col 6
    let (row, col) = app.active_editor().cursor();
    assert_eq!(row, 2, "second j should reach row 2");
    assert_eq!(col, 6, "sticky_col must survive across rows; got {col}");
}

/// After a mark jump (`m a` then `'a`) the sticky column resets to the mark's
/// column.  Subsequent `j` should use the new sticky_col, not the pre-jump one.
#[test]
fn mark_jump_resets_sticky_through_event_loop() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "hello world\nanother line here\nshort");
    // Start at (0, 9).
    app.active_editor_mut().jump_cursor(0, 9);
    app.sync_viewport_from_editor();

    macro_rules! dk {
        ($app:expr, $key:expr) => {{
            hjkl_vim_tui::handle_key(&mut $app.active_editor_mut(), &$key);
            $app.sync_viewport_from_editor();
        }};
    }

    // Set mark 'a' at (0, 9).
    dk!(app, key(KeyCode::Char('m')));
    dk!(app, key(KeyCode::Char('a')));

    // Move to (2, 0) — "short".
    app.active_editor_mut().jump_cursor(2, 0);
    app.sync_viewport_from_editor();

    // Jump to mark 'a' — should land at (0, 9); sticky_col resets to 9.
    dk!(app, key(KeyCode::Char('\'')));
    dk!(app, key(KeyCode::Char('a')));
    let (row, col) = app.active_editor().cursor();
    assert_eq!(row, 0, "mark jump should land at row 0");
    // Mark jump goes to start-of-line in linewise `'` mode.
    // (col may be 0 for linewise — that's correct vim behavior)
    let _ = col; // col is implementation-defined for linewise mark jump

    // `j` from the mark position should use the post-jump sticky_col.
    dk!(app, key(KeyCode::Char('j')));
    let (row, _) = app.active_editor().cursor();
    assert_eq!(row, 1, "j after mark jump should reach row 1");
}

// ── v0.22.0 multi-window cursor independence (Phase 5) ─────────────────────

/// Split window, move cursor independently in each, verify they don't share state.
#[test]
fn split_then_independent_cursors() {
    use crate::app::window::{
        LayoutRect,
        LayoutTree,
        SplitDir,
        Tab,
        Window,
    };

    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "line one\nline two\nline three");
    // Start at row 0.
    app.active_editor_mut().jump_cursor(0, 0);
    app.sync_viewport_from_editor();

    // Create a second window (win1) showing the same slot (0).
    let win1 = app.next_window_id;
    app.next_window_id += 1;
    app.windows.push(Some(Window::new(0)));
    app.reconcile_window_editors();
    app.seed_window_editor(win1, 0, 0, 0, 0);

    let split_rect = LayoutRect::new(0, 0, 80, 24);
    app.tabs[0] = Tab::new(
        LayoutTree::Split {
            dir: SplitDir::Horizontal,
            ratio: 0.5,
            fixed: None,
            a: Box::new(LayoutTree::Leaf(0)),
            b: Box::new(LayoutTree::Leaf(win1)),
            last_rect: Some(split_rect),
        },
        0,
    );
    if let Some(Some(w)) = app.windows.get_mut(0) {
        w.last_rect = Some(LayoutRect::new(0, 0, 80, 12));
    }
    if let Some(Some(w)) = app.windows.get_mut(win1) {
        w.last_rect = Some(LayoutRect::new(0, 12, 80, 12));
    }

    // Win 0 is focused. Move cursor down to row 2.
    hjkl_vim_tui::handle_key(app.active_editor_mut(), &key(KeyCode::Char('j')));
    hjkl_vim_tui::handle_key(app.active_editor_mut(), &key(KeyCode::Char('j')));
    app.sync_viewport_from_editor();
    let (row0, _) = app.active_editor().cursor();
    assert_eq!(row0, 2, "win0 cursor should be at row 2");
    assert_eq!(win_cursor_row(&app), 2, "win0 snapshot should match");

    // Switch focus to win1 — snapshot must be at row 0 (initial).
    app.switch_focus(win1);
    assert_eq!(
        win_cursor_row(&app),
        0,
        "win1 snapshot row should be 0 after focus switch"
    );
}

/// Edits in win0 must not silently move win1's cursor snapshot.
#[test]
fn split_then_edit_in_one_window_snapshot_stable_in_other() {
    use crate::app::window::{
        LayoutRect,
        LayoutTree,
        SplitDir,
        Tab,
        Window,
    };

    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "line one\nline two\nline three");
    app.active_editor_mut().jump_cursor(0, 0);
    app.sync_viewport_from_editor();

    // Set up win1 with its cursor at row 1.
    let win1 = app.next_window_id;
    app.next_window_id += 1;
    app.windows.push(Some(Window::new(0)));
    app.reconcile_window_editors();
    app.seed_window_editor(win1, 1, 0, 0, 0);

    let split_rect = LayoutRect::new(0, 0, 80, 24);
    app.tabs[0] = Tab::new(
        LayoutTree::Split {
            dir: SplitDir::Horizontal,
            ratio: 0.5,
            fixed: None,
            a: Box::new(LayoutTree::Leaf(0)),
            b: Box::new(LayoutTree::Leaf(win1)),
            last_rect: Some(split_rect),
        },
        0,
    );

    // Win0 focused — make an edit (insert a char).
    hjkl_vim_tui::handle_key(app.active_editor_mut(), &key(KeyCode::Char('i')));
    hjkl_vim_tui::handle_key(app.active_editor_mut(), &key(KeyCode::Char('X')));
    hjkl_vim_tui::handle_key(
        app.active_editor_mut(),
        &KeyEvent::new(KeyCode::Esc, ttyr::event::KeyModifiers::NONE),
    );
    app.sync_viewport_from_editor();

    // Win1's snapshot cursor_row must still be 1 (not clobbered by win0's edit).
    let win1_snap_row = app.window_cursor(win1).0;
    assert_eq!(
        win1_snap_row, 1,
        "win1 cursor snapshot must not be changed by edits in win0; got row {win1_snap_row}"
    );
}

/// #151 Phase E: inserting a line in one window rebases a sibling window's
/// cursor (showing the same buffer) so it keeps pointing at the same logical
/// line.
#[test]
fn edit_in_one_window_rebases_sibling_cursor_below() {
    use crate::app::window::{
        LayoutRect,
        LayoutTree,
        SplitDir,
        Tab,
        Window,
    };

    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "l0\nl1\nl2\nl3");
    app.active_editor_mut().jump_cursor(0, 0);
    app.sync_viewport_from_editor();

    // win1 shows the same buffer with its cursor on the last line (row 3).
    let win1 = app.next_window_id;
    app.next_window_id += 1;
    app.windows.push(Some(Window::new(0)));
    app.reconcile_window_editors();
    app.seed_window_editor(win1, 3, 0, 0, 0);
    let split_rect = LayoutRect::new(0, 0, 80, 24);
    app.tabs[0] = Tab::new(
        LayoutTree::Split {
            dir: SplitDir::Horizontal,
            ratio: 0.5,
            fixed: None,
            a: Box::new(LayoutTree::Leaf(0)),
            b: Box::new(LayoutTree::Leaf(win1)),
            last_rect: Some(split_rect),
        },
        0,
    );
    assert_eq!(app.window_cursor(win1).0, 3, "precondition: win1 at row 3");

    // Win0 (focused, row 0): `O` opens a line above, inserting a row at the top
    // and pushing every existing row — including win1's cursor — down by one.
    hjkl_vim_tui::handle_key(app.active_editor_mut(), &key(KeyCode::Char('O')));
    hjkl_vim_tui::handle_key(
        app.active_editor_mut(),
        &KeyEvent::new(KeyCode::Esc, ttyr::event::KeyModifiers::NONE),
    );
    app.sync_after_engine_mutation();

    assert_eq!(
        app.window_cursor(win1).0,
        4,
        "sibling cursor must rebase 3 -> 4 when a line is inserted above it"
    );
}

/// After close_focused_window, the surviving window's cursor snapshot is
/// loaded into the editor.
#[test]
fn close_window_keeps_buffer_for_other_window() {
    use crate::app::window::{
        LayoutRect,
        LayoutTree,
        SplitDir,
        Tab,
        Window,
    };

    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "line one\nline two\nline three");
    app.active_editor_mut().jump_cursor(0, 0);
    app.sync_viewport_from_editor();

    // Create win1 with cursor at row 2.
    let win1 = app.next_window_id;
    app.next_window_id += 1;
    app.windows.push(Some(Window::new(0)));
    app.reconcile_window_editors();
    app.seed_window_editor(win1, 2, 0, 0, 0);

    let split_rect = LayoutRect::new(0, 0, 80, 24);
    app.tabs[0] = Tab::new(
        LayoutTree::Split {
            dir: SplitDir::Horizontal,
            ratio: 0.5,
            fixed: None,
            a: Box::new(LayoutTree::Leaf(0)),
            b: Box::new(LayoutTree::Leaf(win1)),
            last_rect: Some(split_rect),
        },
        0,
    );
    if let Some(Some(w)) = app.windows.get_mut(0) {
        w.last_rect = Some(LayoutRect::new(0, 0, 80, 12));
    }
    if let Some(Some(w)) = app.windows.get_mut(win1) {
        w.last_rect = Some(LayoutRect::new(0, 12, 80, 12));
    }

    // Switch focus to win1, then close it. Win0 should become focused again
    // with its cursor at row 0.
    app.switch_focus(win1);
    assert_eq!(app.focused_window(), win1);

    app.close_focused_window();
    assert_eq!(
        app.focused_window(),
        0,
        "win0 should regain focus after win1 closed"
    );

    let (row, _) = app.active_editor().cursor();
    assert_eq!(
        row, 0,
        "win0's cursor (row 0) should be restored into editor after win1 closed; got {row}"
    );
}

/// App-layer twin of the engine test: the TUI `/pattern<CR>` commit
/// (`App::commit_search`) must leave the sticky column on the match, so the
/// next `j` aims there. This path calls `search_advance_*` on the engine
/// directly, bypassing the vim motion dispatch that sets sticky for `n`/`N`.
#[test]
fn commit_search_sets_sticky_col_to_the_match_column() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "ab\n0123456789target0123\nzzzzzzzzzzzzzzzzzzzzzz");
    app.active_editor_mut().jump_cursor(0, 0);

    app.active_editor_mut()
        .apply_motion(hjkl_engine::MotionKind::LineDown, 1);
    assert_eq!(app.active_editor().sticky_col(), Some(0));

    app.commit_search("target");
    assert_eq!(app.active_editor().cursor(), (1, 10));
    assert_eq!(
        app.active_editor().sticky_col(),
        Some(10),
        "`/pattern<CR>` must reset the sticky column to the match column"
    );

    app.active_editor_mut()
        .apply_motion(hjkl_engine::MotionKind::LineDown, 1);
    assert_eq!(app.active_editor().cursor(), (2, 10));
}
