//! App-level command-table command, chord, indentation, and external-formatter tests.

use super::super::*;

#[test]
fn unbound_chord_tail_trie_returns_multi_key_replay() {
    // <leader>x: leader is bound (as a prefix), but <leader>x is not.
    // The trie returns Unbound([<leader>, x]) with replay.len() > 1.
    // The event_loop now always forwards multi-key Unbound replays to the
    // engine (so gg/gj/etc work). This test verifies the trie shape only.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "abcdef");

    let leader = app.config.editor.leader;
    let mut replay: Vec<hjkl_keymap::KeyEvent> = Vec::new();

    // First key: leader. Should be Pending → consumed = true.
    let consumed1 = app.dispatch_keymap(
        hjkl_keymap::KeyEvent::new(
            hjkl_keymap::KeyCode::Char(leader),
            hjkl_keymap::KeyModifiers::NONE,
        ),
        1,
        &mut replay,
    );
    assert!(consumed1, "leader should be consumed as Pending prefix");

    // Second key: 'x' — unmapped. The dispatch returns consumed=false
    // and replay=[leader, x] (both keys buffered by the trie).
    replay.clear();
    let consumed2 = app.dispatch_keymap(
        hjkl_keymap::KeyEvent::new(
            hjkl_keymap::KeyCode::Char('x'),
            hjkl_keymap::KeyModifiers::NONE,
        ),
        1,
        &mut replay,
    );
    assert!(!consumed2, "<leader>x is unbound → consumed=false");
    assert!(
        replay.len() > 1,
        "replay should contain both keys, got {} keys",
        replay.len()
    );
    // Note: event_loop now forwards multi-key replays to the engine.
    // <leader>x with leader=space → space (move-right) + x (delete-char).
    // This is vim-compatible; users can `:nmap <leader> <Nop>` to stop.
}

// ── Phase 4b: command-table window/tab command tests ────────────────────────

#[test]
fn colon_split() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "hello");
    let before = app.layout().leaves().len();
    app.dispatch_ex("split");
    assert_eq!(
        app.layout().leaves().len(),
        before + 1,
        ":split must add one leaf"
    );
}

#[test]
fn colon_sp_alias() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "hello");
    let before = app.layout().leaves().len();
    app.dispatch_ex("sp");
    assert_eq!(
        app.layout().leaves().len(),
        before + 1,
        ":sp alias must add one leaf"
    );
}

#[test]
fn colon_vsplit() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "hello");
    let before = app.layout().leaves().len();
    app.dispatch_ex("vsplit");
    assert_eq!(
        app.layout().leaves().len(),
        before + 1,
        ":vsplit must add one leaf"
    );
}

#[test]
fn colon_close() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "hello");
    app.dispatch_ex("split");
    assert_eq!(app.layout().leaves().len(), 2, "setup: need 2 leaves");
    app.dispatch_ex("close");
    assert_eq!(
        app.layout().leaves().len(),
        1,
        ":close must collapse back to 1 leaf"
    );
}

#[test]
fn colon_tabnew() {
    let mut app = App::new(None, false, None, None).unwrap();
    let before = app.tabs.len();
    app.dispatch_ex("tabnew");
    assert_eq!(app.tabs.len(), before + 1, ":tabnew must add a tab");
}

#[test]
fn colon_tabprev() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("tabnew");
    app.dispatch_ex("tabnew");
    // active_tab = 2; go back one.
    let before = app.active_tab;
    app.dispatch_ex("tabprev");
    assert_eq!(
        app.active_tab,
        before - 1,
        ":tabprev must decrement active_tab"
    );
}

#[test]
fn colon_tabclose() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("tabnew");
    assert_eq!(app.tabs.len(), 2, "setup: need 2 tabs");
    app.dispatch_ex("tabclose");
    assert_eq!(app.tabs.len(), 1, ":tabclose must remove a tab");
}

#[test]
fn colon_only() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "data");
    app.dispatch_ex("split");
    app.dispatch_ex("split");
    assert!(
        app.layout().leaves().len() >= 2,
        "setup: need at least 2 leaves"
    );
    app.dispatch_ex("only");
    assert_eq!(
        app.layout().leaves().len(),
        1,
        ":only must leave exactly 1 leaf"
    );
}

// ── Phase 4c: buffer-nav command-table tests ─────────────────────────────────

#[test]
fn colon_bnext() {
    let mut app = setup_three_slot_app();
    assert_eq!(app.active_index(), 2);
    app.dispatch_ex("bnext");
    assert_eq!(app.active_index(), 0, ":bnext must wrap to first slot");
}

#[test]
fn colon_bn_alias() {
    let mut app = setup_three_slot_app();
    assert_eq!(app.active_index(), 2);
    app.dispatch_ex("bn");
    assert_eq!(app.active_index(), 0, ":bn alias must wrap to first slot");
}

#[test]
fn colon_bprevious() {
    let mut app = setup_three_slot_app();
    // Start at slot 2, go back to slot 1.
    app.dispatch_ex("bprevious");
    assert_eq!(app.active_index(), 1, ":bprevious must retreat one slot");
}

#[test]
fn colon_bp_alias() {
    let mut app = setup_three_slot_app();
    app.dispatch_ex("bp");
    assert_eq!(app.active_index(), 1, ":bp alias must retreat one slot");
}

#[test]
fn colon_bfirst() {
    let mut app = setup_three_slot_app();
    assert_eq!(app.active_index(), 2);
    app.dispatch_ex("bfirst");
    assert_eq!(app.active_index(), 0, ":bfirst must jump to slot 0");
}

#[test]
fn colon_blast() {
    let mut app = setup_three_slot_app();
    // Switch to first so blast has work to do.
    app.dispatch_ex("bfirst");
    assert_eq!(app.active_index(), 0);
    app.dispatch_ex("blast");
    assert_eq!(
        app.active_index(),
        app.slots.len() - 1,
        ":blast must jump to the last slot"
    );
}

#[test]
fn colon_ls() {
    let mut app = setup_three_slot_app();
    app.dispatch_ex("ls");
    let msg = app.bus.last_body_or_empty().to_string();
    assert!(!msg.is_empty(), ":ls must produce a status message");
}

#[test]
fn colon_buffers() {
    let mut app = setup_three_slot_app();
    app.dispatch_ex("buffers");
    let msg = app.info_popup.as_ref().map_or_else(
        || app.bus.last_body_or_empty().to_string(),
        |p| p.content.clone(),
    );
    assert!(!msg.is_empty(), ":buffers must produce output");
}

#[test]
fn colon_clipboard() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("clipboard");
    let msg = app.info_popup.as_ref().map_or_else(
        || app.bus.last_body_or_empty().to_string(),
        |p| p.content.clone(),
    );
    assert!(!msg.is_empty(), ":clipboard must produce output");
}

// ── Phase 4d2: misc command-table tests ──────────────────────────────────────

#[test]
fn colon_picker() {
    let mut app = App::new(None, false, None, None).unwrap();
    assert!(app.picker.is_none(), "picker must start None");
    app.dispatch_ex("picker");
    assert!(app.picker.is_some(), ":picker must open the picker");
}

#[test]
fn colon_rg() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("rg");
    assert!(app.picker.is_some(), ":rg must open the grep picker");
}

#[test]
fn colon_rg_with_pattern() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("rg fn main");
    assert!(
        app.picker.is_some(),
        ":rg <pattern> must open the grep picker"
    );
}

#[test]
fn leader_slash_opens_grep_picker() {
    let mut app = App::new(None, false, None, None).unwrap();
    assert!(app.picker.is_none(), "picker must start None");
    app.route_chord_key(key(KeyCode::Char(' ')));
    app.route_chord_key(key(KeyCode::Char('/')));
    assert!(
        app.picker.is_some(),
        "<leader>/ must open the grep picker; status={:?}",
        app.bus.last_body_or_empty()
    );
}

/// End-to-end leader-slash → type a query → confirm the rg-backed picker
/// enumerates items. Skips when rg / grep / findstr are all absent.
#[test]
fn leader_slash_grep_picker_populates_items() {
    if std::process::Command::new("rg")
        .arg("--version")
        .output()
        .is_err()
        && std::process::Command::new("grep")
            .arg("--version")
            .output()
            .is_err()
    {
        eprintln!("skipping: no rg or grep on PATH");
        return;
    }

    // Seed a tmp dir with a known match.
    let dir = std::env::temp_dir().join(format!(
        "hjkl_grep_picker_{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("findme.txt");
    std::fs::write(&file, "alpha\nUNIQUE_NEEDLE_42\nomega\n").unwrap();

    // App's cwd drives the grep root.
    let cwd = crate::test_cwd::CwdGuard::enter(&dir);

    let mut app = App::new(None, false, None, None).unwrap();
    app.route_chord_key(key(KeyCode::Char(' ')));
    app.route_chord_key(key(KeyCode::Char('/')));
    assert!(app.picker.is_some(), "<leader>/ must open the picker");

    // Type query, then poll until rg returns the seeded match.
    for c in "UNIQUE_NEEDLE_42".chars() {
        app.handle_picker_key(key(KeyCode::Char(c)));
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let mut got_match = false;
    while std::time::Instant::now() < deadline {
        // Drive both refresh (schedules requery) and tick (fires the
        // debounced rg spawn). In production, render/picker.rs does this every frame.
        if let Some(p) = app.picker.as_mut() {
            let _ = p.refresh();
            p.tick(std::time::Instant::now());
            let _ = p.refresh();
        }
        let count = app.picker.as_ref().map_or(0, |p| p.matched());
        if count > 0 {
            got_match = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }

    // Restore cwd before removing the temp dir — Windows cannot remove a
    // directory that is any process's current working directory.
    drop(cwd);
    let _ = std::fs::remove_dir_all(&dir);

    assert!(
        got_match,
        "rg-backed grep picker must return at least one match for the seeded UNIQUE_NEEDLE_42; \
         status={:?}",
        app.bus.last_body_or_empty()
    );
}

#[test]
fn colon_b_numeric() {
    let mut app = setup_three_slot_app();
    // slots are 0-indexed internally; :b 2 means slot index 1
    app.dispatch_ex("b 2");
    assert_eq!(app.active_index(), 1, ":b 2 must switch to slot index 1");
}

#[test]
fn colon_b_nonexistent() {
    let mut app = setup_three_slot_app();
    app.dispatch_ex("b nonexistent_buffer_xyz");
    let msg = app.bus.last_body_or_empty().to_string();
    assert!(
        msg.contains("E94") || msg.contains("No matching"),
        ":b nonexistent must set error status"
    );
}

#[test]
fn colon_bpicker() {
    let mut app = setup_three_slot_app();
    assert!(app.picker.is_none());
    app.dispatch_ex("bpicker");
    assert!(app.picker.is_some(), ":bpicker must open the buffer picker");
}

#[test]
fn colon_checktime() {
    // checktime_all should not panic on a fresh app
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("checktime");
    // no assertion beyond no-panic; bus may or may not have entries
}

#[test]
fn colon_vnew() {
    let mut app = App::new(None, false, None, None).unwrap();
    let before = app.slots.len();
    app.dispatch_ex("vnew");
    assert!(app.slots.len() > before, ":vnew must add a new buffer slot");
}

#[test]
fn colon_new() {
    let mut app = App::new(None, false, None, None).unwrap();
    let before = app.slots.len();
    app.dispatch_ex("new");
    assert!(app.slots.len() > before, ":new must add a new buffer slot");
}

#[test]
fn colon_tabfirst() {
    let mut app = App::new(None, false, None, None).unwrap();
    // add a second tab so tabfirst has work to do
    app.dispatch_ex("tabnew");
    assert!(app.active_tab > 0 || app.tabs.len() > 1);
    app.dispatch_ex("tabfirst");
    assert_eq!(app.active_tab, 0, ":tabfirst must jump to tab 0");
}

#[test]
fn colon_tablast() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("tabnew");
    app.dispatch_ex("tabfirst");
    assert_eq!(app.active_tab, 0);
    app.dispatch_ex("tablast");
    let last = app.tabs.len() - 1;
    assert_eq!(app.active_tab, last, ":tablast must jump to the last tab");
}

// ── Phase 4f: command-table tests ────────────────────────────────────────────

#[test]
fn colon_tabonly() {
    // Two-tab setup: tabonly must close all but the current tab.
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("tabnew");
    app.dispatch_ex("tabnew");
    assert_eq!(app.tabs.len(), 3);
    // Navigate to middle tab so we aren't on the last one.
    app.dispatch_ex("tabfirst");
    app.dispatch_ex("tabnext");
    assert_eq!(app.active_tab, 1);
    app.dispatch_ex("tabonly");
    assert_eq!(app.tabs.len(), 1, ":tabonly must leave exactly one tab");
    assert_eq!(app.active_tab, 0, ":tabonly must reset active_tab to 0");
}

#[test]
fn colon_tabs() {
    // Multi-tab setup: :tabs must populate info_popup.
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("tabnew");
    assert_eq!(app.tabs.len(), 2);
    app.info_popup = None;
    app.dispatch_ex("tabs");
    assert!(
        app.info_popup.is_some(),
        ":tabs must set info_popup with tab listing"
    );
    let popup = app.info_popup.as_ref().unwrap();
    assert!(
        popup.content.contains("Tab page 1"),
        "popup must list Tab page 1"
    );
    assert!(
        popup.content.contains("Tab page 2"),
        "popup must list Tab page 2"
    );
}

#[test]
fn colon_lopen_uses_the_location_list() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("lopen");
    assert!(
        app.picker.is_none(),
        ":lopen must not open the diagnostics picker"
    );
    let msg = app.bus.last_body_or_empty().to_string();
    assert!(
        msg.contains("location list is empty"),
        ":lopen with an empty location list must report it, got: {msg}"
    );
}

#[test]
fn colon_notifications_lists_the_empty_ring() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("notifications");
    let msg = app.bus.last_body_or_empty().to_string();
    assert!(
        msg.contains("(no notifications)"),
        ":notifications must report an empty ring, got: {msg}"
    );
}

#[test]
fn colon_rename_without_a_name_prints_usage() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("Rename");
    let msg = app.bus.last_body_or_empty().to_string();
    assert!(
        msg.contains("usage: :Rename <newname>"),
        ":Rename with no argument must print usage, got: {msg}"
    );
}

#[test]
fn colon_lsp_info_is_reachable_from_the_command_line() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("LspInfo");
    let content = app
        .info_popup
        .as_ref()
        .map(|p| p.content.as_str())
        .unwrap_or_default();
    assert!(
        content.contains("LSP: disabled"),
        ":LspInfo must show the disabled state, got: {content}"
    );
}

#[test]
fn colon_tabprevious_full_name_via_the_table() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("tabnew");
    assert_eq!(app.active_tab, 1);
    app.dispatch_ex("tabprevious");
    assert_eq!(app.active_tab, 0);
}

#[test]
fn colon_resize() {
    // Horizontal split: dispatch `resize +5` must grow the focused window.
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("sp");
    let rect = ratatui::layout::Rect {
        x: 0,
        y: 0,
        width: 80,
        height: 40,
    };
    let fw = app.focused_window();
    inject_split_rect(app.layout_mut(), fw, rect);

    let ratio_before = if let window::LayoutTree::Split { ratio, .. } = app.layout() {
        *ratio
    } else {
        panic!("expected Split");
    };

    app.dispatch_ex("resize +5");

    let ratio_after = if let window::LayoutTree::Split { ratio, .. } = app.layout() {
        *ratio
    } else {
        panic!("expected Split");
    };

    assert!(
        ratio_after > ratio_before,
        ":resize +5 must grow focused window ratio: before={ratio_before} after={ratio_after}"
    );
}

#[test]
fn colon_vertical_resize() {
    // Vertical split: dispatch `vertical resize +5` must grow focused window width.
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("vsp");
    let rect = ratatui::layout::Rect {
        x: 0,
        y: 0,
        width: 80,
        height: 24,
    };
    let fw = app.focused_window();
    inject_split_rect(app.layout_mut(), fw, rect);

    let ratio_before = if let window::LayoutTree::Split { ratio, .. } = app.layout() {
        *ratio
    } else {
        panic!("expected Split");
    };

    app.dispatch_ex("vertical resize +5");

    let ratio_after = if let window::LayoutTree::Split { ratio, .. } = app.layout() {
        *ratio
    } else {
        panic!("expected Split");
    };

    assert!(
        ratio_after > ratio_before,
        ":vertical resize +5 must grow focused window width ratio: before={ratio_before} after={ratio_after}"
    );
}

/// App-level indentation surface coverage, driven through the real keypress
/// path (`macro_key_seq`). Expected outputs match `nvim --headless` with
/// `expandtab` / `shiftwidth=4`. Covers operator+motion, text objects, dot
/// repeat, visual-mode counts (the regression this suite was added for), and
/// insert-mode `Ctrl-T` / `Ctrl-D`.
fn indent_app(seed: &str, keys: &[KeyEvent]) -> String {
    let mut app = App::new(None, false, None, None).unwrap();
    app.active_editor_mut().settings_mut().expandtab = true;
    app.active_editor_mut().settings_mut().shiftwidth = 4;
    seed_buffer(&mut app, seed);
    app.active_editor_mut().jump_cursor(0, 0);
    macro_key_seq(&mut app, keys);
    (*app.active_editor().buffer().content_joined()).clone()
}

#[test]
fn indent_operator_motion_forms() {
    assert_eq!(
        indent_app("a\nb\nc\n", &[ck('>'), ck('j')]),
        "    a\n    b\nc\n"
    );
    assert_eq!(
        indent_app("a\nb\nc\n", &[ck('>'), ck('G')]),
        "    a\n    b\n    c\n"
    );
    // count between op and motion, and before op — both indent 3 lines.
    assert_eq!(
        indent_app("a\nb\nc\nd\n", &[ck('>'), ck('2'), ck('j')]),
        "    a\n    b\n    c\nd\n"
    );
    assert_eq!(
        indent_app("a\nb\nc\nd\n", &[ck('2'), ck('>'), ck('j')]),
        "    a\n    b\n    c\nd\n"
    );
}

#[test]
fn indent_text_objects() {
    // `>ip` indents the paragraph (up to the blank line).
    assert_eq!(
        indent_app("a\nb\n\nc\n", &[ck('>'), ck('i'), ck('p')]),
        "    a\n    b\n\nc\n"
    );
    // `>iB` indents inside the surrounding `{ }` block.
    assert_eq!(
        indent_app("{\nx\ny\n}\n", &[ck('j'), ck('>'), ck('i'), ck('B')]),
        "{\n    x\n    y\n}\n"
    );
}

#[test]
fn indent_dot_repeat() {
    // `>>` then `j.` repeats the indent on the next line.
    assert_eq!(
        indent_app("a\nb\nc\n", &[ck('>'), ck('>'), ck('j'), ck('.')]),
        "    a\n    b\nc\n"
    );
}

#[test]
fn visual_indent_count_applies_levels() {
    // `Vj2>` indents the two selected lines by TWO shiftwidths (8 spaces).
    assert_eq!(
        indent_app("a\nb\nc\n", &[ck('V'), ck('j'), ck('2'), ck('>')]),
        "        a\n        b\nc\n"
    );
    // `Vj2<` outdents the two selected lines by TWO shiftwidths (8 → 0).
    assert_eq!(
        indent_app(
            "        a\n        b\n        c\n",
            &[ck('V'), ck('j'), ck('2'), ck('<')]
        ),
        "a\nb\n        c\n"
    );
    // `V3>` indents the single selected line by THREE shiftwidths (12 spaces).
    assert_eq!(
        indent_app("a\nb\nc\n", &[ck('V'), ck('3'), ck('>')]),
        "            a\nb\nc\n"
    );
}

#[test]
fn visual_motion_count_extends_selection() {
    // `V2j>` — the count on the motion extends the selection 2 lines down, so
    // three lines are indented once.
    assert_eq!(
        indent_app("a\nb\nc\nd\ne\n", &[ck('V'), ck('2'), ck('j'), ck('>')]),
        "    a\n    b\n    c\nd\ne\n"
    );
}

#[test]
fn visual_uppercase_operators_act_linewise() {
    // Through the App keymap, charwise `vjX` / `vjD` delete the selected
    // lines whole (`:h v_X`, `v_D`), not just the selected characters.
    let keys = |op: char| [ck('l'), ck('v'), ck('j'), ck(op)];
    assert_eq!(indent_app("ab\ncd\nef\n", &keys('X')), "ef\n");
    assert_eq!(indent_app("ab\ncd\nef\n", &keys('D')), "ef\n");
}

#[test]
fn visual_delete_through_the_keymap_takes_a_trailing_line_break() {
    // The App keymap runs Visual `d` itself (`engine_actions`), not through
    // the FSM: `vi{d` there must still take the inner line's break, as nvim
    // does, collapsing the block to `{\n}`.
    let keys = [ck('j'), ck('w'), ck('v'), ck('i'), ck('{'), ck('d')];
    assert_eq!(
        indent_app("fn foo() {\n    body\n}\n", &keys),
        "fn foo() {\n}\n"
    );
}

#[test]
fn insert_ctrl_t_and_ctrl_d() {
    // `i` then Ctrl-T indents the current line by one shiftwidth.
    assert_eq!(indent_app("abc\n", &[ck('i'), ctrl_key('t')]), "    abc\n");
    // Ctrl-D outdents it back.
    assert_eq!(
        indent_app("abc\n", &[ck('i'), ctrl_key('t'), ctrl_key('d')]),
        "abc\n"
    );
}

/// Reproduce `==` through the REAL keypress path (handle_keypress →
/// route_chord_key → commit_op_double → submit_external_format), not a direct
/// call. Skipped where taplo isn't on PATH.
#[test]
fn double_equals_keypress_formats_toml() {
    if !hjkl_mangler::is_tool_installed("taplo") {
        return;
    }
    let td = tempfile::tempdir().unwrap();
    let path = td.path().join("k.toml");
    std::fs::write(&path, "[a]\nx=1\n").unwrap();
    let mut app = App::new(Some(path), false, None, None).unwrap();
    seed_buffer(&mut app, "[a]\nx=1\n");
    app.active_editor_mut().jump_cursor(0, 0);

    // Press `==` exactly as the live loop would.
    macro_key_seq(&mut app, &[ck('='), ck('=')]);

    let mut installed = false;
    for _ in 0..200 {
        if app.poll_format_results() {
            installed = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        installed,
        "`==` keypress must submit a format job whose result installs"
    );
    let out = app.active_editor().buffer().content_joined();
    assert!(
        out.contains("x = 1"),
        "`==` must reformat `x=1` → `x = 1`, got: {out:?}"
    );
}

/// End-to-end `==`/`=` external-format path: `submit_external_format` (what the
/// `=` operator calls) must dispatch the async worker, and `poll_format_results`
/// must install taplo's reformatted output into the buffer. Skipped where taplo
/// isn't on PATH (CI) so it never flakes there.
#[test]
fn external_format_toml_installs_worker_result() {
    if !hjkl_mangler::is_tool_installed("taplo") {
        return; // taplo not available — nothing to exercise
    }
    let td = tempfile::tempdir().unwrap();
    let path = td.path().join("messy.toml");
    std::fs::write(&path, "[a]\nx=1\n").unwrap();
    let mut app = App::new(Some(path), false, None, None).unwrap();
    seed_buffer(&mut app, "[a]\nx=1\n");

    let submitted = app.submit_external_format(Some(hjkl_mangler::RangeSpec {
        start_row: 0,
        end_row: 1,
    }));
    assert!(
        submitted,
        "taplo is installed → submit_external_format must dispatch a job"
    );

    let mut installed = false;
    for _ in 0..200 {
        if app.poll_format_results() {
            installed = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(installed, "the async format result must install within ~4s");

    let out = app.active_editor().buffer().content_joined();
    assert!(
        out.contains("x = 1"),
        "taplo must reformat `x=1` → `x = 1`, got: {out:?}"
    );
}

/// `=`'s formatter is a subprocess, so the shell policy refuses it: in
/// `--embed` / `--nvim-api` / `--headless` without `--allow-shell`
/// `submit_external_format` reports the shell-out refusal and returns `false`
/// (the `=` fallback runs the dumb indent instead).
#[test]
fn external_format_is_refused_while_shell_out_is_disabled() {
    let td = tempfile::tempdir().unwrap();
    let path = td.path().join("k.toml");
    std::fs::write(&path, "[a]\nx=1\n").unwrap();
    let mut app = App::new(Some(path), false, None, None).unwrap();
    seed_buffer(&mut app, "[a]\nx=1\n");
    let before = rope_to_lines_vec(&app.active_editor().buffer().rope());

    let submitted =
        hjkl_engine::policy::with_shell_disabled_for_test(|| app.submit_external_format(None));

    assert!(
        !submitted,
        "the formatter must be refused while shell-out is disabled"
    );
    assert_eq!(
        app.bus.last_body_or_empty(),
        "shell-out is disabled (--embed / --nvim-api / --headless without --allow-shell)"
    );
    assert_eq!(
        rope_to_lines_vec(&app.active_editor().buffer().rope()),
        before,
        "a refused formatter must not touch the buffer"
    );
}

/// The same buffer with the policy permissive is not refused: the formatter
/// is either submitted (tool installed) or reported missing — never the
/// shell-out refusal. `external_format_toml_installs_worker_result` covers
/// the submit-and-install case when taplo is on `PATH`.
#[test]
fn external_format_is_not_refused_while_shell_out_is_allowed() {
    let td = tempfile::tempdir().unwrap();
    let path = td.path().join("k.toml");
    std::fs::write(&path, "[a]\nx=1\n").unwrap();
    let mut app = App::new(Some(path), false, None, None).unwrap();
    seed_buffer(&mut app, "[a]\nx=1\n");

    app.submit_external_format(None);

    assert_ne!(
        app.bus.last_body_or_empty(),
        "shell-out is disabled (--embed / --nvim-api / --headless without --allow-shell)",
        "the enabled path must not report the shell refusal"
    );
}
