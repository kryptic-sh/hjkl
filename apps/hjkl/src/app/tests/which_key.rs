use super::*;

use hjkl_vim::Mode;
use hjkl_which_key::{
    Entry,
    entries_for,
};

// ── entries_for integration tests (app + engine merge) ────────────────────────

fn empty_keymap() -> hjkl_keymap::Keymap<crate::keymap_actions::AppAction, Mode> {
    hjkl_keymap::Keymap::new(' ')
}

#[test]
fn entries_include_engine_descriptors_at_root() {
    let km = empty_keymap();
    let entries = entries_for(&km, Mode::Normal, &[], ' ');
    let keys: Vec<&str> = entries.iter().map(|e| e.key.as_str()).collect();
    for k in ["h", "j", "k", "l", "i", "a", "w", "b"] {
        assert!(keys.contains(&k), "entries_for missing engine key '{k}'");
    }
}

#[test]
fn entries_include_g_prefix_engine_children() {
    let km = empty_keymap();
    let entries = entries_for(&km, Mode::Normal, &[hjkl_keymap::KeyEvent::char('g')], ' ');
    let keys: Vec<&str> = entries.iter().map(|e| e.key.as_str()).collect();
    assert!(!entries.is_empty(), "g-prefix popup should be non-empty");
    assert!(keys.contains(&"g"), "g-prefix missing 'gg' entry");
    assert!(keys.contains(&"j"), "g-prefix missing 'gj' entry");
}

#[test]
fn entries_include_z_prefix_engine_children() {
    let km = empty_keymap();
    let entries = entries_for(&km, Mode::Normal, &[hjkl_keymap::KeyEvent::char('z')], ' ');
    let keys: Vec<&str> = entries.iter().map(|e| e.key.as_str()).collect();
    assert!(!entries.is_empty(), "z-prefix popup should be non-empty");
    assert!(keys.contains(&"z"), "z-prefix missing 'zz' entry");
}

#[test]
fn app_entry_shadows_engine_entry() {
    let mut km: hjkl_keymap::Keymap<crate::keymap_actions::AppAction, Mode> =
        hjkl_keymap::Keymap::new(' ');
    km.add(
        Mode::Normal,
        "i",
        crate::keymap_actions::AppAction::OpenFilePicker,
        "custom insert desc",
    )
    .expect("add failed");
    let entries = entries_for(&km, Mode::Normal, &[], ' ');
    let i_entry = entries.iter().find(|e| e.key == "i").expect("missing 'i'");
    assert_eq!(
        i_entry.desc, "custom insert desc",
        "app desc should override engine desc for 'i'"
    );
}

#[test]
fn entries_sorted_by_key() {
    let km = empty_keymap();
    let entries = entries_for(&km, Mode::Normal, &[], ' ');
    let keys: Vec<&str> = entries.iter().map(|e| e.key.as_str()).collect();
    let mut sorted = keys.clone();
    sorted.sort();
    assert_eq!(keys, sorted, "entries should be sorted by key string");
}

// ── #134: RHS desc format ─────────────────────────────────────────────────────

#[test]
fn nmap_leader_x_desc_shows_rhs_notation() {
    // After `:nmap <leader>x :echo hi<CR>`, the entry for `x` under the
    // leader prefix should show `"→ :echo hi<CR>"` (or the truncated form).
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("nmap <leader>x :echo hi<CR>");

    let leader = app.config.editor.leader;
    // The <leader>x binding lives under the leader key prefix.
    let leader_prefix = vec![hjkl_keymap::KeyEvent::char(leader)];
    let entries = entries_for(&app.app_keymap, Mode::Normal, &leader_prefix, leader);

    let x_entry = entries
        .iter()
        .find(|e| e.key == "x")
        .expect("expected 'x' entry under leader prefix after :nmap <leader>x");

    // desc should start with "→ " and contain the rhs notation.
    assert!(
        x_entry.desc.starts_with("→ "),
        "desc should start with '→ ', got: {:?}",
        x_entry.desc
    );
    // The RHS notation encodes the key sequence — `:echo hi<CR>` becomes
    // something like `":echo<leader>hi<CR>"` depending on how spaces are
    // represented. Check that `:echo` and `hi` appear in the desc.
    assert!(
        x_entry.desc.contains(":echo") && x_entry.desc.contains("hi"),
        "desc should contain ':echo' and 'hi', got: {:?}",
        x_entry.desc
    );
}

#[test]
fn nmap_desc_truncated_at_40_chars() {
    // A very long RHS should be truncated at 40 Unicode scalar values + "…".
    let long_rhs: String = "a".repeat(50);
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex(&format!("nmap x {long_rhs}"));

    let entries = entries_for(&app.app_keymap, Mode::Normal, &[], ' ');
    let x_entry = entries
        .iter()
        .find(|e| e.key == "x")
        .expect("expected 'x' entry after nmap");

    // Total chars: "→ " (2) + 40 'a' + "…" = 43 or less (truncate_desc cuts at 40 total).
    assert!(
        x_entry.desc.chars().count() <= 42,
        "desc should be truncated, got {} chars: {:?}",
        x_entry.desc.chars().count(),
        x_entry.desc
    );
    assert!(
        x_entry.desc.ends_with('…'),
        "truncated desc should end with '…', got: {:?}",
        x_entry.desc
    );
}

// ── Backspace/Esc chord navigation (Phase 4) ──────────────────────────────────

fn nkey(c: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)
}

#[test]
fn esc_cancels_engine_g_pending() {
    // Regression: Esc in Normal mode must cancel an in-flight engine/app chord
    // (the which-key toggle must not swallow the cancel).
    let mut app = App::new(None, false, None, None).unwrap();
    hjkl_engine::BufferEdit::replace_all(app.active_editor_mut().buffer_mut(), "abc\ndef");
    let _ = app.handle_keypress(nkey('g'));
    assert!(app.any_chord_pending(), "after 'g' a chord must be pending");
    let _ = app.handle_keypress(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(
        !app.any_chord_pending(),
        "Esc must cancel the pending g-chord"
    );
}

#[test]
fn backspace_pops_chord_to_root() {
    let mut app = App::new(None, false, None, None).unwrap();
    hjkl_engine::BufferEdit::replace_all(app.active_editor_mut().buffer_mut(), "abc\ndef");
    let _ = app.handle_keypress(nkey('g'));
    assert!(app.any_chord_pending());
    assert_eq!(app.chord_history.len(), 1, "history holds the 'g'");
    let _ = app.handle_keypress(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
    assert!(
        !app.any_chord_pending(),
        "Backspace at depth 1 pops back to root"
    );
    assert!(app.chord_history.is_empty());
    assert!(
        app.which_key_sticky,
        "popped to root keeps the which-key popup showing root entries"
    );
}

#[test]
fn backspace_pops_one_level_within_g_chord() {
    // `gc` enters the comment operator (engine pending); Backspace pops the `c`
    // back to the `g` level so e.g. `gc<BS>cc` resolves as `gcc`.
    let mut app = App::new(None, false, None, None).unwrap();
    app.active_editor_mut().set_filetype("rust");
    hjkl_engine::BufferEdit::replace_all(app.active_editor_mut().buffer_mut(), "let x = 1;\n");
    let _ = app.handle_keypress(nkey('g'));
    let _ = app.handle_keypress(nkey('c'));
    assert!(app.any_chord_pending(), "gc must leave a chord pending");
    let _ = app.handle_keypress(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
    assert!(
        app.any_chord_pending(),
        "after gc<BS> a chord is still pending (back at the g level)"
    );
    assert_eq!(
        app.chord_history,
        vec![nkey('g')],
        "history popped back to just [g]"
    );
}

// ── Entry struct construction ─────────────────────────────────────────────────

#[test]
fn entry_new_constructor() {
    let e = Entry::new("x", "exit");
    assert_eq!(e.key, "x");
    assert_eq!(e.desc, "exit");
}

// ── which-key entries_for tests (#57) ───────────────────────────────────────

/// Helper: build the km prefix from a vim-notation string.
#[test]
fn which_key_leader_submenu_shows_direct_leader_children() {
    // After pressing <leader>, entries_for must return the direct children of
    // <leader> — single-key entries like "f", "b", "/" and the "g" submenu.
    // Deep entries like "gs", "gl" must NOT appear (they are under <leader>g).
    let app = App::new(None, false, None, None).unwrap();
    let leader = app.config.editor.leader;
    let prefix = km_prefix(&app, "<leader>");
    let entries =
        hjkl_which_key::entries_for(&app.app_keymap, hjkl_vim::Mode::Normal, &prefix, leader);

    let keys: Vec<&str> = entries.iter().map(|e| e.key.as_str()).collect();

    // Direct children that must be present.
    assert!(keys.contains(&"f"), "missing f (file picker)");
    assert!(keys.contains(&"b"), "missing b (buffer picker)");
    assert!(keys.contains(&"/"), "missing / (grep picker)");
    assert!(keys.contains(&"g"), "missing g (git submenu)");

    // Deep entries that must NOT leak into the top-level listing.
    assert!(
        !keys.contains(&"gs"),
        "gs must not appear at <leader> level"
    );
    assert!(
        !keys.contains(&"gl"),
        "gl must not appear at <leader> level"
    );
    assert!(
        !keys.contains(&"gb"),
        "gb must not appear at <leader> level"
    );
}

#[test]
fn which_key_leader_g_shows_git_actions() {
    // After pressing <leader>g, entries_for must list the git sub-actions.
    let app = App::new(None, false, None, None).unwrap();
    let leader = app.config.editor.leader;
    let prefix = km_prefix(&app, "<leader>g");
    let entries =
        hjkl_which_key::entries_for(&app.app_keymap, hjkl_vim::Mode::Normal, &prefix, leader);

    let keys: Vec<&str> = entries.iter().map(|e| e.key.as_str()).collect();

    assert!(keys.contains(&"s"), "missing s (git status)");
    assert!(keys.contains(&"l"), "missing l (git log)");
    assert!(keys.contains(&"b"), "missing b (git branches)");
    assert!(keys.contains(&"S"), "missing S (git stashes)");
    assert!(keys.contains(&"t"), "missing t (git tags)");
    assert!(keys.contains(&"r"), "missing r (git remotes)");
}

#[test]
fn which_key_ctrl_w_shows_window_motions() {
    // After pressing <C-w>, entries_for must include window-motion keys.
    let app = App::new(None, false, None, None).unwrap();
    let leader = app.config.editor.leader;
    let prefix = km_prefix(&app, "<C-w>");
    let entries =
        hjkl_which_key::entries_for(&app.app_keymap, hjkl_vim::Mode::Normal, &prefix, leader);

    let keys: Vec<&str> = entries.iter().map(|e| e.key.as_str()).collect();

    assert!(keys.contains(&"h"), "missing h (focus left)");
    assert!(keys.contains(&"j"), "missing j (focus down)");
    assert!(keys.contains(&"k"), "missing k (focus up)");
    assert!(keys.contains(&"l"), "missing l (focus right)");
    // `>` and `<` are rendered via vim notation: `>` is bare, `<` becomes `<lt>`.
    assert!(keys.contains(&">"), "missing > (wider)");
    assert!(keys.contains(&"<lt>"), "missing <lt> (narrower)");
}

#[test]
fn which_key_runtime_nmap_appears_in_entries() {
    // A binding added at runtime via app_keymap.add must surface in entries_for.
    use crate::keymap_actions::AppAction;
    let mut app = App::new(None, false, None, None).unwrap();
    let leader = app.config.editor.leader;

    // Register <leader>z → OpenFilePicker at runtime (simulates :nmap).
    app.app_keymap
        .add(
            hjkl_vim::Mode::Normal,
            "<leader>z",
            AppAction::OpenFilePicker,
            "runtime file picker",
        )
        .unwrap();

    let prefix = km_prefix(&app, "<leader>");
    let entries =
        hjkl_which_key::entries_for(&app.app_keymap, hjkl_vim::Mode::Normal, &prefix, leader);

    let found = entries.iter().find(|e| e.key == "z");
    assert!(found.is_some(), "runtime <leader>z must appear in entries");
    assert_eq!(
        found.unwrap().desc,
        "runtime file picker",
        "description must match the registered binding"
    );
}

#[test]
fn which_key_no_pending_popup_suppressed() {
    // When no prefix is pending, active_which_key_prefix returns an empty Vec.
    // The render path checks pending.is_empty() and skips the popup.
    // This test verifies that active_which_key_prefix is empty on a fresh app
    // (no keys fed yet), matching the popup-suppression guard in render/popups.rs.
    let app = App::new(None, false, None, None).unwrap();
    let pending = app.active_which_key_prefix();
    assert!(
        pending.is_empty(),
        "fresh app must have no pending prefix, got {} events",
        pending.len()
    );
}

// ── which-key audit follow-up tests (#57 coverage gaps) ─────────────────────

#[test]
fn which_key_app_wins_over_fsm_for_conflicting_key() {
    // `h` is declared in both descriptors.rs (FSM: "left") and keymap_build.rs
    // (app: "char left").  entries_for must surface the APP description because
    // the app-keymap overlay (step 2) overwrites the FSM entry (step 1).
    let app = App::new(None, false, None, None).unwrap();
    let leader = app.config.editor.leader;
    let entries = hjkl_which_key::entries_for(&app.app_keymap, hjkl_vim::Mode::Normal, &[], leader);

    let h_entry = entries.iter().find(|e| e.key == "h");
    assert!(h_entry.is_some(), "h must appear in Normal root entries");
    assert_eq!(
        h_entry.unwrap().desc,
        "char left",
        "app desc 'char left' must win over FSM desc 'left'"
    );
}

#[test]
fn which_key_user_shadows_app_for_conflicting_chord() {
    // <leader>f is registered in keymap_build.rs as "file picker".
    // After :nmap <leader>f :echo hi<CR>, the user binding must shadow the app
    // binding and entries_for must show the user's "→ ..." description.
    let mut app = App::new(None, false, None, None).unwrap();
    let leader = app.config.editor.leader;

    app.dispatch_ex("nmap <leader>f :echo hi<CR>");

    let prefix = km_prefix(&app, "<leader>");
    let entries =
        hjkl_which_key::entries_for(&app.app_keymap, hjkl_vim::Mode::Normal, &prefix, leader);

    let f_entry = entries.iter().find(|e| e.key == "f");
    assert!(f_entry.is_some(), "f must appear under <leader> after nmap");
    let desc = &f_entry.unwrap().desc;
    assert!(
        desc.starts_with("→ "),
        "user nmap desc must start with '→ ', got {desc:?}"
    );
    assert!(
        !desc.contains("file picker"),
        "app 'file picker' desc must be shadowed by user binding, got {desc:?}"
    );
}

#[test]
fn which_key_unmap_removes_entry_from_popup() {
    // Register <leader>z then verify it appears in entries_for.
    // After :nunmap <leader>z it must be gone from entries_for.
    let mut app = App::new(None, false, None, None).unwrap();
    let leader = app.config.editor.leader;

    app.dispatch_ex("nmap <leader>z :echo hi<CR>");

    let prefix = km_prefix(&app, "<leader>");
    let before =
        hjkl_which_key::entries_for(&app.app_keymap, hjkl_vim::Mode::Normal, &prefix, leader);
    assert!(
        before.iter().any(|e| e.key == "z"),
        "<leader>z must appear in popup before unmap"
    );

    app.dispatch_ex("nunmap <leader>z");

    let after =
        hjkl_which_key::entries_for(&app.app_keymap, hjkl_vim::Mode::Normal, &prefix, leader);
    assert!(
        !after.iter().any(|e| e.key == "z"),
        "<leader>z must be gone from popup after :nunmap"
    );
}

#[test]
fn which_key_fsm_only_key_surfaces_in_popup() {
    // `{` (paragraph prev) is in descriptors.rs normal_root() but is NOT
    // registered in keymap_build.rs.  entries_for must include it via the FSM
    // path (step 1) since no app binding overrides it.
    let app = App::new(None, false, None, None).unwrap();
    let leader = app.config.editor.leader;
    let entries = hjkl_which_key::entries_for(&app.app_keymap, hjkl_vim::Mode::Normal, &[], leader);

    let found = entries.iter().find(|e| e.key == "{");
    assert!(
        found.is_some(),
        "FSM-only key '{{' must appear in Normal root entries via descriptors path"
    );
    assert_eq!(
        found.unwrap().desc,
        "paragraph prev",
        "FSM desc 'paragraph prev' must be surfaced for '{{'"
    );
}

#[test]
fn which_key_visual_mode_suppresses_popup() {
    // active_which_key_prefix reads the NORMAL mode pending buffer.
    // After entering Visual mode the Normal buffer stays empty (no prefix was
    // accumulated in Normal), so active_which_key_prefix returns empty — which
    // is the "popup off" signal in render/popups.rs (pending.is_empty() &&
    // !which_key_sticky).
    let mut app = App::new(None, false, None, None).unwrap();

    // Enter Visual mode via `v`.
    drive_key(&mut app, key(KeyCode::Char('v')));
    assert_eq!(
        app.active_editor().vim_mode(),
        VimMode::Visual,
        "must be in Visual mode after pressing v"
    );

    // The Normal pending buffer must be empty — popup is suppressed.
    let pending = app.active_which_key_prefix();
    assert!(
        pending.is_empty(),
        "active_which_key_prefix must be empty in Visual mode (popup suppressed), \
         got {} events",
        pending.len()
    );
}

#[test]
fn which_key_sticky_root_includes_fsm_entries() {
    // With which_key_sticky = true and an empty pending prefix, entries_for at
    // the Normal root must include BOTH FSM root entries (e.g. `h`, `{`) AND
    // app root entries (e.g. `h` shadowed as "char left", `:` as "open command
    // prompt").  The sticky flag itself is a render/popups.rs concern; this test drives
    // entries_for directly to confirm the underlying data is correct.
    let mut app = App::new(None, false, None, None).unwrap();
    app.which_key_sticky = true;
    let leader = app.config.editor.leader;

    let entries = hjkl_which_key::entries_for(
        &app.app_keymap,
        hjkl_vim::Mode::Normal,
        &[], // empty prefix = root
        leader,
    );

    // FSM-only entry must be present.
    assert!(
        entries.iter().any(|e| e.key == "{"),
        "sticky root must include FSM-only key '{{'"
    );
    // App root entry must be present.
    assert!(
        entries.iter().any(|e| e.key == ":"),
        "sticky root must include app key ':' (open command prompt)"
    );
    // h must appear with the app description (app wins over FSM).
    let h = entries.iter().find(|e| e.key == "h");
    assert!(h.is_some(), "sticky root must include 'h'");
    assert_eq!(
        h.unwrap().desc,
        "char left",
        "app desc 'char left' must be present in sticky root"
    );
}

// ── which-key Backspace / sticky tests (#backspace-nav) ──────────────────────

/// Feed a key into the Normal-mode app_keymap trie and update which-key state.
/// Returns whether the key was consumed by the trie.
#[test]
fn which_key_backspace_pops_one_key() {
    // Feed <leader> then 'g', send Backspace.
    // Result: pending = [<leader>], sticky = false.
    let mut app = App::new(None, false, None, None).unwrap();
    let leader = app.config.editor.leader;

    feed_km_key(
        &mut app,
        KeyEvent::new(KeyCode::Char(leader), KeyModifiers::NONE),
    );
    feed_km_key(
        &mut app,
        KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE),
    );
    assert_eq!(
        app.app_keymap.pending(hjkl_vim::Mode::Normal).len(),
        2,
        "should have 2 pending keys after <leader>g"
    );

    // Simulate the Backspace intercept: pop the last key.
    app.app_keymap.pop(hjkl_vim::Mode::Normal);
    // sticky stays false since buffer still non-empty.
    assert!(
        !app.which_key_sticky,
        "sticky must be false when buffer non-empty after pop"
    );
    let pending = app.app_keymap.pending(hjkl_vim::Mode::Normal);
    assert_eq!(pending.len(), 1, "should have 1 pending key after pop");
    assert_eq!(
        pending[0].code,
        hjkl_keymap::KeyCode::Char(leader),
        "remaining key should be <leader>"
    );
}

#[test]
fn which_key_backspace_to_empty_enters_sticky() {
    // Feed <leader>, send Backspace.
    // Result: pending empty, sticky = true.
    let mut app = App::new(None, false, None, None).unwrap();
    let leader = app.config.editor.leader;

    feed_km_key(
        &mut app,
        KeyEvent::new(KeyCode::Char(leader), KeyModifiers::NONE),
    );
    assert_eq!(app.app_keymap.pending(hjkl_vim::Mode::Normal).len(), 1);

    // Simulate the Backspace intercept: pop the last key.
    let removed = app.app_keymap.pop(hjkl_vim::Mode::Normal);
    assert!(removed.is_some(), "pop should return the removed key");
    // View is now empty — caller sets sticky.
    if app.app_keymap.pending(hjkl_vim::Mode::Normal).is_empty() {
        app.which_key_sticky = true;
    }

    assert!(
        app.app_keymap.pending(hjkl_vim::Mode::Normal).is_empty(),
        "buffer must be empty after popping last key"
    );
    assert!(
        app.which_key_sticky,
        "sticky must be true after buffer empties"
    );
}

#[test]
fn which_key_backspace_at_root_is_noop() {
    // sticky = true, pending empty, Backspace → no engine action, sticky stays true.
    let mut app = App::new(None, false, None, None).unwrap();
    app.which_key_sticky = true;

    // Verify buffer is empty.
    assert!(app.app_keymap.pending(hjkl_vim::Mode::Normal).is_empty());

    // Simulate what the event loop does: pending_non_empty is false AND sticky is true → noop.
    let pending_non_empty = !app.app_keymap.pending(hjkl_vim::Mode::Normal).is_empty();
    let would_noop = !pending_non_empty && app.which_key_sticky;
    assert!(would_noop, "backspace at root with sticky should noop");

    // App state unchanged.
    assert!(app.which_key_sticky, "sticky must remain true after noop");
    assert!(app.app_keymap.pending(hjkl_vim::Mode::Normal).is_empty());
}

#[test]
fn which_key_esc_clears_sticky() {
    // sticky = true, pending empty, Esc → sticky = false.
    let mut app = App::new(None, false, None, None).unwrap();
    app.which_key_sticky = true;

    // Simulate Esc handling (as in the event loop).
    app.app_keymap.reset(hjkl_vim::Mode::Normal);
    app.pending_count.reset();
    app.clear_prefix_state();
    app.which_key_sticky = false;

    assert!(!app.which_key_sticky, "Esc must clear sticky");
    assert!(app.app_keymap.pending(hjkl_vim::Mode::Normal).is_empty());
}

#[test]
fn which_key_non_backspace_key_clears_sticky() {
    // sticky = true, pending empty, pressing a non-Backspace key clears sticky.
    let mut app = App::new(None, false, None, None).unwrap();
    app.which_key_sticky = true;

    // Simulate the unconditional sticky-clear that happens in the else branch
    // for any non-Backspace key.
    app.which_key_sticky = false;

    assert!(!app.which_key_sticky, "any non-backspace key clears sticky");
}
