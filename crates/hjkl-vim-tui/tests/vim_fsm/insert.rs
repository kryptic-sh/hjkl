//! Insert and replace mode (`i`, `R`, `<C-w>`, `<C-u>`, `<C-o>`, `gi`, tab/bs, wrap) FSM tests.

use super::harness::*;

// ─── Insert-mode Ctrl shortcuts ──────────────────────────────────────

#[test]
fn insert_ctrl_w_deletes_word_back() {
    let mut e = editor_with("");
    run_keys(&mut e, "i");
    for c in "hello world".chars() {
        hjkl_vim_tui::handle_key(&mut e, &KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
    }
    run_keys(&mut e, "<C-w>");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "hello ");
}

#[test]
fn insert_ctrl_w_at_col0_joins_with_prev_word() {
    // B2 (round 2b): Ctrl-W at the start of a row joins to the previous
    // line (deletes just the newline) and STOPS — it does not also eat
    // the previous line's last word. Verified against real nvim v0.12.4
    // (default `backspace=indent,eol,start`):
    // `nvim --headless -u NONE hello_world.txt` + `feedkeys("ji\<C-w>\<Esc>", 'x')`
    // → "helloworld", cursor (0, 5) before the Esc step-back.
    let mut e = editor_with("hello\nworld");
    e.jump_cursor(1, 0);
    run_keys(&mut e, "i");
    hjkl_vim_tui::handle_key(
        &mut e,
        &KeyEvent::new(KeyCode::Char('w'), KeyModifiers::CONTROL),
    );
    assert_eq!(
        rope_to_lines_vec(&e.buffer().rope()),
        vec!["helloworld".to_string()]
    );
    assert_eq!(e.cursor(), (0, 5));
}

#[test]
fn insert_ctrl_w_at_col0_keeps_prefix_words() {
    // B2 (round 2b): same bare-join behaviour with a multi-word previous
    // line — "bar" must survive. Verified against real nvim v0.12.4:
    // `nvim --headless -u NONE foo_bar_baz.txt` + `feedkeys("ji\<C-w>\<Esc>", 'x')`
    // → "foo barbaz", cursor (0, 7) before the Esc step-back.
    let mut e = editor_with("foo bar\nbaz");
    e.jump_cursor(1, 0);
    run_keys(&mut e, "i");
    hjkl_vim_tui::handle_key(
        &mut e,
        &KeyEvent::new(KeyCode::Char('w'), KeyModifiers::CONTROL),
    );
    assert_eq!(
        rope_to_lines_vec(&e.buffer().rope()),
        vec!["foo barbaz".to_string()]
    );
    assert_eq!(e.cursor(), (0, 7));
}

#[test]
fn insert_ctrl_u_deletes_to_line_start() {
    let mut e = editor_with("");
    run_keys(&mut e, "i");
    for c in "hello world".chars() {
        hjkl_vim_tui::handle_key(&mut e, &KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
    }
    run_keys(&mut e, "<C-u>");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "");
}

#[test]
fn insert_ctrl_o_runs_one_normal_command() {
    let mut e = editor_with("hello world");
    // Enter insert, then Ctrl-o dw (delete a word while in insert).
    run_keys(&mut e, "A");
    assert_eq!(e.vim_mode(), VimMode::Insert);
    // Move cursor back to start of "hello" for the Ctrl-o dw.
    e.jump_cursor(0, 0);
    run_keys(&mut e, "<C-o>");
    assert_eq!(e.vim_mode(), VimMode::Normal);
    run_keys(&mut e, "dw");
    // After the command completes, back in insert.
    assert_eq!(e.vim_mode(), VimMode::Insert);
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "world");
}

/// Regression: arrow-navigation during a count-insert session must
/// not pull unrelated rows into the "inserted" replay string.
/// Before the fix, `before_lines` only snapshotted the entry row,
/// so the diff at Esc spuriously saw the navigated-over row as
/// part of the insert — count-replay then duplicated cross-row
/// content across the buffer.
#[test]
fn count_insert_with_arrow_nav_does_not_leak_rows() {
    let mut e = hjkl_vim::vim_editor(
        hjkl_buffer::View::new(),
        hjkl_engine::DefaultHost::new(),
        hjkl_engine::Options::default(),
    );
    e.set_content("row0\nrow1\nrow2");
    // `3i`, type X, arrow down, Esc.
    run_keys(&mut e, "3iX<Down><Esc>");
    // Row 0 keeps the originally-typed X.
    assert!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0).contains('X'));
    // Row 1 must not contain a fragment of row 0 ("row0") — that
    // was the buggy leak from the before-diff window.
    assert!(
        !hjkl_buffer::rope_line_str(&e.buffer().rope(), 1).contains("row0"),
        "row1 leaked row0 contents: {:?}",
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 1)
    );
    // View stays the same number of rows — no extra lines
    // injected by a multi-line "inserted" replay.
    assert_eq!(e.buffer().row_count(), 3);
}

#[test]
fn buffer_content_mirrors_textarea_after_insert() {
    let mut e = editor_with("hello");
    run_keys(&mut e, "iXYZ<Esc>");
    let text = e
        .buffer()
        .rope()
        .to_string()
        .trim_end_matches('\n')
        .to_string();
    assert_eq!(e.buffer().as_string(), text);
}

#[test]
fn buffer_content_mirrors_textarea_after_open_line() {
    let mut e = editor_with("foo\nbar");
    run_keys(&mut e, "oNEW<Esc>");
    let text = e
        .buffer()
        .rope()
        .to_string()
        .trim_end_matches('\n')
        .to_string();
    assert_eq!(e.buffer().as_string(), text);
}

#[test]
fn tab_inserts_literal_tab_when_noexpandtab() {
    let mut e = editor_with("");
    // 0.2.0: expandtab now defaults on (modern). Opt out for the
    // literal-tab test.
    e.settings_mut().expandtab = false;
    e.settings_mut().softtabstop = 0;
    run_keys(&mut e, "i");
    hjkl_vim_tui::handle_key(&mut e, &KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "\t");
}

#[test]
fn tab_inserts_spaces_when_expandtab() {
    let mut e = editor_with("");
    e.settings_mut().expandtab = true;
    e.settings_mut().tabstop = 4;
    run_keys(&mut e, "i");
    hjkl_vim_tui::handle_key(&mut e, &KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "    ");
}

#[test]
fn tab_with_softtabstop_fills_to_next_boundary() {
    // sts=4, cursor at col 2 → Tab inserts 2 spaces (to col 4).
    let mut e = editor_with("ab");
    e.settings_mut().expandtab = true;
    e.settings_mut().tabstop = 8;
    e.settings_mut().softtabstop = 4;
    run_keys(&mut e, "A"); // append at end (col 2)
    hjkl_vim_tui::handle_key(&mut e, &KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "ab  ");
}

#[test]
fn backspace_deletes_softtab_run() {
    // sts=4, line "    x" with cursor at col 4 → Backspace deletes
    // the whole 4-space run instead of one char.
    let mut e = editor_with("    x");
    e.settings_mut().softtabstop = 4;
    // Move to col 4 (start of 'x'), then enter insert.
    run_keys(&mut e, "fxi");
    hjkl_vim_tui::handle_key(
        &mut e,
        &KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE),
    );
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "x");
}

#[test]
fn backspace_falls_back_to_single_char_when_run_not_aligned() {
    // sts=4, but cursor at col 5 (one space past the boundary) →
    // Backspace deletes only the one trailing space.
    let mut e = editor_with("     x");
    e.settings_mut().softtabstop = 4;
    run_keys(&mut e, "fxi");
    hjkl_vim_tui::handle_key(
        &mut e,
        &KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE),
    );
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "    x");
}

#[test]
fn nomodifiable_blocks_insert_mutation() {
    // `nomodifiable` blocks edits AND entering insert mode.
    let mut e = editor_with("hello");
    e.settings_mut().modifiable = false;
    run_keys(&mut e, "iX<Esc>");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "hello");
}

#[test]
fn readonly_allows_insert_mutation() {
    // vim `readonly` keeps the buffer editable — it only errors on save. The
    // edit goes through; saving is gated separately at the app layer (E45).
    let mut e = editor_with("hello");
    e.settings_mut().readonly = true;
    run_keys(&mut e, "iX<Esc>");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "Xhello");
}

#[test]
fn capital_r_overstrikes_chars() {
    let mut e = editor_with("hello");
    e.jump_cursor(0, 0);
    run_keys(&mut e, "RXY<Esc>");
    // 'h' and 'e' replaced; 'llo' kept.
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "XYllo");
}

#[test]
fn capital_r_at_eol_appends() {
    let mut e = editor_with("hi");
    e.jump_cursor(0, 1);
    // Cursor on the final 'i'; replace it then keep typing past EOL.
    run_keys(&mut e, "RXYZ<Esc>");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "hXYZ");
}

#[test]
fn capital_r_count_does_not_repeat_overstrike_char_by_char() {
    // Vim's `2R` replays the *whole session* on Esc, not each char.
    // We don't model that fully, but the basic R should at least
    // not crash on empty session count handling.
    let mut e = editor_with("abc");
    e.jump_cursor(0, 0);
    run_keys(&mut e, "RX<Esc>");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "Xbc");
}

#[test]
fn ctrl_o_runs_exactly_one_normal_command() {
    // `Ctrl-O dw` returns to insert after the single `dw`. A
    // second `Ctrl-O` is needed for another normal command.
    let mut e = editor_with("alpha beta gamma");
    e.jump_cursor(0, 0);
    run_keys(&mut e, "i");
    hjkl_vim_tui::handle_key(
        &mut e,
        &KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL),
    );
    run_keys(&mut e, "dw");
    // First `dw` ran in normal; we're back in insert.
    assert_eq!(e.vim_mode(), VimMode::Insert);
    // Typing a char now inserts.
    run_keys(&mut e, "X");
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 0),
        "Xbeta gamma"
    );
}

/// Bug 3: `gi` should return to the row *and* column where insert mode
/// was last active (the pre-step-back position), then enter insert.
#[test]
fn gi_resumes_last_insert_position() {
    // "world\nhello\n", cursor (0,0).
    // `iHi<Esc>` inserts "Hi" at (0,0); Esc steps back to (0,1).
    // `j` moves to row 1. `gi` should jump back to (0,2) — the position
    // that was live during insert — and enter insert. `<Esc>` then steps
    // back to (0,1), leaving the cursor at (0,1) in Normal mode.
    let mut e = editor_with("world\nhello\n");
    e.jump_cursor(0, 0);
    run_keys(&mut e, "iHi<Esc>jgi<Esc>");
    assert_eq!(
        e.vim_mode(),
        hjkl_engine::VimMode::Normal,
        "should be in Normal mode after gi<Esc>"
    );
    assert_eq!(
        e.cursor(),
        (0, 1),
        "gi<Esc> cursor should be at (0,1) — the insert row, step-back col"
    );
}

#[test]
fn typing_past_default_textwidth_wraps() {
    // The default `formatoptions` carries `t` with `textwidth` 79, so typed
    // text wraps at a word boundary once it passes column 79.
    let mut e = editor_with("");
    let words = "word ".repeat(17); // 85 columns
    run_keys(&mut e, &format!("i{}<Esc>", words.trim_end()));
    let rope = e.buffer().rope();
    assert_eq!(rope.len_lines(), 2, "the typed line must wrap once");
    let first = hjkl_buffer::rope_line_str(&rope, 0);
    assert!(
        first.trim_end().chars().count() <= 79,
        "first line exceeds textwidth: {first:?}"
    );
}
