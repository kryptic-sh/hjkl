//! Runtime keymap, `:map` command handler, and key-sequence parsing tests.

use super::super::*;
use crate::app::event_loop::KeyOutcome;
use hjkl_engine::Query;

// ── Runtime map tests ──────────────────────────────────────────────────

#[test]
fn runtime_nmap_registers_on_trie_and_fires() {
    // `:nmap x y` — trie should consume 'x' (returns true / consumed)
    // and replay 'y' to the engine (recursive = true but y has no binding).
    // In Normal mode, 'y' (yank) goes to the engine — no crash, no panic.
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("nmap x y");
    assert!(
        !app.user_keymap_records.is_empty(),
        "record should be stored after nmap"
    );

    use hjkl_keymap::{
        KeyCode as KmCode,
        KeyEvent as KmEvent,
        KeyModifiers as KmMods,
    };
    use hjkl_vim::Mode;
    let km_ev = KmEvent::new(KmCode::Char('x'), KmMods::NONE);
    let mut replay = Vec::new();
    let consumed =
        app.dispatch_keymap_in_mode(km_ev, 1, &mut replay, Mode::Normal, Origin::Internal);
    assert!(consumed, "nmap x should match and be consumed by trie");
    // After recursive replay of 'y' to Normal-mode trie (unbound → engine):
    // no crash and replay is empty (consumed via engine path).
    assert!(
        replay.is_empty(),
        "x consumed by trie, replay should be empty"
    );
}

#[test]
fn noremap_does_not_recurse_through_trie() {
    // `:nnoremap a b` + `:nmap b y` — dispatching 'a' should replay 'b' directly
    // to the engine WITHOUT going through the trie, so 'b' binding is NOT fired.
    // Observable: the buffer receives a raw 'b' keypress in Normal mode (engine
    // treats it as "go to start of previous word" — no crash, no panic).
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("nmap b y"); // recursive binding for b
    app.dispatch_ex("nnoremap a b"); // non-recursive: a → b raw

    use hjkl_keymap::{
        KeyCode as KmCode,
        KeyEvent as KmEvent,
        KeyModifiers as KmMods,
    };
    use hjkl_vim::Mode;
    let km_ev = KmEvent::new(KmCode::Char('a'), KmMods::NONE);
    let mut replay = Vec::new();
    let consumed =
        app.dispatch_keymap_in_mode(km_ev, 1, &mut replay, Mode::Normal, Origin::Internal);
    assert!(consumed, "nnoremap a should match");
    // Non-recursive: b goes straight to engine, not back through trie.
    // 'b' binding (nmap b y) must NOT fire a second Replay; engine just
    // moves the cursor or is a no-op. No panic = success.
}

#[test]
fn imap_jj_enters_normal_mode() {
    // `:imap jj <Esc>` — feed two 'j' keys through the trie in Insert mode.
    // First 'j' should be Pending; second should match and send Esc to engine.
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("imap jj <Esc>");
    // Enter insert mode.
    hjkl_vim_tui::handle_key(app.active_editor_mut(), &key(KeyCode::Char('i')));
    assert_eq!(app.active_editor().vim_mode(), VimMode::Insert);

    use hjkl_keymap::{
        KeyCode as KmCode,
        KeyEvent as KmEvent,
        KeyModifiers as KmMods,
    };
    use hjkl_vim::Mode;
    let j_ev = KmEvent::new(KmCode::Char('j'), KmMods::NONE);
    let mut replay = Vec::new();

    // First 'j' — should be Pending.
    let consumed =
        app.dispatch_keymap_in_mode(j_ev, 1, &mut replay, Mode::Insert, Origin::Internal);
    assert!(
        consumed,
        "first j should be pending (chord not yet complete)"
    );
    assert_eq!(app.active_editor().vim_mode(), VimMode::Insert);

    // Second 'j' — should match and produce Replay{<Esc>}.
    let consumed =
        app.dispatch_keymap_in_mode(j_ev, 1, &mut replay, Mode::Insert, Origin::Internal);
    assert!(consumed, "second j should match imap jj");
    assert_eq!(
        app.active_editor().vim_mode(),
        VimMode::Normal,
        "imap jj <Esc> should leave Insert mode"
    );
}

#[test]
fn list_user_maps_excludes_builtin_chords() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("nmap a b");
    app.dispatch_ex("imap c d");
    // `:nmap` (no rhs) lists Normal-mode user maps only.
    app.dispatch_ex("nmap");
    let popup_content = app.info_popup.as_ref().map_or("", |p| p.content.as_str());
    assert!(
        popup_content.contains('a'),
        "should list `a` Normal mapping"
    );
    // leader+f is a built-in; it must not appear in user map listing.
    assert!(
        !popup_content.contains("<leader>f"),
        "must not list built-in <leader>f"
    );
    // 'c' is imap — not in nmap listing.
    assert!(
        !popup_content.contains('c'),
        "imap c must not appear in nmap list"
    );

    // Now list imap separately.
    app.dispatch_ex("imap");
    let popup = app.info_popup.as_ref().map_or("", |p| p.content.as_str());
    assert!(popup.contains('c'), "imap listing should contain `c`");
}

#[test]
fn cyclic_recursive_map_bails_without_stack_overflow() {
    // `:nmap a a` is a vertical cycle: feeding 'a' matches Replay{[a]},
    // which dispatches feed('a') again, ad infinitum. The replay_depth
    // guard must catch this before the call stack overflows. We assert
    // that dispatch completes (no SIGSEGV) and an E223 status appears.
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("nmap a a");

    use hjkl_keymap::{
        KeyCode as KmCode,
        KeyEvent as KmEvent,
        KeyModifiers as KmMods,
    };
    use hjkl_vim::Mode;
    let km_ev = KmEvent::new(KmCode::Char('a'), KmMods::NONE);
    let mut replay = Vec::new();
    let consumed =
        app.dispatch_keymap_in_mode(km_ev, 1, &mut replay, Mode::Normal, Origin::Internal);
    assert!(consumed, "nmap a should match and consume");
    let msg = app.bus.last_body_or_empty().to_string();
    assert!(
        msg.contains("E223"),
        "expected E223 recursive-mapping error, got: {msg:?}"
    );
    // replay_depth must unwind back to 0 after the bail.
    assert_eq!(
        app.replay_depth, 0,
        "replay_depth must return to 0 after cycle bail"
    );
}

#[test]
fn unmap_removes_from_trie() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("nmap a b");
    app.dispatch_ex("nunmap a");

    use hjkl_keymap::{
        KeyCode as KmCode,
        KeyEvent as KmEvent,
        KeyModifiers as KmMods,
    };
    use hjkl_vim::Mode;
    let km_ev = KmEvent::new(KmCode::Char('a'), KmMods::NONE);
    let mut replay = Vec::new();
    let consumed =
        app.dispatch_keymap_in_mode(km_ev, 1, &mut replay, Mode::Normal, Origin::Internal);
    assert!(!consumed, "unmapped `a` should be unbound");
    assert_eq!(replay.len(), 1, "unbound key should be in replay");
}

// ── Phase 4d1: extracted handler smoke tests ────────────────────────────

#[test]
fn colon_nmap_via_extracted_handler() {
    // dispatch_ex("nmap <leader>x :w<CR>") must store the binding in
    // app_keymap and add a UserKeymapRecord.
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("nmap <leader>x :w<CR>");
    assert!(
        !app.user_keymap_records.is_empty(),
        "record should be stored after nmap via extracted handler"
    );
    // Verify the trie picked it up: build the leader+x chord and look it up.
    use hjkl_keymap::{
        KeyCode as KmCode,
        KeyEvent as KmEvent,
        KeyModifiers as KmMods,
    };
    use hjkl_vim::Mode;
    let leader = app.config.editor.leader;
    let leader_ev = KmEvent::new(KmCode::Char(leader), KmMods::NONE);
    let x_ev = KmEvent::new(KmCode::Char('x'), KmMods::NONE);
    let mut replay = Vec::new();
    // First key (<leader>) should be Pending.
    let pending =
        app.dispatch_keymap_in_mode(leader_ev, 1, &mut replay, Mode::Normal, Origin::Internal);
    assert!(
        pending,
        "<leader> should be pending (chord not yet complete)"
    );
    // Second key (x) should complete and be consumed.
    let consumed =
        app.dispatch_keymap_in_mode(x_ev, 1, &mut replay, Mode::Normal, Origin::Internal);
    assert!(consumed, "<leader>x should be consumed by trie");
}

#[test]
fn colon_unmap_via_extracted_handler() {
    // Register a mapping then unmap it; binding must be gone from the trie.
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("nmap a b");
    app.dispatch_ex("unmap a");

    use hjkl_keymap::{
        KeyCode as KmCode,
        KeyEvent as KmEvent,
        KeyModifiers as KmMods,
    };
    use hjkl_vim::Mode;
    let km_ev = KmEvent::new(KmCode::Char('a'), KmMods::NONE);
    let mut replay = Vec::new();
    let consumed =
        app.dispatch_keymap_in_mode(km_ev, 1, &mut replay, Mode::Normal, Origin::Internal);
    assert!(
        !consumed,
        "unmapped `a` should be unbound after unmap via extracted handler"
    );
}

#[test]
fn colon_nmap_bad_key_notation_reports_error() {
    // `:nmap <F5> x` — F5 has no engine Input, so the map cannot be created.
    // The user must be told what's wrong instead of getting the generic
    // "not an editor command" fallthrough (or silence).
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("nmap <F5> x");
    let msg = app.bus.last_body_or_empty().to_string();
    assert!(
        msg.contains("F5"),
        "error should name the offending key notation, got: {msg:?}"
    );
    assert!(
        !msg.contains("E492"),
        "must not fall through to unknown-command handling, got: {msg:?}"
    );
    assert!(
        app.user_keymap_records.is_empty(),
        "no mapping should be created from an unparsable lhs"
    );
}

#[test]
fn colon_nmap_unknown_tag_reports_error() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("nmap <NoSuchKey> x");
    let msg = app.bus.last_body_or_empty().to_string();
    assert!(
        msg.contains("NoSuchKey"),
        "error should name the unknown tag, got: {msg:?}"
    );
    assert!(
        app.user_keymap_records.is_empty(),
        "no mapping should be created from an unknown tag"
    );
}

#[test]
fn colon_nmap_valid_still_works_after_error_path() {
    // A valid mapping must still register (the error path must not poison it).
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("nmap <F5> x");
    app.dispatch_ex("nmap <CR> x");
    assert_eq!(
        app.user_keymap_records.len(),
        1,
        "only the valid mapping should be recorded"
    );
    let msg = app.bus.last_body_or_empty().to_string();
    assert!(
        msg.contains("mapping added"),
        "valid mapping should confirm, got: {msg:?}"
    );
}

#[test]
fn colon_mapclear_via_extracted_handler() {
    // Register two Normal-mode bindings, then mapclear; both must be gone.
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("nmap a b");
    app.dispatch_ex("nmap c d");
    assert_eq!(
        app.user_keymap_records.len(),
        2,
        "two records before mapclear"
    );
    app.dispatch_ex("mapclear");
    assert!(
        app.user_keymap_records.is_empty(),
        "user_keymap_records should be empty after mapclear via extracted handler"
    );
    let msg = app.bus.last_body_or_empty().to_string();
    assert!(msg.contains("cleared"), "status should confirm clear");
}

#[test]
fn colon_map_list_via_extracted_handler() {
    // Register a binding then dispatch bare `map`; info_popup must appear.
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("nmap p q");
    app.dispatch_ex("map");
    assert!(
        app.info_popup.is_some(),
        "info_popup should be set after bare `map` via extracted handler"
    );
    let popup = app.info_popup.as_ref().map_or("", |p| p.content.as_str());
    assert!(popup.contains('p'), "popup should list the `p` binding");
}

// ── parse_key_sequence via Chord::parse (Phase N) ─────────────────────────

/// `<Enter>` and `<Return>` both produce Enter key.
#[test]
fn parse_enter_and_return_produce_enter() {
    use super::super::super::keymap::parse_key_sequence;
    use hjkl_engine::input::Key;

    let keys = parse_key_sequence("<Enter>x", '\\').unwrap();
    assert_eq!(keys[0].key, Key::Enter);
    assert_eq!(keys[1].key, Key::Char('x'));

    let keys = parse_key_sequence("<Return>x", '\\').unwrap();
    assert_eq!(keys[0].key, Key::Enter);
    assert_eq!(keys[1].key, Key::Char('x'));
}

/// `<Escape>` == `<Esc>`; `<Insert>` errors (engine doesn't model Insert).
#[test]
fn parse_escape_and_insert() {
    use super::super::super::keymap::parse_key_sequence;
    use hjkl_engine::input::Key;

    let keys = parse_key_sequence("<Esc>x", '\\').unwrap();
    assert_eq!(keys[0].key, Key::Esc);
    assert_eq!(keys[1].key, Key::Char('x'));

    let keys = parse_key_sequence("<Escape>x", '\\').unwrap();
    assert_eq!(keys[0].key, Key::Esc);
    assert_eq!(keys[1].key, Key::Char('x'));

    // <Insert> is not representable in the engine.
    let err = parse_key_sequence("<Insert>x", '\\');
    assert!(err.is_err(), "<Insert> must fail to parse");
}

/// `<F5>` → parse error (engine doesn't model F-keys).
#[test]
fn parse_f5_errors() {
    use super::super::super::keymap::parse_key_sequence;

    let err = parse_key_sequence("<F5>x", '\\');
    assert!(err.is_err(), "<F5> must fail to parse");
}

/// `<S-Tab>` produces Tab key with the SHIFT flag preserved — on non-char key
/// codes SHIFT is distinguishing (it is what the terminal's `BackTab` arrives as).
#[test]
fn parse_shift_tab_produces_shifted_tab() {
    use super::super::super::keymap::parse_key_sequence;
    use hjkl_engine::input::Key;

    let keys = parse_key_sequence("<S-Tab>x", '\\').unwrap();
    assert_eq!(keys[0].key, Key::Tab);
    assert!(!keys[0].ctrl);
    assert!(!keys[0].alt);
    assert!(
        keys[0].shift,
        "SHIFT must be preserved on Tab so <S-Tab> != <Tab>"
    );
    assert_eq!(keys[1].key, Key::Char('x'));
}

/// Regression: `<S-Tab>` and `<Tab>` must not parse to the same `Input`.
/// They used to be identical, so an `<S-Tab>` mapping hijacked plain Tab and
/// could never match a real Shift-Tab (the terminal's `BackTab` → Tab + SHIFT).
#[test]
fn parse_shift_tab_differs_from_plain_tab() {
    use super::super::super::keymap::{
        input_to_km_event,
        parse_key_sequence,
    };
    use hjkl_keymap::KeyModifiers as KmMods;

    let shifted = parse_key_sequence("<S-Tab>", '\\').unwrap();
    let plain = parse_key_sequence("<Tab>", '\\').unwrap();
    assert_ne!(
        shifted, plain,
        "<S-Tab> must not parse to the same Input as <Tab>"
    );

    // The stored lhs must round-trip to the same km event the runtime produces
    // for the terminal's BackTab (hjkl_keymap_tui::from_ttyr → Tab + SHIFT).
    let ev = input_to_km_event(shifted[0]);
    assert_eq!(ev.code, hjkl_keymap::KeyCode::Tab);
    assert!(
        ev.modifiers.contains(KmMods::SHIFT),
        "<S-Tab> lhs must dispatch as Tab+SHIFT"
    );
    // ...and plain <Tab> must stay modifier-free so it is not hijacked.
    let plain_ev = input_to_km_event(plain[0]);
    assert_eq!(plain_ev.code, hjkl_keymap::KeyCode::Tab);
    assert!(!plain_ev.modifiers.contains(KmMods::SHIFT));
}

/// `<C-S-x>` produces Ctrl+Shift with uppercase X (not Ctrl+S).
#[test]
fn parse_ctrl_shift_x_produces_uppercase_x() {
    use super::super::super::keymap::parse_key_sequence;
    use hjkl_engine::input::Key;

    let keys = parse_key_sequence("<C-S-x>x", '\\').unwrap();
    assert_eq!(keys[0].key, Key::Char('X'));
    assert!(keys[0].ctrl);
    assert!(!keys[0].alt);
    assert!(!keys[0].shift, "SHIFT folded into uppercase X, not a flag");
    assert_eq!(keys[1].key, Key::Char('x'));
}

/// Unknown tag `<NoSuchKey>` is a mapping error, not a literal binding.
#[test]
fn parse_unknown_tag_errors() {
    use super::super::super::keymap::parse_key_sequence;

    let err = parse_key_sequence("<NoSuchKey>x", '\\');
    assert!(err.is_err(), "unknown tag must fail to parse");
}

// ── Mapping replay through the key route (C8a) ─────────────────────────────

/// `:nnoremap <leader>w :w<CR>` and its recursive `:nmap` twin run the write
/// through the command prompt: `:` opens the field, `w<CR>` is typed into it,
/// the file is written, and no Normal-mode `w` motion runs.
#[test]
fn colon_w_mapping_writes_the_file_without_a_w_motion() {
    for verb in ["nnoremap", "nmap"] {
        let td = tempfile::tempdir().unwrap();
        let path = td.path().join("mapped_write.txt");
        std::fs::write(&path, "old\n").unwrap();
        let mut app = App::new(Some(path.clone()), false, None, None).unwrap();
        seed_buffer(&mut app, "alpha beta\nsecond");
        app.active_editor_mut().jump_cursor(0, 0);
        app.sync_viewport_from_editor();
        let leader = app.config.editor.leader;
        app.dispatch_ex_from(&format!("{verb} <leader>w :w<CR>"), Origin::Internal);
        assert_eq!(
            app.user_keymap_records.len(),
            1,
            "precondition: the {verb} registered a user mapping"
        );

        macro_key_seq(&mut app, &[ck(leader), ck('w')]);

        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "alpha beta\nsecond\n",
            "{verb} mapping must write the buffer to disk"
        );
        assert_eq!(
            app.active_editor().cursor(),
            (0, 0),
            "the rhs must not run a Normal-mode w motion"
        );
        assert!(
            app.command_field.is_none(),
            "the mapping's <CR> must close the command field"
        );
        assert_eq!(
            app.last_ex_command, None,
            "a mapping's ex command must not become the @: target"
        );
        assert!(
            app.ex_history.is_empty(),
            "a mapping's ex command must not enter the ex history"
        );
    }
}

/// A mapping's `:%s/a/b/c<CR>` opens the confirm prompt, and its remaining rhs
/// key answers it; typed keys answer the prompt a mapping opened too.
#[test]
fn mapping_opens_the_substitute_confirm_prompt() {
    // The rhs itself answers both matches.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "a\na");
    app.dispatch_ex_from("nnoremap x :%s/a/b/c<CR>a", Origin::Internal);
    macro_key_seq(&mut app, &[ck('x')]);
    assert!(
        app.confirming_substitute.is_none(),
        "the rhs's trailing `a` must finish the confirm prompt"
    );
    assert_eq!(
        rope_to_lines_vec(&app.active_editor().buffer().rope()),
        vec!["b", "b"],
        "both accepted matches must be substituted"
    );

    // The mapping opens the prompt; typed keys answer it.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "a\na");
    app.dispatch_ex_from("nnoremap x :%s/a/b/c<CR>", Origin::Internal);
    macro_key_seq(&mut app, &[ck('x')]);
    assert!(
        app.confirming_substitute.is_some(),
        "the mapping's :s///c must open the confirm prompt"
    );
    assert_eq!(
        rope_to_lines_vec(&app.active_editor().buffer().rope()),
        vec!["a", "a"],
        "nothing is applied until the prompt is answered"
    );
    macro_key_seq(&mut app, &[ck('y')]);
    assert!(
        app.confirming_substitute.is_some(),
        "the first match is accepted and the second still waits"
    );
    macro_key_seq(&mut app, &[ck('y')]);
    assert!(
        app.confirming_substitute.is_none(),
        "the second answer finishes the prompt"
    );
    assert_eq!(
        rope_to_lines_vec(&app.active_editor().buffer().rope()),
        vec!["b", "b"],
        "both accepted matches must be substituted"
    );
}

/// A bare `:s/a/b/c<CR>` mapping leaves the confirm state set for the next key.
#[test]
fn mapping_sets_the_confirmation_state() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "a");
    app.dispatch_ex_from("nnoremap x :s/a/b/c<CR>", Origin::Internal);
    macro_key_seq(&mut app, &[ck('x')]);
    let cs = app
        .confirming_substitute
        .as_ref()
        .expect("the mapping's :s///c must set the confirmation state");
    assert_eq!(cs.matches.len(), 1);
}

/// A mapping whose command line holds `|` runs every command in it.
#[test]
fn mapping_command_with_bars_runs_every_command() {
    let td = tempfile::tempdir().unwrap();
    let path = td.path().join("mapped_bar.txt");
    std::fs::write(&path, "old\n").unwrap();
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();
    seed_buffer(&mut app, "written");
    // `:nnoremap` itself splits on an unescaped `|`, so register the chord the
    // way `mappings_dispatch` does, with the bar in the rhs keys.
    let leader = app.config.editor.leader;
    let lhs_km: Vec<hjkl_keymap::KeyEvent> = crate::app::keymap::parse_key_sequence("x", leader)
        .unwrap()
        .into_iter()
        .map(crate::app::keymap::input_to_km_event)
        .collect();
    let rhs_km: Vec<hjkl_keymap::KeyEvent> =
        crate::app::keymap::parse_key_sequence(":w | q<CR>", leader)
            .unwrap()
            .into_iter()
            .map(crate::app::keymap::input_to_km_event)
            .collect();
    let chord =
        hjkl_keymap::Chord::parse(&hjkl_keymap::Chord(lhs_km).to_notation(leader), leader).unwrap();
    app.app_keymap.add_user_chord(
        hjkl_vim::Mode::Normal,
        chord,
        hjkl_keymap::Binding {
            action: crate::keymap_actions::AppAction::Replay {
                keys: rhs_km,
                recursive: false,
            },
            desc: "bar commands".into(),
            recursive: false,
            condition: None,
        },
    );

    macro_key_seq(&mut app, &[ck('x')]);

    assert_eq!(std::fs::read_to_string(&path).unwrap(), "written\n");
    assert!(
        app.exit_requested,
        "the second command after the bar must run too"
    );
}

/// A mapping with `/` or `?` opens the search prompt and searches on `<CR>`.
#[test]
fn mapping_with_search_opening_command_searches() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "foo\nbar\nfoo");
    app.active_editor_mut().jump_cursor(0, 0);
    app.sync_viewport_from_editor();
    app.dispatch_ex_from("nmap s /bar<CR>", Origin::Internal);
    macro_key_seq(&mut app, &[ck('s')]);
    assert_eq!(
        app.active_editor().cursor().0,
        1,
        "a mapping's /bar<CR> must search forward to bar"
    );
    assert!(
        app.search_field.is_none(),
        "the mapping's <CR> closes the search"
    );

    app.dispatch_ex_from("nnoremap S ?foo<CR>", Origin::Internal);
    macro_key_seq(&mut app, &[ck('S')]);
    assert_eq!(
        app.active_editor().cursor().0,
        0,
        "a mapping's ?foo<CR> must search backward to foo"
    );
    assert!(app.search_field.is_none());
}

/// `:noremap` suppresses user mappings while the rhs still runs built-in keys
/// and engine commands; `:map` expands user mappings recursively.
#[test]
fn noremap_suppresses_user_maps_while_map_expands_them() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "abc\ndef");
    app.active_editor_mut().jump_cursor(0, 0);
    app.sync_viewport_from_editor();
    app.dispatch_ex_from("nmap x j", Origin::Internal);
    app.dispatch_ex_from("nnoremap z x", Origin::Internal);
    macro_key_seq(&mut app, &[ck('z')]);
    assert_eq!(
        app.active_editor().buffer().line_count(),
        2,
        "a non-recursive rhs must not run a mapping"
    );
    assert_eq!(
        rope_to_lines_vec(&app.active_editor().buffer().rope()),
        vec!["bc", "def"],
        "the rhs x runs as the engine's delete-char, not the mapped j"
    );
    assert_eq!(app.active_editor().cursor().0, 0);

    let td = tempfile::tempdir().unwrap();
    let path = td.path().join("mapped_recursive.txt");
    std::fs::write(&path, "abc\ndef\n").unwrap();
    let mut app = App::new(Some(path), false, None, None).unwrap();
    app.active_editor_mut().jump_cursor(0, 0);
    app.sync_viewport_from_editor();
    app.dispatch_ex_from("nmap x j", Origin::Internal);
    app.dispatch_ex_from("nmap z x", Origin::Internal);
    macro_key_seq(&mut app, &[ck('z')]);
    assert_eq!(
        app.active_editor().cursor().0,
        1,
        "a recursive rhs must expand the user mapping x -> j"
    );
}

/// A recording in progress records the typed mapping key, not the rhs
/// expansion the mapping feeds.
#[test]
fn recording_a_mapping_key_records_the_typed_key_only() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "one\ntwo\nthree");
    app.active_editor_mut().jump_cursor(0, 0);
    app.sync_viewport_from_editor();
    app.dispatch_ex_from("nmap x dd", Origin::Internal);

    macro_key_seq(&mut app, &[ck('q'), ck('a')]);
    assert!(app.active_editor().is_recording_macro());
    macro_key_seq(&mut app, &[ck('x')]);
    assert_eq!(
        rope_to_lines_vec(&app.active_editor().buffer().rope()),
        vec!["two", "three"],
        "the mapping's rhs `dd` must run"
    );
    macro_key_seq(&mut app, &[ck('q')]);
    assert!(!app.active_editor().is_recording_macro());

    let recorded = app
        .active_editor()
        .with_registers(|r| r.read('a').map(|s| s.text.clone()))
        .expect("register a must hold the recording");
    assert_eq!(
        recorded, "x",
        "the recording holds the typed mapping key only, not its rhs"
    );
}

/// A mapping-origin key cannot quit with Ctrl-C or dismiss an overlay.
#[test]
fn a_mapping_origin_key_cannot_quit_or_dismiss_an_overlay() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "hello");
    app.info_popup = Some(hjkl_info_popup::InfoPopup::new("info", "body"));

    let outcome = app.feed_key(ck('x'), Origin::Mapping);
    assert!(
        matches!(outcome, KeyOutcome::Continue),
        "a mapping-origin key in Normal mode is consumed"
    );
    assert_eq!(
        rope_to_lines_vec(&app.active_editor().buffer().rope()),
        vec!["ello"],
        "the mapping-origin key must still reach the editor"
    );
    assert!(
        app.info_popup.is_some(),
        "a mapping-origin key must not dismiss an overlay"
    );

    let outcome = app.feed_key(ctrl_key('c'), Origin::Mapping);
    assert!(
        matches!(outcome, KeyOutcome::Continue),
        "a mapping-origin Ctrl-C is routed and does not ask the loop to exit"
    );
    assert!(!app.exit_requested, "a mapping-origin Ctrl-C must not quit");
    assert!(app.info_popup.is_some());
}

/// A macro holding a mapped key replays it through the key route, so the
/// mapping still expands.
#[test]
fn macro_replay_expands_a_mapping() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "one\ntwo\nthree");
    app.active_editor_mut().jump_cursor(0, 0);
    app.sync_viewport_from_editor();
    app.dispatch_ex_from("nnoremap x dd", Origin::Internal);

    // `qa x q` — the recording holds the typed `x`, not its rhs.
    macro_key_seq(&mut app, &[ck('q'), ck('a'), ck('x'), ck('q')]);
    seed_buffer(&mut app, "one\ntwo\nthree");
    app.active_editor_mut().jump_cursor(0, 0);
    app.sync_viewport_from_editor();

    macro_key_seq(&mut app, &[ck('@'), ck('a')]);

    assert_eq!(
        rope_to_lines_vec(&app.active_editor().buffer().rope()),
        vec!["two", "three"],
        "the replayed mapped key must expand to its rhs"
    );
}
