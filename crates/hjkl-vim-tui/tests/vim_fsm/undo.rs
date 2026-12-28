//! Undo grouping (`undobreak`, single-stop change/open, `undolevels`, cursor clamp) FSM tests.

use super::harness::*;

#[test]
fn undobreak_on_breaks_group_at_arrow_motion() {
    let mut e = editor_with("");
    // i a a a <Left> b b b <Esc> u
    run_keys(&mut e, "iaaa<Left>bbb<Esc>u");
    // Default settings.undo_break_on_motion = true, so `u` only
    // reverses the `bbb` run; `aaa` remains.
    let line = hjkl_buffer::rope_line_str(&e.buffer().rope(), 0);
    assert!(line.contains("aaa"), "after undobreak: {line:?}");
    assert!(!line.contains("bbb"), "bbb should be undone: {line:?}");
}

#[test]
fn undobreak_off_keeps_full_run_in_one_group() {
    let mut e = editor_with("");
    e.settings_mut().undo_break_on_motion = false;
    run_keys(&mut e, "iaaa<Left>bbb<Esc>u");
    // With undobreak off, the whole insert (aaa<Left>bbb) is one
    // group — `u` reverts back to empty.
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "");
}

#[test]
fn undobreak_round_trips_through_options() {
    let e = editor_with("");
    let opts = e.current_options();
    assert!(opts.undo_break_on_motion);
    let mut e2 = editor_with("");
    let mut new_opts = opts.clone();
    new_opts.undo_break_on_motion = false;
    e2.apply_options(&new_opts);
    assert!(!e2.current_options().undo_break_on_motion);
}

/// `c{motion}` enters insert through the no-push_undo path: the operator
/// already snapshotted before cutting the text. Cut + typed replacement
/// must therefore collapse into exactly ONE undo stop — a single `u`
/// restores the pre-operation line, and a second `u` finds nothing left.
#[test]
fn change_word_is_one_undo_stop() {
    let mut e = editor_with("foo bar");
    run_keys(&mut e, "cwbaz<Esc>");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "baz bar");
    run_keys(&mut e, "u");
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 0),
        "foo bar",
        "one `u` must revert the whole change operation"
    );
    run_keys(&mut e, "u");
    assert_eq!(
        hjkl_buffer::rope_line_str(&e.buffer().rope(), 0),
        "foo bar",
        "the change must have left exactly one undo stop"
    );
}

/// `C` (delete-to-EOL then insert) shares the same no-push_undo entry —
/// one `u` restores the deleted tail together with the typed text.
#[test]
fn change_to_eol_is_one_undo_stop() {
    let mut e = editor_with("foo bar");
    run_keys(&mut e, "Cx<Esc>");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "x");
    run_keys(&mut e, "u");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "foo bar");
}

/// `o` opens the line before entering insert (undo already pushed), so the
/// new line plus everything typed on it is a single undo unit.
#[test]
fn open_below_is_one_undo_stop() {
    let mut e = editor_with("one\ntwo");
    run_keys(&mut e, "onew<Esc>");
    assert_eq!(e.buffer().row_count(), 3);
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 1), "new");
    run_keys(&mut e, "u");
    assert_eq!(
        e.buffer().row_count(),
        2,
        "one `u` must drop the opened line"
    );
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "one");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 1), "two");
}

#[test]
fn undo_levels_cap_drops_oldest() {
    let mut e = editor_with("abcde");
    e.settings_mut().undo_levels = 3;
    run_keys(&mut e, "ra");
    run_keys(&mut e, "lrb");
    run_keys(&mut e, "lrc");
    run_keys(&mut e, "lrd");
    run_keys(&mut e, "lre");
    assert_eq!(e.undo_stack_len(), 3);
}

// Fix #5: undo clamps cursor to last valid normal-mode col.
#[test]
fn undo_insert_clamps_cursor_to_last_valid_col() {
    let mut e = editor_with("hello\n");
    e.jump_cursor(0, 5); // one-past-last, as in oracle initial_cursor
    run_keys(&mut e, "a world<Esc>u");
    assert_eq!(hjkl_buffer::rope_line_str(&e.buffer().rope(), 0), "hello");
    assert_eq!(
        e.cursor(),
        (0, 4),
        "undo should clamp cursor to col 4 on 'hello'"
    );
}
