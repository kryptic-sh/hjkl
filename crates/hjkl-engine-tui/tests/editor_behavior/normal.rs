//! Editor core, normal-mode primitive, and FSM state accessor tests.

use super::harness::*;

#[test]
fn intern_style_dedups_engine_native_styles() {
    use hjkl_engine::types::{
        Attrs,
        Color,
        Style,
    };
    let mut e = hjkl_vim::vim_editor(
        hjkl_buffer::View::new(),
        hjkl_engine::types::DefaultHost::new(),
        hjkl_engine::types::Options::default(),
    );
    let s = Style {
        fg: Some(Color(255, 0, 0)),
        bg: None,
        attrs: Attrs::BOLD,
    };
    let id_a = e.intern_style(s);
    // Re-interning the same engine style returns the same id.
    let id_b = e.intern_style(s);
    assert_eq!(id_a, id_b);
    // Engine accessor returns the same style back.
    let back = e.engine_style_at(id_a).expect("interned");
    assert_eq!(back, s);
}

#[test]
fn engine_style_at_out_of_range_returns_none() {
    let e = hjkl_vim::vim_editor(
        hjkl_buffer::View::new(),
        hjkl_engine::types::DefaultHost::new(),
        hjkl_engine::types::Options::default(),
    );
    assert!(e.engine_style_at(99).is_none());
}

#[test]
fn options_bridge_roundtrip() {
    let mut e = hjkl_vim::vim_editor(
        hjkl_buffer::View::new(),
        hjkl_engine::types::DefaultHost::new(),
        hjkl_engine::types::Options::default(),
    );
    let opts = e.current_options();
    // 0.2.0: defaults flipped to modern editor norms — 4-space soft tabs.
    assert_eq!(opts.shiftwidth, 4);
    assert_eq!(opts.tabstop, 4);

    let new_opts = hjkl_engine::types::Options {
        shiftwidth: 4,
        tabstop: 2,
        ignorecase: true,
        ..hjkl_engine::types::Options::default()
    };
    e.apply_options(&new_opts);

    let after = e.current_options();
    assert_eq!(after.shiftwidth, 4);
    assert_eq!(after.tabstop, 2);
    assert!(after.ignorecase);
}

#[test]
fn selection_highlight_none_in_normal() {
    let mut e = hjkl_vim::vim_editor(
        hjkl_buffer::View::new(),
        hjkl_engine::types::DefaultHost::new(),
        hjkl_engine::types::Options::default(),
    );
    e.set_content("hello");
    assert!(e.selection_highlight().is_none());
}

#[test]
fn highlights_emit_search_matches() {
    use hjkl_engine::types::HighlightKind;
    let mut e = hjkl_vim::vim_editor(
        hjkl_buffer::View::new(),
        hjkl_engine::types::DefaultHost::new(),
        hjkl_engine::types::Options::default(),
    );
    e.set_content("foo bar foo\nbaz qux\n");
    // 0.0.35: arm via the engine search state. The buffer
    // accessor still works (deprecated) but new code goes
    // through Editor.
    e.set_search_pattern(Some(regex::Regex::new("foo").unwrap()));
    let hs = e.highlights_for_line(0);
    assert_eq!(hs.len(), 2);
    for h in &hs {
        assert_eq!(h.kind, HighlightKind::SearchMatch);
        assert_eq!(h.range.start.line, 0);
        assert_eq!(h.range.end.line, 0);
    }
}

#[test]
fn highlights_empty_without_pattern() {
    let mut e = hjkl_vim::vim_editor(
        hjkl_buffer::View::new(),
        hjkl_engine::types::DefaultHost::new(),
        hjkl_engine::types::Options::default(),
    );
    e.set_content("foo bar");
    assert!(e.highlights_for_line(0).is_empty());
}

#[test]
fn highlights_empty_for_out_of_range_line() {
    let mut e = hjkl_vim::vim_editor(
        hjkl_buffer::View::new(),
        hjkl_engine::types::DefaultHost::new(),
        hjkl_engine::types::Options::default(),
    );
    e.set_content("foo");
    e.set_search_pattern(Some(regex::Regex::new("foo").unwrap()));
    assert!(e.highlights_for_line(99).is_empty());
}

#[test]
fn snapshot_roundtrips_through_restore() {
    use hjkl_engine::types::SnapshotMode;
    let mut e = hjkl_vim::vim_editor(
        hjkl_buffer::View::new(),
        hjkl_engine::types::DefaultHost::new(),
        hjkl_engine::types::Options::default(),
    );
    e.set_content("alpha\nbeta\ngamma");
    e.jump_cursor(2, 3);
    let snap = e.take_snapshot();
    assert_eq!(snap.mode, SnapshotMode::Normal);
    assert_eq!(snap.cursor, (2, 3));
    assert_eq!(snap.lines.len(), 3);

    let mut other = hjkl_vim::vim_editor(
        hjkl_buffer::View::new(),
        hjkl_engine::types::DefaultHost::new(),
        hjkl_engine::types::Options::default(),
    );
    other.restore_snapshot(snap).expect("restore");
    assert_eq!(other.cursor(), (2, 3));
    assert_eq!(other.buffer().row_count(), 3);
}

#[test]
fn restore_snapshot_rejects_version_mismatch() {
    let mut e = hjkl_vim::vim_editor(
        hjkl_buffer::View::new(),
        hjkl_engine::types::DefaultHost::new(),
        hjkl_engine::types::Options::default(),
    );
    let mut snap = e.take_snapshot();
    snap.version = 9999;
    match e.restore_snapshot(snap) {
        Err(hjkl_engine::EngineError::SnapshotVersion(got, want)) => {
            assert_eq!(got, 9999);
            assert_eq!(want, hjkl_engine::types::EditorSnapshot::VERSION);
        }
        other => panic!("expected SnapshotVersion err, got {other:?}"),
    }
}

#[test]
fn take_content_change_returns_some_on_first_dirty() {
    let mut e = hjkl_vim::vim_editor(
        hjkl_buffer::View::new(),
        hjkl_engine::types::DefaultHost::new(),
        hjkl_engine::types::Options::default(),
    );
    e.set_content("hello");
    let first = e.take_content_change();
    assert!(first.is_some());
    let second = e.take_content_change();
    assert!(second.is_none());
}

/// Contract that the TUI drain relies on: `set_content` flags the
/// editor dirty (so the next `take_dirty` call reports the change),
/// and a second `take_dirty` returns `false` after consumption. The
/// TUI drains this flag after every programmatic content load so
/// opening a tab doesn't get mistaken for a user edit and mark the
/// tab dirty (which would then trigger the quit-prompt on `:q`).
#[test]
fn set_content_dirties_then_take_dirty_clears() {
    let mut e = hjkl_vim::vim_editor(
        hjkl_buffer::View::new(),
        hjkl_engine::types::DefaultHost::new(),
        hjkl_engine::types::Options::default(),
    );
    e.set_content("hello");
    assert!(
        e.take_dirty(),
        "set_content should leave content_dirty=true"
    );
    assert!(!e.take_dirty(), "take_dirty should clear the flag");
}

#[test]
fn content_arc_cache_invalidated_by_set_content() {
    let mut e = hjkl_vim::vim_editor(
        hjkl_buffer::View::new(),
        hjkl_engine::types::DefaultHost::new(),
        hjkl_engine::types::Options::default(),
    );
    e.set_content("one");
    let a = e.content_arc();
    e.set_content("two");
    let b = e.content_arc();
    assert!(!std::sync::Arc::ptr_eq(&a, &b));
    assert!(b.starts_with("two"));
}

// ── lnum_width ──────────────────────────────────────────────────────────

#[test]
fn lnum_width_numberwidth_floor_enforced() {
    let mut e = hjkl_vim::vim_editor(
        hjkl_buffer::View::new(),
        hjkl_engine::types::DefaultHost::new(),
        hjkl_engine::types::Options::default(),
    );
    // Default: number=true, numberwidth=4; buffer has 1 line → digits=1,
    // needed=2 which is less than floor of 4.
    e.set_content("single line");
    assert_eq!(e.lnum_width(), 4, "should be floored to numberwidth (4)");
}

#[test]
fn lnum_width_zero_when_both_flags_off() {
    let mut e = hjkl_vim::vim_editor(
        hjkl_buffer::View::new(),
        hjkl_engine::types::DefaultHost::new(),
        hjkl_engine::types::Options {
            number: false,
            relativenumber: false,
            ..hjkl_engine::types::Options::default()
        },
    );
    e.set_content("some content");
    assert_eq!(
        e.lnum_width(),
        0,
        "gutter should be 0 when number flags are off"
    );
}

// ── Patch B (0.0.29): Host trait wired into Editor ──

#[test]
fn host_clipboard_round_trip_via_default_host() {
    // DefaultHost stores write_clipboard in-memory; read_clipboard
    // returns the most recent payload.
    let mut e = hjkl_vim::vim_editor(
        hjkl_buffer::View::new(),
        hjkl_engine::types::DefaultHost::new(),
        hjkl_engine::types::Options::default(),
    );
    e.host_mut().write_clipboard("payload".to_string());
    assert_eq!(e.host_mut().read_clipboard().as_deref(), Some("payload"));
}

// ── ContentEdit emission ─────────────────────────────────────────

#[test]
fn content_edit_insert_char_at_origin() {
    let mut e = fresh_editor("");
    let _ = e.mutate_edit(hjkl_buffer::Edit::InsertChar {
        at: hjkl_buffer::Position::new(0, 0),
        ch: 'a',
    });
    let edits = e.take_content_edits();
    assert_eq!(edits.len(), 1);
    let ce = &edits[0];
    assert_eq!(ce.start_byte, 0);
    assert_eq!(ce.old_end_byte, 0);
    assert_eq!(ce.new_end_byte, 1);
    assert_eq!(ce.start_position, (0, 0));
    assert_eq!(ce.old_end_position, (0, 0));
    assert_eq!(ce.new_end_position, (0, 1));
}

#[test]
fn content_edit_insert_str_multiline() {
    // View "x\ny" — insert "ab\ncd" at end of row 0.
    let mut e = fresh_editor("x\ny");
    let _ = e.mutate_edit(hjkl_buffer::Edit::InsertStr {
        at: hjkl_buffer::Position::new(0, 1),
        text: "ab\ncd".into(),
    });
    let edits = e.take_content_edits();
    assert_eq!(edits.len(), 1);
    let ce = &edits[0];
    assert_eq!(ce.start_byte, 1);
    assert_eq!(ce.old_end_byte, 1);
    assert_eq!(ce.new_end_byte, 1 + 5);
    assert_eq!(ce.start_position, (0, 1));
    // Insertion contains one '\n', so row+1, col = bytes after last '\n' = 2.
    assert_eq!(ce.new_end_position, (1, 2));
}

#[test]
fn content_edit_delete_range_charwise() {
    // "abcdef" — delete chars 1..4 ("bcd").
    let mut e = fresh_editor("abcdef");
    let _ = e.mutate_edit(hjkl_buffer::Edit::DeleteRange {
        start: hjkl_buffer::Position::new(0, 1),
        end: hjkl_buffer::Position::new(0, 4),
        kind: hjkl_buffer::MotionKind::Char,
    });
    let edits = e.take_content_edits();
    assert_eq!(edits.len(), 1);
    let ce = &edits[0];
    assert_eq!(ce.start_byte, 1);
    assert_eq!(ce.old_end_byte, 4);
    assert_eq!(ce.new_end_byte, 1);
    assert!(ce.old_end_byte > ce.new_end_byte);
}

#[test]
fn content_edit_set_content_resets() {
    let mut e = fresh_editor("foo");
    let _ = e.mutate_edit(hjkl_buffer::Edit::InsertChar {
        at: hjkl_buffer::Position::new(0, 0),
        ch: 'X',
    });
    // set_content should clear queued edits and raise the reset
    // flag on the next take_content_reset.
    e.set_content("brand new");
    assert!(e.take_content_reset());
    // Subsequent call clears the flag.
    assert!(!e.take_content_reset());
    // Edits cleared on reset.
    assert!(e.take_content_edits().is_empty());
}

#[test]
fn content_edit_multiple_replaces_in_order() {
    // Three Replace edits applied left-to-right (mimics the
    // substitute path's per-match Replace fan-out). Verify each
    // mutation queues exactly one ContentEdit and they're drained
    // in source-order with structurally valid byte spans.
    let mut e = fresh_editor("xax xbx xcx");
    let _ = e.take_content_edits();
    let _ = e.take_content_reset();
    // Replace each "x" with "yy", left to right. After each replace,
    // the next match's char-col shifts by +1 (since "yy" is 1 char
    // longer than "x" but they're both ASCII so byte = char here).
    let positions = [(0usize, 0usize), (0, 4), (0, 8)];
    for (row, col) in positions {
        let _ = e.mutate_edit(hjkl_buffer::Edit::Replace {
            start: hjkl_buffer::Position::new(row, col),
            end: hjkl_buffer::Position::new(row, col + 1),
            with: "yy".into(),
        });
    }
    let edits = e.take_content_edits();
    assert_eq!(edits.len(), 3);
    for ce in &edits {
        assert!(ce.start_byte <= ce.old_end_byte);
        assert!(ce.start_byte <= ce.new_end_byte);
    }
    // Document order.
    for w in edits.windows(2) {
        assert!(w[0].start_byte <= w[1].start_byte);
    }
}

#[test]
fn replace_char_at_replaces_single_char_under_cursor() {
    // Matches vim's `rx` semantics: replace char under cursor.
    let mut e = fresh_editor("abc");
    e.jump_cursor(0, 1); // cursor on 'b'
    e.replace_char_at('X', 1);
    let got = e.content();
    let got = got.trim_end_matches('\n');
    assert_eq!(
        got, "aXc",
        "replace_char_at(X, 1) must replace 'b' with 'X'"
    );
    // Cursor stays on the replaced char.
    assert_eq!(e.cursor(), (0, 1));
}

#[test]
fn replace_char_at_count_replaces_multiple_chars() {
    // `3rx` in vim replaces 3 chars starting at cursor.
    let mut e = fresh_editor("abcde");
    e.jump_cursor(0, 0);
    e.replace_char_at('Z', 3);
    let got = e.content();
    let got = got.trim_end_matches('\n');
    assert_eq!(
        got, "ZZZde",
        "replace_char_at(Z, 3) must replace first 3 chars"
    );
}

// ── Phase 6.2: normal-mode primitive tests (kryptic-sh/hjkl#88) ─────────

// ── Insert-mode entry ────────────────────────────────────────────────────

#[test]
fn enter_insert_i_lands_in_insert_at_cursor() {
    let mut e = normal_editor("hello");
    e.jump_cursor(0, 2);
    e.enter_insert_i(1);
    assert_eq!(e.vim_mode(), hjkl_engine::VimMode::Insert);
    assert_eq!(e.cursor(), (0, 2));
}

#[test]
fn enter_insert_shift_i_moves_to_first_non_blank_then_insert() {
    let mut e = normal_editor("  hello");
    e.jump_cursor(0, 5);
    e.enter_insert_shift_i(1);
    assert_eq!(e.vim_mode(), hjkl_engine::VimMode::Insert);
    // First non-blank of "  hello" is col 2.
    assert_eq!(e.cursor().1, 2);
}

#[test]
fn enter_insert_a_advances_one_then_insert() {
    let mut e = normal_editor("hello");
    e.jump_cursor(0, 0);
    e.enter_insert_a(1);
    assert_eq!(e.vim_mode(), hjkl_engine::VimMode::Insert);
    assert_eq!(e.cursor().1, 1);
}

#[test]
fn enter_insert_shift_a_lands_at_eol() {
    let mut e = normal_editor("hello");
    e.enter_insert_shift_a(1);
    assert_eq!(e.vim_mode(), hjkl_engine::VimMode::Insert);
    assert_eq!(e.cursor().1, 5);
}

#[test]
fn open_line_below_creates_new_line_and_insert() {
    let mut e = normal_editor("hello\nworld");
    e.open_line_below(1);
    assert_eq!(e.vim_mode(), hjkl_engine::VimMode::Insert);
    assert_eq!(e.buffer().row_count(), 3);
}

#[test]
fn open_line_above_creates_line_before_cursor() {
    let mut e = normal_editor("hello\nworld");
    e.jump_cursor(1, 0);
    e.open_line_above(1);
    assert_eq!(e.vim_mode(), hjkl_engine::VimMode::Insert);
    assert_eq!(e.buffer().row_count(), 3);
    assert_eq!(e.cursor().0, 1);
}

#[test]
fn open_line_above_at_row_0_creates_blank_first_line() {
    let mut e = normal_editor("hello");
    e.open_line_above(1);
    assert_eq!(e.vim_mode(), hjkl_engine::VimMode::Insert);
    // New blank line is row 0; old "hello" is row 1.
    assert_eq!(e.cursor().0, 0);
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 1), "hello");
}

#[test]
fn enter_replace_mode_sets_insert_mode() {
    let mut e = normal_editor("hello");
    e.enter_replace_mode(1);
    assert_eq!(e.vim_mode(), hjkl_engine::VimMode::Insert);
}

// ── Char / line ops ──────────────────────────────────────────────────────

#[test]
fn delete_char_forward_removes_one_char() {
    let mut e = normal_editor("hello");
    e.jump_cursor(0, 1);
    e.delete_char_forward(1);
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "hllo");
}

#[test]
fn delete_char_forward_count_5_removes_five() {
    let mut e = normal_editor("hello world");
    e.delete_char_forward(5);
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), " world");
}

#[test]
fn delete_char_forward_noop_on_empty_line() {
    let mut e = normal_editor("");
    let before = e.content().to_string();
    e.delete_char_forward(1);
    // Empty buffer: no chars to delete, content unchanged.
    assert_eq!(e.content(), before.as_str());
}

#[test]
fn delete_char_backward_removes_char_before_cursor() {
    let mut e = normal_editor("hello");
    e.jump_cursor(0, 3);
    e.delete_char_backward(1);
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "helo");
}

#[test]
fn delete_char_backward_noop_at_col_0() {
    let mut e = normal_editor("hello");
    e.jump_cursor(0, 0);
    e.delete_char_backward(1);
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "hello");
}

#[test]
fn substitute_char_deletes_and_enters_insert() {
    let mut e = normal_editor("hello");
    e.jump_cursor(0, 0);
    e.substitute_char(1);
    assert_eq!(e.vim_mode(), hjkl_engine::VimMode::Insert);
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "ello");
}

#[test]
fn substitute_char_count_3_deletes_three() {
    let mut e = normal_editor("hello");
    e.substitute_char(3);
    assert_eq!(e.vim_mode(), hjkl_engine::VimMode::Insert);
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "lo");
}

#[test]
fn substitute_line_clears_content_and_enters_insert() {
    let mut e = normal_editor("hello world");
    e.substitute_line(1);
    assert_eq!(e.vim_mode(), hjkl_engine::VimMode::Insert);
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "");
}

#[test]
fn delete_to_eol_removes_from_cursor_to_end() {
    let mut e = normal_editor("hello world");
    e.jump_cursor(0, 5);
    e.delete_to_eol(1);
    // col 5 is ' ' — deletes " world", leaving "hello".
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "hello");
}

#[test]
fn delete_to_eol_noop_when_cursor_past_end() {
    let mut e = normal_editor("hi");
    e.jump_cursor(0, 2);
    e.delete_to_eol(1);
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "hi");
}

#[test]
fn change_to_eol_enters_insert() {
    let mut e = normal_editor("hello world");
    e.jump_cursor(0, 5);
    e.change_to_eol(1);
    assert_eq!(e.vim_mode(), hjkl_engine::VimMode::Insert);
    // col 5 is ' ' — deletes " world", leaving "hello".
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "hello");
}

#[test]
fn yank_to_eol_fills_register() {
    let mut e = normal_editor("hello world");
    e.jump_cursor(0, 6);
    e.yank_to_eol(1);
    // Yank does not change mode.
    assert_eq!(e.vim_mode(), hjkl_engine::VimMode::Normal);
    // Unnamed register holds the yanked text (col 6 is 'w' in "world").
    assert!(e.with_registers(
        |r| r.unnamed.text.starts_with("world") || r.unnamed.text.contains("world")
    ));
}

#[test]
fn join_line_merges_next_line_with_space() {
    let mut e = normal_editor("foo\nbar");
    e.join_line(1);
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "foo bar");
}

#[test]
fn join_line_count_2_merges_two_lines() {
    let mut e = normal_editor("a\nb\nc");
    e.join_line(2);
    // vim `[count]J` joins `count` lines (`count - 1` joins): `2J` merges the
    // current line with the one below → "a b", leaving "c".
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "a b");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 1), "c");
}

#[test]
fn join_line_count_3_merges_three_lines() {
    let mut e = normal_editor("a\nb\nc\nd");
    e.join_line(3);
    // `3J` joins three lines (two joins) → "a b c", leaving "d".
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "a b c");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 1), "d");
}

#[test]
fn counted_join_is_a_single_undo_step() {
    // nvim reverts `3J` with one `u`, not one per join. The whole counted
    // command must land as a single undo entry.
    let mut e = normal_editor("a\nb\nc\nd");
    e.join_line(3);
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "a b c");
    e.undo();
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 0),
        "a",
        "one `u` after 3J must restore all three lines"
    );
}

#[test]
fn counted_toggle_case_is_a_single_undo_step() {
    // nvim reverts `3~` with one `u`, not one per char.
    let mut e = normal_editor("hello");
    e.toggle_case_at_cursor(3);
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "HELlo");
    e.undo();
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 0),
        "hello",
        "one `u` after 3~ must restore all three chars"
    );
}

#[test]
fn join_line_noop_on_last_line() {
    let mut e = normal_editor("only");
    e.join_line(1);
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "only");
}

#[test]
fn toggle_case_at_cursor_flips_letter() {
    let mut e = normal_editor("hello");
    e.toggle_case_at_cursor(1);
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "Hello");
}

#[test]
fn toggle_case_at_cursor_count_3_flips_three() {
    let mut e = normal_editor("hello");
    e.toggle_case_at_cursor(3);
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "HELlo");
}

// ── Undo / redo round-trip ───────────────────────────────────────────────

#[test]
fn undo_redo_roundtrip_via_public_methods() {
    let mut e = normal_editor("hello");
    e.delete_char_forward(1);
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "ello");
    e.undo();
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "hello");
    e.redo();
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "ello");
}

// ── Jump / scroll ────────────────────────────────────────────────────────

#[test]
fn jump_back_and_forward_roundtrip() {
    let mut e = fresh_editor("a\nb\nc\nd");
    e.set_viewport_height(10);
    e.jump_cursor(3, 0);
    // Push current pos onto jumplist (big motion done externally; use
    // `run_keys` shortcut: `gg` pushes jump then `G` jumps).
    // Simpler: just call jump_back with empty stack → no-op (shouldn't panic).
    e.jump_back(1);
    e.jump_forward(1);
}

#[test]
fn scroll_full_page_down_moves_cursor() {
    use hjkl_engine::ScrollDir;
    let lines = (0..30)
        .map(|i| format!("line{i}"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut e = fresh_editor(&lines);
    e.set_viewport_height(10);
    let before = e.cursor().0;
    e.scroll_full_page(ScrollDir::Down, 1);
    assert!(e.cursor().0 > before);
}

#[test]
fn scroll_full_page_up_moves_cursor() {
    use hjkl_engine::ScrollDir;
    let lines = (0..30)
        .map(|i| format!("line{i}"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut e = fresh_editor(&lines);
    e.set_viewport_height(10);
    e.jump_cursor(25, 0);
    let before = e.cursor().0;
    e.scroll_full_page(ScrollDir::Up, 1);
    assert!(e.cursor().0 < before);
}

#[test]
fn scroll_half_page_down_moves_cursor() {
    use hjkl_engine::ScrollDir;
    let lines = (0..30)
        .map(|i| format!("line{i}"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut e = fresh_editor(&lines);
    e.set_viewport_height(10);
    let before = e.cursor().0;
    e.scroll_half_page(ScrollDir::Down, 1);
    assert!(e.cursor().0 > before);
}

#[test]
fn scroll_half_page_up_at_top_is_noop() {
    use hjkl_engine::ScrollDir;
    let lines = (0..30)
        .map(|i| format!("line{i}"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut e = fresh_editor(&lines);
    e.set_viewport_height(10);
    // Already at top, scrolling up should not panic and cursor stays at 0.
    e.scroll_half_page(ScrollDir::Up, 1);
    assert_eq!(e.cursor().0, 0);
}

#[test]
fn scroll_line_down_shifts_viewport_without_moving_cursor() {
    use hjkl_engine::ScrollDir;
    let lines = (0..30)
        .map(|i| format!("line{i}"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut e = fresh_editor(&lines);
    e.set_viewport_height(10);
    // Park cursor in the middle of a large buffer.
    e.jump_cursor(15, 0);
    e.set_viewport_top(10);
    let cursor_before = e.cursor().0;
    e.scroll_line(ScrollDir::Down, 1);
    // Viewport top advances; cursor stays.
    assert_eq!(e.cursor().0, cursor_before);
    assert_eq!(e.host().viewport().top_row, 11);
}

#[test]
fn scroll_line_up_shifts_viewport() {
    use hjkl_engine::ScrollDir;
    let lines = (0..30)
        .map(|i| format!("line{i}"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut e = fresh_editor(&lines);
    e.set_viewport_height(10);
    e.jump_cursor(15, 0);
    e.set_viewport_top(10);
    let cursor_before = e.cursor().0;
    e.scroll_line(ScrollDir::Up, 1);
    assert_eq!(e.cursor().0, cursor_before);
    assert_eq!(e.host().viewport().top_row, 9);
}

#[test]
fn scroll_line_clamps_cursor_when_off_screen() {
    use hjkl_engine::ScrollDir;
    let lines = (0..30)
        .map(|i| format!("line{i}"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut e = fresh_editor(&lines);
    e.set_viewport_height(10);
    // Cursor at viewport top; scrolling down pushes it off — must clamp.
    e.jump_cursor(5, 0);
    e.set_viewport_top(5);
    e.scroll_line(ScrollDir::Down, 3);
    // New top = 8; cursor was at 5, which is now off-screen (< 8).
    // Cursor clamped to new top.
    assert!(e.cursor().0 >= 8);
}

/// `<C-e>` / `<C-y>` are screen-line vertical motions: when the scroll pushes
/// the cursor onto a new row it must follow the `j` / `k` rule — clamp to the
/// row's length and keep the un-clamped `curswant`. It previously re-used the
/// old column verbatim, parking the cursor past end-of-line on a short row;
/// caught by the phase-0 curswant assertion.
#[test]
fn scroll_line_onto_short_row_clamps_and_keeps_curswant() {
    use hjkl_engine::ScrollDir;
    // Row 0 long, row 1 short, rows 2+ long again.
    let mut e = fresh_editor("abcdefghij\nab\nabcdefghij\nabcdefghij\nabcdefghij");
    e.set_viewport_height(2);
    e.jump_cursor(0, 7);
    e.set_viewport_top(0);
    assert_eq!(e.sticky_col(), Some(7));

    // Scroll down so row 0 leaves the viewport; the cursor lands on row 1,
    // which only has 2 chars.
    e.scroll_line(ScrollDir::Down, 1);
    assert_eq!(
        e.cursor(),
        (1, 1),
        "must clamp to the short row's last char"
    );
    assert_eq!(
        e.sticky_col(),
        Some(7),
        "the un-clamped want must survive the short row"
    );

    // Continuing onto a long row restores the original column.
    e.scroll_line(ScrollDir::Down, 1);
    assert_eq!(e.cursor(), (2, 7), "curswant restores on the next long row");
}

/// The `<C-y>` half of the same rule. `scroll_line` shares one clamp for both
/// directions, but scrolling *up* pushes the cursor onto the viewport's new
/// *bottom* row rather than its top — a different branch of the clamp
/// arithmetic. Without its own case the upward path rides on the downward
/// test's coverage and could regress silently.
#[test]
fn scroll_line_up_onto_short_row_clamps_and_keeps_curswant() {
    use hjkl_engine::ScrollDir;
    // Row 3 is the short one; the cursor starts below it on row 4.
    let mut e = fresh_editor("abcdefghij\nabcdefghij\nabcdefghij\nab\nabcdefghij");
    e.set_viewport_height(2);
    e.jump_cursor(4, 7);
    e.set_viewport_top(3);
    assert_eq!(e.sticky_col(), Some(7));

    // Scroll up so row 4 leaves the viewport; the cursor is pushed back onto
    // row 3, which only has 2 chars.
    e.scroll_line(ScrollDir::Up, 1);
    assert_eq!(
        e.cursor(),
        (3, 1),
        "must clamp to the short row's last char scrolling up too"
    );
    assert_eq!(
        e.sticky_col(),
        Some(7),
        "the un-clamped want must survive the short row"
    );

    // Continuing onto a long row restores the original column.
    e.scroll_line(ScrollDir::Up, 1);
    assert_eq!(e.cursor(), (2, 7), "curswant restores on the next long row");
}

#[test]
fn scroll_doesnt_crash_at_buffer_edges() {
    use hjkl_engine::ScrollDir;
    let mut e = normal_editor("single line");
    e.set_viewport_height(10);
    // Should not panic on any of these at-the-edge scrolls.
    e.scroll_full_page(ScrollDir::Down, 99);
    e.scroll_full_page(ScrollDir::Up, 99);
    e.scroll_half_page(ScrollDir::Down, 99);
    e.scroll_half_page(ScrollDir::Up, 99);
    e.scroll_line(ScrollDir::Down, 99);
    e.scroll_line(ScrollDir::Up, 99);
}

// ── Horizontal scroll ────────────────────────────────────────────────────

#[test]
fn scroll_right_advances_top_col() {
    let mut e = fresh_editor("hello world");
    e.set_viewport_height(10);
    e.scroll_right(5);
    assert_eq!(e.host().viewport().top_col, 5);
}

#[test]
fn scroll_left_does_not_underflow() {
    let mut e = fresh_editor("hello world");
    e.set_viewport_height(10);
    e.scroll_right(2);
    e.scroll_left(10);
    assert_eq!(e.host().viewport().top_col, 0);
}

#[test]
fn scroll_left_then_right_roundtrip() {
    let mut e = fresh_editor("hello world");
    e.set_viewport_height(10);
    e.scroll_right(10);
    e.scroll_left(3);
    assert_eq!(e.host().viewport().top_col, 7);
}

// ── B12: zh/zl/zH/zL horizontal scroll (`z<x>` chord) ──────────────────────
//
// Scroll state (`top_col`) isn't oracle-comparable (the compat-oracle harness
// forces a fixed viewport height/width for the nvim side), so these are
// pinned as unit tests instead, each amount verified against a real nvim
// probe: `nvim --headless -u NONE -S <script>` driving `normal! zl` / `5zl`
// / `zh` / `5zh` / `zL` / `zH` over a 200-char line with `columns=40` (so
// `winwidth(0) == 40`) and reading `winsaveview()["leftcol"]` back — see the
// round-2b PR description for the exact probe script. `winwidth=40` means
// `zH`/`zL` (half a screenwidth, `:h zH`) move by 20.

#[test]
fn zl_scrolls_right_by_count_columns() {
    let mut e = fresh_editor(&"x".repeat(200));
    e.set_viewport_height(10);
    e.host_mut().viewport_mut().width = 40;
    e.after_z('l', 1);
    assert_eq!(e.host().viewport().top_col, 1);
    e.after_z('l', 5);
    assert_eq!(e.host().viewport().top_col, 6);
}

#[test]
fn zh_scrolls_left_by_count_columns() {
    let mut e = fresh_editor(&"x".repeat(200));
    e.set_viewport_height(10);
    e.host_mut().viewport_mut().width = 40;
    e.scroll_right(10);
    e.after_z('h', 1);
    assert_eq!(e.host().viewport().top_col, 9);
    e.after_z('h', 5);
    assert_eq!(e.host().viewport().top_col, 4);
}

#[test]
fn zh_does_not_underflow_past_zero() {
    let mut e = fresh_editor(&"x".repeat(200));
    e.set_viewport_height(10);
    e.host_mut().viewport_mut().width = 40;
    e.after_z('h', 1);
    assert_eq!(e.host().viewport().top_col, 0);
    e.after_z('h', 3);
    assert_eq!(e.host().viewport().top_col, 0);
}

#[test]
fn z_capital_h_scrolls_left_by_half_screenwidth() {
    let mut e = fresh_editor(&"x".repeat(200));
    e.set_viewport_height(10);
    e.host_mut().viewport_mut().width = 40;
    e.scroll_right(30);
    e.after_z('H', 1);
    assert_eq!(e.host().viewport().top_col, 10); // 30 - 40/2
}

#[test]
fn z_capital_l_scrolls_right_by_half_screenwidth() {
    let mut e = fresh_editor(&"x".repeat(200));
    e.set_viewport_height(10);
    e.host_mut().viewport_mut().width = 40;
    e.after_z('L', 1);
    assert_eq!(e.host().viewport().top_col, 20); // 0 + 40/2
}

#[test]
fn zl_is_noop_when_wrap_is_on() {
    let mut e = fresh_editor(&"x".repeat(200));
    e.set_viewport_height(10);
    e.host_mut().viewport_mut().width = 40;
    e.host_mut().viewport_mut().wrap = hjkl_buffer::Wrap::Char;
    e.after_z('l', 5);
    assert_eq!(
        e.host().viewport().top_col,
        0,
        "zl must not scroll when 'wrap' is on — vim only scrolls horizontally with nowrap"
    );
}

// ── Search ───────────────────────────────────────────────────────────────

#[test]
fn search_repeat_advances_to_next_match() {
    let mut e = fresh_editor("foo bar foo baz");
    // Use word_search to seed the search state (no search prompt needed).
    // `*` on "foo" at col 0 finds the second "foo" and sets last_search.
    e.word_search(true, true, 1);
    // Repeating forward wraps and finds the first "foo" again at col 0.
    e.search_repeat(true, 1);
    // Just ensure no panic and search state is valid.
    assert!(e.cursor().0 < e.buffer().row_count());
}

#[test]
fn search_repeat_no_pattern_is_noop() {
    let mut e = normal_editor("hello world");
    let before = e.cursor();
    // No search pattern loaded — should not panic.
    e.search_repeat(true, 1);
    assert_eq!(e.cursor(), before);
}

#[test]
fn word_search_finds_word_under_cursor() {
    let mut e = fresh_editor("foo bar foo");
    // cursor starts at col 0 on "foo"
    e.word_search(true, true, 1);
    // Should jump to the second "foo" at col 8.
    assert_eq!(e.cursor().1, 8);
}

#[test]
fn word_search_whole_word_false_extracts_word_under_cursor() {
    // `g*` on "foo" (no `\b`) — use two lines so wrap can find the next match.
    let mut e = fresh_editor("foobar\nfoo baz");
    // Cursor on second line "foo" at col 0.
    e.jump_cursor(1, 0);
    // g* with whole_word=false: pattern = "foo", advance forward (skip current).
    // Starting at (1, 0), skip "foo" at (1,0), wrap to (0, 0) which matches "foo"
    // inside "foobar".
    e.word_search(true, false, 1);
    // Cursor should land on "foo" at row 0, col 0.
    assert_eq!(e.cursor(), (0, 0));
}

#[test]
fn word_search_backward_finds_previous_match() {
    let mut e = fresh_editor("foo bar foo");
    e.jump_cursor(0, 8); // on second "foo"
    e.word_search(false, true, 1);
    // Cursor should land on col 0 (first "foo").
    assert_eq!(e.cursor().1, 0);
}

// ── Edge cases ───────────────────────────────────────────────────────────

#[test]
fn delete_char_forward_on_single_char_line() {
    let mut e = normal_editor("x");
    e.delete_char_forward(1);
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "");
}

#[test]
fn substitute_char_on_empty_line_is_noop_for_delete() {
    let mut e = normal_editor("");
    e.substitute_char(1);
    // Nothing to delete — but should enter Insert mode.
    assert_eq!(e.vim_mode(), hjkl_engine::VimMode::Insert);
}

#[test]
fn join_line_10_iterations_clamps_gracefully() {
    let mut e = normal_editor("a\nb");
    // Joining 10 times on a 2-line buffer should not panic.
    e.join_line(10);
    // After the first join succeeds, the rest are no-ops.
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "a b");
}

#[test]
fn toggle_case_past_line_end_is_noop() {
    let mut e = normal_editor("ab");
    e.jump_cursor(0, 5); // way past end
    e.toggle_case_at_cursor(1);
    // Should not panic.
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "ab");
}

// ── current_mode / vim_mode consistency ───────────────────────────────────

// ── Phase 6.6b: FSM state accessor smoke tests ────────────────────────────

#[test]
fn pending_round_trips() {
    let mut e = normal_editor("hello");
    assert!(matches!(e.pending(), hjkl_engine::Pending::None));
    e.set_pending(hjkl_engine::Pending::G);
    assert!(matches!(e.pending(), hjkl_engine::Pending::G));
    let taken = e.take_pending();
    assert!(matches!(taken, hjkl_engine::Pending::G));
    assert!(matches!(e.pending(), hjkl_engine::Pending::None));
}

#[test]
fn count_round_trips() {
    let mut e = normal_editor("hello");
    assert_eq!(e.count(), 0);
    e.set_count(5);
    assert_eq!(e.count(), 5);
    e.accumulate_count_digit(3);
    assert_eq!(e.count(), 53);
    e.reset_count();
    assert_eq!(e.count(), 0);
}

#[test]
fn take_count_returns_one_when_zero() {
    let mut e = normal_editor("hello");
    assert_eq!(e.take_count(), 1);
}

#[test]
fn take_count_returns_value_and_resets() {
    let mut e = normal_editor("hello");
    e.set_count(7);
    assert_eq!(e.take_count(), 7);
    assert_eq!(e.count(), 0);
}

#[test]
fn fsm_mode_round_trips() {
    let mut e = normal_editor("hello");
    assert_eq!(e.fsm_mode(), hjkl_engine::FsmMode::Normal);
    e.set_fsm_mode(hjkl_engine::FsmMode::Insert);
    assert_eq!(e.fsm_mode(), hjkl_engine::FsmMode::Insert);
    assert_eq!(e.vim_mode(), hjkl_engine::VimMode::Insert);
    e.set_fsm_mode(hjkl_engine::FsmMode::Normal);
    assert_eq!(e.fsm_mode(), hjkl_engine::FsmMode::Normal);
}

#[test]
fn replaying_flag_round_trips() {
    let mut e = normal_editor("hello");
    assert!(!e.is_replaying());
    e.set_replaying(true);
    assert!(e.is_replaying());
    e.set_replaying(false);
    assert!(!e.is_replaying());
}

#[test]
fn one_shot_normal_flag_round_trips() {
    let mut e = normal_editor("hello");
    assert!(!e.is_one_shot_normal());
    e.set_one_shot_normal(true);
    assert!(e.is_one_shot_normal());
    e.set_one_shot_normal(false);
    assert!(!e.is_one_shot_normal());
}

#[test]
fn last_find_round_trips() {
    let mut e = normal_editor("hello");
    assert_eq!(e.last_find(), None);
    e.set_last_find(Some(('x', true, false)));
    assert_eq!(e.last_find(), Some(('x', true, false)));
    e.set_last_find(None);
    assert_eq!(e.last_find(), None);
}

#[test]
fn last_change_round_trips() {
    let mut e = normal_editor("hello");
    assert!(e.last_change().is_none());
    e.set_last_change(Some(hjkl_engine::LastChange::ToggleCase { count: 2 }));
    let lc = e.last_change();
    assert!(matches!(
        lc,
        Some(hjkl_engine::LastChange::ToggleCase { count: 2 })
    ));
    e.set_last_change(None);
    assert!(e.last_change().is_none());
}

#[test]
fn last_change_mut_allows_in_place_edit() {
    let mut e = normal_editor("hello");
    e.set_last_change(Some(hjkl_engine::LastChange::ToggleCase { count: 1 }));
    if let Some(hjkl_engine::LastChange::ToggleCase { count }) = e.last_change_mut() {
        *count = 42;
    }
    assert!(matches!(
        e.last_change(),
        Some(hjkl_engine::LastChange::ToggleCase { count: 42 })
    ));
}

#[test]
fn insert_session_round_trips() {
    let mut e = normal_editor("hello");
    assert!(e.insert_session().is_none());
    e.set_insert_session(Some(hjkl_engine::InsertSession {
        count: 3,
        row_min: 0,
        row_max: 0,
        before_rope: ropey::Rope::from_str("hello"),
        reason: hjkl_engine::InsertReason::Enter(hjkl_engine::InsertEntry::I),
        start_row: 0,
        start_col: 0,
        backspaces: 0,
        deleted: 0,
        wraps: Vec::new(),
    }));
    assert_eq!(e.insert_session().map(|s| s.count), Some(3));
    let taken = e.take_insert_session();
    assert!(taken.is_some());
    assert!(e.insert_session().is_none());
}

#[test]
fn visual_anchor_round_trips() {
    let mut e = normal_editor("hello");
    e.set_visual_anchor((1, 3));
    assert_eq!(e.visual_anchor(), (1, 3));
}

#[test]
fn visual_line_anchor_round_trips() {
    let mut e = normal_editor("hello\nworld");
    e.set_visual_line_anchor(1);
    assert_eq!(e.visual_line_anchor(), 1);
}

#[test]
fn block_anchor_and_vcol_round_trip() {
    let mut e = normal_editor("hello");
    e.set_block_anchor((0, 2));
    e.set_block_vcol(4);
    assert_eq!(e.block_anchor(), (0, 2));
    assert_eq!(e.block_vcol(), 4);
}

#[test]
fn yank_linewise_round_trips() {
    let mut e = normal_editor("hello");
    assert!(!e.yank_linewise());
    e.set_yank_linewise(true);
    assert!(e.yank_linewise());
}

#[test]
fn pending_register_raw_round_trips() {
    let mut e = normal_editor("hello");
    assert_eq!(e.pending_register(), None);
    e.set_pending_register_raw(Some('a'));
    assert_eq!(e.pending_register(), Some('a'));
    let taken = e.take_pending_register_raw();
    assert_eq!(taken, Some('a'));
    assert_eq!(e.pending_register(), None);
}

#[test]
fn recording_macro_round_trips() {
    let mut e = normal_editor("hello");
    assert_eq!(e.recording_macro(), None);
    e.set_recording_macro(Some('q'));
    assert_eq!(e.recording_macro(), Some('q'));
    e.set_recording_macro(None);
    assert_eq!(e.recording_macro(), None);
}

#[test]
fn recording_keys_round_trips() {
    let mut e = normal_editor("hello");
    let input = hjkl_engine::Input {
        key: hjkl_engine::Key::Char('j'),
        ctrl: false,
        alt: false,
        shift: false,
    };
    e.push_recording_key(input);
    assert_eq!(e.take_recording_keys(), vec![input]);
    assert!(e.take_recording_keys().is_empty());
}

#[test]
fn replaying_macro_raw_round_trips() {
    let mut e = normal_editor("hello");
    assert!(!e.is_replaying_macro_raw());
    e.set_replaying_macro_raw(true);
    assert!(e.is_replaying_macro_raw());
    e.set_replaying_macro_raw(false);
    assert!(!e.is_replaying_macro_raw());
}

#[test]
fn last_macro_round_trips() {
    let mut e = normal_editor("hello");
    assert_eq!(e.last_macro(), None);
    e.set_last_macro(Some('m'));
    assert_eq!(e.last_macro(), Some('m'));
}

#[test]
fn last_insert_pos_round_trips() {
    let mut e = normal_editor("hello");
    assert_eq!(e.last_insert_pos(), None);
    e.set_last_insert_pos(Some((1, 2)));
    assert_eq!(e.last_insert_pos(), Some((1, 2)));
}

#[test]
fn last_visual_round_trips() {
    let mut e = normal_editor("hello");
    assert!(e.last_visual().is_none());
    let snap = hjkl_engine::LastVisual {
        mode: hjkl_engine::FsmMode::Visual,
        anchor: (0, 0),
        cursor: (0, 3),
        block_vcol: 0,
    };
    e.set_last_visual(Some(snap));
    assert!(e.last_visual().is_some());
    e.set_last_visual(None);
    assert!(e.last_visual().is_none());
}

#[test]
fn viewport_pinned_round_trips() {
    let mut e = normal_editor("hello");
    assert!(!e.viewport_pinned());
    e.set_viewport_pinned(true);
    assert!(e.viewport_pinned());
    e.set_viewport_pinned(false);
    assert!(!e.viewport_pinned());
}

#[test]
fn insert_pending_register_round_trips() {
    let mut e = normal_editor("hello");
    assert!(!e.insert_pending_register());
    e.set_insert_pending_register(true);
    assert!(e.insert_pending_register());
}

#[test]
fn change_mark_start_round_trips() {
    let mut e = normal_editor("hello");
    assert_eq!(e.change_mark_start(), None);
    e.set_change_mark_start(Some((2, 5)));
    assert_eq!(e.change_mark_start(), Some((2, 5)));
    let taken = e.take_change_mark_start();
    assert_eq!(taken, Some((2, 5)));
    assert_eq!(e.change_mark_start(), None);
}

#[test]
fn search_prompt_state_round_trips() {
    let mut e = normal_editor("hello");
    assert!(e.search_prompt_state().is_none());
    e.set_search_prompt_state(Some(hjkl_engine::SearchPrompt {
        text: "foo".to_string(),
        cursor: 3,
        forward: true,
        operator: None,
    }));
    assert_eq!(
        e.search_prompt_state().map(|p| p.text.as_str()),
        Some("foo")
    );
    let taken = e.take_search_prompt_state();
    assert!(taken.is_some());
    assert!(e.search_prompt_state().is_none());
}

#[test]
fn last_search_pattern_and_direction_round_trips() {
    let mut e = normal_editor("hello");
    assert_eq!(e.last_search_pattern(), None);
    e.set_last_search_pattern_only(Some("world".to_string()));
    assert_eq!(e.last_search_pattern(), Some("world".to_string()));
    e.set_last_search_forward_only(false);
    assert!(!e.last_search_forward());
}

#[test]
fn search_history_round_trips() {
    let mut e = normal_editor("hello");
    assert!(e.search_history().is_empty());
    e.record_search_history("pattern1");
    assert_eq!(e.search_history(), vec!["pattern1".to_string()]);
    e.set_search_history_cursor(Some(0));
    assert_eq!(e.search_history_cursor(), Some(0));
    e.set_search_history_cursor(None);
    assert_eq!(e.search_history_cursor(), None);
}

#[test]
fn jump_lists_round_trips() {
    let mut e = normal_editor("hello");
    assert!(e.jump_back_list().is_empty());
    assert!(e.jump_fwd_list().is_empty());
    e.jump_back_list_mut().push((1, 2));
    e.jump_fwd_list_mut().push((3, 4));
    assert_eq!(e.jump_back_list(), &[(1, 2)]);
    assert_eq!(e.jump_fwd_list(), &[(3, 4)]);
}

#[test]
fn last_input_timing_round_trips() {
    let mut e = normal_editor("hello");
    assert!(e.last_input_at().is_none());
    assert!(e.last_input_host_at().is_none());
    let now = std::time::Instant::now();
    e.set_last_input_at(Some(now));
    assert!(e.last_input_at().is_some());
    let dur = core::time::Duration::from_millis(100);
    e.set_last_input_host_at(Some(dur));
    assert_eq!(e.last_input_host_at(), Some(dur));
}

// ── cursor_screen_pos fold-aware row regression (#244) ────────────────────

/// Regression test for #244: `cursor_screen_pos` must subtract hidden rows
/// (rows inside a closed fold) when computing the screen-row delta `dy`.
///
/// Setup: 50-line buffer, closed fold over rows 11..=43 (32 hidden rows;
/// row 11 is the visible fold-start marker). Cursor at doc row 44.
/// Screen row = 44 - 0 (top_row) - 32 (hidden) = 12.
/// Before the fix `dy` was computed as a raw `pos_row - top_row = 44`,
/// painting the terminal cursor block 32 rows too low.
#[test]
fn cursor_screen_pos_skips_hidden_fold_rows() {
    let content = (0..50)
        .map(|i| format!("line{i}"))
        .collect::<Vec<_>>()
        .join("\n");

    let mut e = hjkl_vim::vim_editor(
        hjkl_buffer::View::from_str(&content),
        hjkl_engine::types::DefaultHost::new(),
        hjkl_engine::types::Options::default(),
    );

    // Viewport: top_row=0, height=60 (shows whole file), width=80, tab_width=4.
    e.set_viewport_height(60);
    e.sync_buffer_from_textarea();
    {
        let vp = e.host_mut().viewport_mut();
        vp.top_row = 0;
        vp.width = 80;
        vp.tab_width = 4;
    }

    // Closed fold: rows 11..=43. Row 11 is the visible marker; rows 12..=43
    // (32 rows) are hidden.
    e.buffer_mut().add_fold(11, 43, true);

    // Cursor at doc row 44 (the first row below the fold).
    e.jump_cursor(44, 0);

    let pos = e.cursor_screen_pos(0, 0, 80, 60, 0);
    assert!(
        pos.is_some(),
        "cursor at row 44 must be visible in a height-60 viewport"
    );
    let screen_row = pos.unwrap().1;
    assert_eq!(
        screen_row, 12,
        "cursor_screen_pos must subtract 32 hidden rows: expected screen row 12, got {screen_row} \
         (pre-fix value would be 44 — the terminal cursor block was painted 32 rows too low)"
    );
}

/// Sanity: with no folds, cursor at doc row 5 must map to screen row 5
/// (top_row=0). Verifies the fix did not break the no-fold path.
#[test]
fn cursor_screen_pos_no_fold_row_unchanged() {
    let content = (0..50)
        .map(|i| format!("line{i}"))
        .collect::<Vec<_>>()
        .join("\n");

    let mut e = hjkl_vim::vim_editor(
        hjkl_buffer::View::from_str(&content),
        hjkl_engine::types::DefaultHost::new(),
        hjkl_engine::types::Options::default(),
    );

    e.set_viewport_height(60);
    e.sync_buffer_from_textarea();
    {
        let vp = e.host_mut().viewport_mut();
        vp.top_row = 0;
        vp.width = 80;
        vp.tab_width = 4;
    }

    // No folds.
    e.jump_cursor(5, 0);

    let pos = e.cursor_screen_pos(0, 0, 80, 60, 0);
    assert!(pos.is_some(), "cursor at row 5 must be visible");
    let screen_row = pos.unwrap().1;
    assert_eq!(
        screen_row, 5,
        "no-fold path: screen row must equal doc row when top_row=0, got {screen_row}"
    );
}

/// Partial-fold sanity: fold rows 11..=20 closed (9 hidden rows), cursor at
/// doc row 44. Expected screen row = 44 - 0 - 9 = 35.
#[test]
fn cursor_screen_pos_partial_fold_arithmetic() {
    let content = (0..50)
        .map(|i| format!("line{i}"))
        .collect::<Vec<_>>()
        .join("\n");

    let mut e = hjkl_vim::vim_editor(
        hjkl_buffer::View::from_str(&content),
        hjkl_engine::types::DefaultHost::new(),
        hjkl_engine::types::Options::default(),
    );

    e.set_viewport_height(60);
    e.sync_buffer_from_textarea();
    {
        let vp = e.host_mut().viewport_mut();
        vp.top_row = 0;
        vp.width = 80;
        vp.tab_width = 4;
    }

    // Closed fold rows 11..=20: row 11 visible, rows 12..=20 hidden (9 rows).
    e.buffer_mut().add_fold(11, 20, true);
    e.jump_cursor(44, 0);

    let pos = e.cursor_screen_pos(0, 0, 80, 60, 0);
    assert!(pos.is_some(), "cursor at row 44 must be visible");
    let screen_row = pos.unwrap().1;
    assert_eq!(
        screen_row, 35,
        "partial fold (9 hidden rows): expected screen row 35, got {screen_row}"
    );
}

/// #244 follow-up: `:<n>` / `goto_line` to a row hidden inside a closed
/// fold must open the enclosing fold(s) so the landing line is visible,
/// then place the cursor on it. A jump to an unseen row is useless.
#[test]
fn goto_line_opens_enclosing_fold() {
    let content: String = (0..50)
        .map(|i| format!("line{i}"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut e = hjkl_vim::vim_editor(
        hjkl_buffer::View::from_str(&content),
        hjkl_engine::types::DefaultHost::new(),
        hjkl_engine::types::Options::default(),
    );
    // Closed fold over rows 11..=43; rows 12..=43 hidden.
    e.buffer_mut().add_fold(11, 43, true);
    assert!(
        e.buffer().is_row_hidden(20),
        "precondition: row 20 hidden by closed fold"
    );
    // `:21` → 1-based line 21 == row 20, which is inside the closed fold.
    e.goto_line(21);
    assert_eq!(e.cursor().0, 20, "cursor must land on the target row 20");
    assert!(
        !e.buffer().is_row_hidden(20),
        "goto_line must open the enclosing fold so the target row is visible"
    );
}

/// #244 follow-up: nested closed folds must all open along the path to
/// the target row.
#[test]
fn goto_line_opens_nested_folds() {
    let content: String = (0..50)
        .map(|i| format!("line{i}"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut e = hjkl_vim::vim_editor(
        hjkl_buffer::View::from_str(&content),
        hjkl_engine::types::DefaultHost::new(),
        hjkl_engine::types::Options::default(),
    );
    // Outer fold 5..=40 closed, inner fold 10..=20 closed (nested).
    e.buffer_mut().add_fold(5, 40, true);
    e.buffer_mut().add_fold(10, 20, true);
    assert!(e.buffer().is_row_hidden(15), "precondition: row 15 hidden");
    e.goto_line(16); // row 15, inside both folds
    assert_eq!(e.cursor().0, 15, "cursor must land on row 15");
    assert!(
        !e.buffer().is_row_hidden(15),
        "both nested folds must open so row 15 is visible"
    );
}
