//! Search (`/`, `?`, `*`, `#`, `n`/`N`, search history, `wrapscan`/`smartcase`) FSM tests.

use super::harness::*;

#[test]
fn star_finds_next_occurrence() {
    let mut e = editor_with("foo bar foo baz");
    run_keys(&mut e, "*");
    assert_eq!(e.cursor().1, 8);
}

#[test]
fn star_skips_substring_match() {
    // `*` uses `\bfoo\b` so `foobar` is *not* a hit; cursor wraps
    // back to the original `foo` at col 0.
    let mut e = editor_with("foo foobar baz");
    run_keys(&mut e, "*");
    assert_eq!(e.cursor().1, 0);
}

#[test]
fn g_star_matches_substring() {
    // `g*` drops the boundary; from `foo` at col 0 the next hit is
    // inside `foobar` (col 4).
    let mut e = editor_with("foo foobar baz");
    run_keys(&mut e, "g*");
    assert_eq!(e.cursor().1, 4);
}

#[test]
fn g_pound_matches_substring_backward() {
    // Start on the last `foo`; `g#` walks backward and lands inside
    // `foobar` (col 4).
    let mut e = editor_with("foo foobar baz foo");
    run_keys(&mut e, "$b");
    assert_eq!(e.cursor().1, 15);
    run_keys(&mut e, "g#");
    assert_eq!(e.cursor().1, 4);
}

#[test]
fn n_repeats_last_search_forward() {
    let mut e = editor_with("foo bar foo baz foo");
    // `/foo<CR>` jumps past the cursor's current cell, so from
    // col 0 the first hit is the second `foo` at col 8.
    run_keys(&mut e, "/foo<CR>");
    assert_eq!(e.cursor().1, 8);
    run_keys(&mut e, "n");
    assert_eq!(e.cursor().1, 16);
}

#[test]
fn shift_n_reverses_search() {
    let mut e = editor_with("foo bar foo baz foo");
    run_keys(&mut e, "/foo<CR>");
    run_keys(&mut e, "n");
    assert_eq!(e.cursor().1, 16);
    run_keys(&mut e, "N");
    assert_eq!(e.cursor().1, 8);
}

#[test]
fn n_noop_without_pattern() {
    let mut e = editor_with("foo bar");
    run_keys(&mut e, "n");
    assert_eq!(e.cursor(), (0, 0));
}

// ─── Reverse word search ──────────────────────────────────────────────

#[test]
fn hash_finds_previous_occurrence() {
    let mut e = editor_with("foo bar foo baz foo");
    // Move to the third 'foo' then #.
    e.jump_cursor(0, 16);
    run_keys(&mut e, "#");
    assert_eq!(e.cursor().1, 8);
}

// ─── `/` / `?` search prompt ─────────────────────────────────────────

#[test]
fn slash_opens_forward_search_prompt() {
    let mut e = editor_with("hello world");
    run_keys(&mut e, "/");
    let p = e.search_prompt().expect("prompt should be active");
    assert!(p.text.is_empty());
    assert!(p.forward);
}

#[test]
fn question_opens_backward_search_prompt() {
    let mut e = editor_with("hello world");
    run_keys(&mut e, "?");
    let p = e.search_prompt().expect("prompt should be active");
    assert!(!p.forward);
}

#[test]
fn search_prompt_typing_updates_pattern_live() {
    let mut e = editor_with("foo bar\nbaz");
    run_keys(&mut e, "/bar");
    assert_eq!(e.search_prompt().unwrap().text, "bar");
    // Pattern set on the engine search state for live highlight.
    assert!(e.search_state().pattern.is_some());
}

#[test]
fn search_prompt_backspace_and_enter() {
    let mut e = editor_with("hello world\nagain");
    run_keys(&mut e, "/worlx");
    hjkl_vim_tui::handle_key(
        &mut e,
        &KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE),
    );
    assert_eq!(e.search_prompt().unwrap().text, "worl");
    hjkl_vim_tui::handle_key(&mut e, &KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    // Prompt closed, last_search set, cursor advanced to match.
    assert!(e.search_prompt().is_none());
    assert_eq!(e.last_search(), Some("worl".to_string()));
    assert_eq!(e.cursor(), (0, 6));
}

#[test]
fn empty_search_prompt_enter_repeats_last_search() {
    let mut e = editor_with("foo bar foo baz foo");
    run_keys(&mut e, "/foo");
    hjkl_vim_tui::handle_key(&mut e, &KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(e.cursor().1, 8);
    // Empty `/<CR>` should advance to the next match, not clear last_search.
    run_keys(&mut e, "/");
    hjkl_vim_tui::handle_key(&mut e, &KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(e.cursor().1, 16);
    assert_eq!(e.last_search(), Some("foo".to_string()));
}

#[test]
fn search_history_records_committed_patterns() {
    let mut e = editor_with("alpha beta gamma");
    run_keys(&mut e, "/alpha<CR>");
    run_keys(&mut e, "/beta<CR>");
    // Newest entry at the back.
    let history = e.search_history().to_vec();
    assert_eq!(history, vec!["alpha", "beta"]);
}

#[test]
fn search_history_dedupes_consecutive_repeats() {
    let mut e = editor_with("foo bar foo");
    run_keys(&mut e, "/foo<CR>");
    run_keys(&mut e, "/foo<CR>");
    run_keys(&mut e, "/bar<CR>");
    run_keys(&mut e, "/bar<CR>");
    // Two distinct entries; the duplicates collapsed.
    assert_eq!(e.search_history().to_vec(), vec!["foo", "bar"]);
}

#[test]
fn ctrl_p_walks_history_backward() {
    let mut e = editor_with("alpha beta gamma");
    run_keys(&mut e, "/alpha<CR>");
    run_keys(&mut e, "/beta<CR>");
    // Open a fresh prompt; Ctrl-P pulls in the newest entry.
    run_keys(&mut e, "/");
    assert_eq!(e.search_prompt().unwrap().text, "");
    hjkl_vim_tui::handle_key(
        &mut e,
        &KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL),
    );
    assert_eq!(e.search_prompt().unwrap().text, "beta");
    hjkl_vim_tui::handle_key(
        &mut e,
        &KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL),
    );
    assert_eq!(e.search_prompt().unwrap().text, "alpha");
    // At the oldest entry; further Ctrl-P is a no-op.
    hjkl_vim_tui::handle_key(
        &mut e,
        &KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL),
    );
    assert_eq!(e.search_prompt().unwrap().text, "alpha");
}

#[test]
fn ctrl_n_walks_history_forward_after_ctrl_p() {
    let mut e = editor_with("a b c");
    run_keys(&mut e, "/a<CR>");
    run_keys(&mut e, "/b<CR>");
    run_keys(&mut e, "/c<CR>");
    run_keys(&mut e, "/");
    // Walk back to "a", then forward again.
    for _ in 0..3 {
        hjkl_vim_tui::handle_key(
            &mut e,
            &KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL),
        );
    }
    assert_eq!(e.search_prompt().unwrap().text, "a");
    hjkl_vim_tui::handle_key(
        &mut e,
        &KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL),
    );
    assert_eq!(e.search_prompt().unwrap().text, "b");
    hjkl_vim_tui::handle_key(
        &mut e,
        &KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL),
    );
    assert_eq!(e.search_prompt().unwrap().text, "c");
    // Past the newest — stays at "c".
    hjkl_vim_tui::handle_key(
        &mut e,
        &KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL),
    );
    assert_eq!(e.search_prompt().unwrap().text, "c");
}

#[test]
fn typing_after_history_walk_resets_cursor() {
    let mut e = editor_with("foo");
    run_keys(&mut e, "/foo<CR>");
    run_keys(&mut e, "/");
    hjkl_vim_tui::handle_key(
        &mut e,
        &KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL),
    );
    assert_eq!(e.search_prompt().unwrap().text, "foo");
    // User edits — append a char. Next Ctrl-P should restart from
    // the newest entry, not continue walking older.
    hjkl_vim_tui::handle_key(
        &mut e,
        &KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE),
    );
    assert_eq!(e.search_prompt().unwrap().text, "foox");
    hjkl_vim_tui::handle_key(
        &mut e,
        &KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL),
    );
    assert_eq!(e.search_prompt().unwrap().text, "foo");
}

#[test]
fn empty_backward_search_prompt_enter_repeats_last_search() {
    let mut e = editor_with("foo bar foo baz foo");
    // Forward to col 8, then `?<CR>` should walk backward to col 0.
    run_keys(&mut e, "/foo");
    hjkl_vim_tui::handle_key(&mut e, &KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(e.cursor().1, 8);
    run_keys(&mut e, "?");
    hjkl_vim_tui::handle_key(&mut e, &KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(e.cursor().1, 0);
    assert_eq!(e.last_search(), Some("foo".to_string()));
}

#[test]
fn search_prompt_esc_cancels_but_keeps_last_search() {
    let mut e = editor_with("foo bar\nbaz");
    run_keys(&mut e, "/bar");
    hjkl_vim_tui::handle_key(&mut e, &KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(e.search_prompt().is_none());
    assert_eq!(e.last_search(), Some("bar".to_string()));
}

#[test]
fn search_then_n_and_shift_n_navigate() {
    let mut e = editor_with("foo bar foo baz foo");
    run_keys(&mut e, "/foo");
    hjkl_vim_tui::handle_key(&mut e, &KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    // `/foo` + Enter jumps forward; we land on the next match after col 0.
    assert_eq!(e.cursor().1, 8);
    run_keys(&mut e, "n");
    assert_eq!(e.cursor().1, 16);
    run_keys(&mut e, "N");
    assert_eq!(e.cursor().1, 8);
}

#[test]
fn question_mark_searches_backward_on_enter() {
    let mut e = editor_with("foo bar foo baz");
    e.jump_cursor(0, 10);
    run_keys(&mut e, "?foo");
    hjkl_vim_tui::handle_key(&mut e, &KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    // Cursor jumps backward to the closest match before col 10.
    assert_eq!(e.cursor(), (0, 8));
}

#[test]
fn wrapscan_off_blocks_wrap_around() {
    let mut e = editor_with("first\nsecond\nthird\n");
    e.settings_mut().wrapscan = false;
    // Place cursor on row 2 ("third") and search for "first".
    e.jump_cursor(2, 0);
    run_keys(&mut e, "/first<CR>");
    // No wrap → cursor stays on row 2.
    assert_eq!(e.cursor().0, 2, "wrapscan off should block wrap");
    // Re-enable wrapscan and try again.
    e.settings_mut().wrapscan = true;
    run_keys(&mut e, "/first<CR>");
    assert_eq!(e.cursor().0, 0, "wrapscan on should wrap to row 0");
}

#[test]
fn smartcase_uppercase_pattern_stays_sensitive() {
    let mut e = editor_with("foo\nFoo\nBAR\n");
    e.settings_mut().ignore_case = true;
    e.settings_mut().smartcase = true;
    // All-lowercase pattern → ignorecase wins → compiled regex
    // is case-insensitive.
    run_keys(&mut e, "/foo<CR>");
    let r1 = e
        .search_state()
        .pattern
        .as_ref()
        .unwrap()
        .as_str()
        .to_string();
    assert!(r1.starts_with("(?i)"), "lowercase under smartcase: {r1}");
    // Uppercase letter → smartcase flips back to case-sensitive.
    run_keys(&mut e, "/Foo<CR>");
    let r2 = e
        .search_state()
        .pattern
        .as_ref()
        .unwrap()
        .as_str()
        .to_string();
    assert!(!r2.starts_with("(?i)"), "mixed-case under smartcase: {r2}");
}

#[test]
fn n_after_question_mark_keeps_walking_backward() {
    // After committing a `?` search, `n` should continue in the
    // backward direction; `N` flips forward.
    let mut e = editor_with("foo bar foo baz foo end");
    e.jump_cursor(0, 22);
    run_keys(&mut e, "?foo<CR>");
    assert_eq!(e.cursor().1, 16);
    run_keys(&mut e, "n");
    assert_eq!(e.cursor().1, 8);
    run_keys(&mut e, "N");
    assert_eq!(e.cursor().1, 16);
}

/// A search hit is an explicit jump: vim resets `curswant` to the column the
/// cursor landed on, so the next `j`/`k` aims at the match's column rather
/// than at whatever column a previous vertical motion established.
///
/// `n`/`N` always got this right (they run through the motion dispatch, which
/// ends in `apply_sticky_col`); the `/` and `?` prompt commits did not, since
/// they call `search_advance_*` on the engine directly.
#[test]
fn search_commit_sets_sticky_col_to_the_match_column() {
    let mut e = editor_with("ab\n0123456789target0123\nzzzzzzzzzzzzzzzzzzzzzz");
    run_keys(&mut e, "j");
    assert_eq!(e.sticky_col(), Some(0), "j establishes the sticky column");

    run_keys(&mut e, "/target<CR>");
    assert_eq!(e.cursor(), (1, 10), "search lands on the match");
    assert_eq!(
        e.sticky_col(),
        Some(10),
        "the search hit must reset the sticky column to the match column"
    );

    run_keys(&mut e, "j");
    assert_eq!(
        e.cursor(),
        (2, 10),
        "j aims at the match column, not the old one"
    );
}

/// Backward `?` commit takes the same path and must behave identically.
/// Landing on a SHORT row proves which sticky value is live: clamped from 10
/// gives col 1, a stale 0 gives col 0.
#[test]
fn backward_search_commit_sets_sticky_col() {
    let mut e = editor_with("0123456789target0123\nab\nzzzzzzzzzzzzzzzzzzzzzz");
    run_keys(&mut e, "j");
    run_keys(&mut e, "?target<CR>");
    assert_eq!(e.cursor(), (0, 10));
    assert_eq!(e.sticky_col(), Some(10));

    run_keys(&mut e, "j");
    assert_eq!(e.cursor(), (1, 1), "clamped to the short row from col 10");
}
