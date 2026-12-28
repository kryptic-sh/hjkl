//! Fold (`zf`, `za`, `zo`, `zc`, `zd`, `zr`, `zm`, `ze`) FSM tests.

use super::harness::*;

#[test]
fn zf_in_visual_line_creates_closed_fold() {
    let mut e = editor_with("a\nb\nc\nd\ne");
    // VisualLine over rows 1..=3 then zf.
    e.jump_cursor(1, 0);
    run_keys(&mut e, "Vjjzf");
    assert_eq!(e.buffer().folds().len(), 1);
    let f = e.buffer().folds()[0];
    assert_eq!(f.start_row, 1);
    assert_eq!(f.end_row, 3);
    assert!(f.closed);
}

#[test]
fn zfj_in_normal_creates_two_row_fold() {
    let mut e = editor_with("a\nb\nc\nd\ne");
    e.jump_cursor(1, 0);
    run_keys(&mut e, "zfj");
    assert_eq!(e.buffer().folds().len(), 1);
    let f = e.buffer().folds()[0];
    assert_eq!(f.start_row, 1);
    assert_eq!(f.end_row, 2);
    assert!(f.closed);
    // Cursor stays where it started.
    assert_eq!(e.cursor().0, 1);
}

#[test]
fn zf_with_count_folds_count_rows() {
    let mut e = editor_with("a\nb\nc\nd\ne\nf");
    e.jump_cursor(0, 0);
    // `zf3j` — fold rows 0..=3.
    run_keys(&mut e, "zf3j");
    assert_eq!(e.buffer().folds().len(), 1);
    let f = e.buffer().folds()[0];
    assert_eq!(f.start_row, 0);
    assert_eq!(f.end_row, 3);
}

#[test]
fn zfk_folds_upward_range() {
    let mut e = editor_with("a\nb\nc\nd\ne");
    e.jump_cursor(3, 0);
    run_keys(&mut e, "zfk");
    let f = e.buffer().folds()[0];
    // start_row = min(3, 2) = 2, end_row = max(3, 2) = 3.
    assert_eq!(f.start_row, 2);
    assert_eq!(f.end_row, 3);
}

#[test]
fn zf_capital_g_folds_to_bottom() {
    let mut e = editor_with("a\nb\nc\nd\ne");
    e.jump_cursor(1, 0);
    // `G` is a single-char motion; folds rows 1..=4.
    run_keys(&mut e, "zfG");
    let f = e.buffer().folds()[0];
    assert_eq!(f.start_row, 1);
    assert_eq!(f.end_row, 4);
}

#[test]
fn zfgg_folds_to_top_via_operator_pipeline() {
    let mut e = editor_with("a\nb\nc\nd\ne");
    e.jump_cursor(3, 0);
    // `gg` is a 2-key chord (Pending::OpG path) — `zfgg` works
    // because `zf` arms `Pending::Op { Fold }` which already knows
    // how to wait for `g` then `g`.
    run_keys(&mut e, "zfgg");
    let f = e.buffer().folds()[0];
    assert_eq!(f.start_row, 0);
    assert_eq!(f.end_row, 3);
}

#[test]
fn zfip_folds_paragraph_via_text_object() {
    let mut e = editor_with("alpha\nbeta\ngamma\n\ndelta\nepsilon");
    e.jump_cursor(1, 0);
    // `ip` is a text object — same operator pipeline routes it.
    run_keys(&mut e, "zfip");
    assert_eq!(e.buffer().folds().len(), 1);
    let f = e.buffer().folds()[0];
    assert_eq!(f.start_row, 0);
    assert_eq!(f.end_row, 2);
}

#[test]
fn zfap_folds_paragraph_with_trailing_blank() {
    let mut e = editor_with("alpha\nbeta\ngamma\n\ndelta");
    e.jump_cursor(0, 0);
    // `ap` includes the trailing blank line.
    run_keys(&mut e, "zfap");
    let f = e.buffer().folds()[0];
    assert_eq!(f.start_row, 0);
    assert_eq!(f.end_row, 3);
}

#[test]
fn zf_paragraph_motion_folds_to_blank() {
    let mut e = editor_with("alpha\nbeta\n\ngamma");
    e.jump_cursor(0, 0);
    // `}` lands ON the blank line (row 2) but is EXCLUSIVE, and its end sits at
    // column 0, so `:h exclusive` pulls the operated range back to the end of
    // the previous line: the fold covers rows 0..=1 and the blank line stays
    // visible. Measured in neovim 0.12.4 on this exact buffer —
    // `normal! zf}` then `foldclosed`/`foldclosedend` report 0..1 (0-based),
    // with `}` itself landing at (2,0). This test previously asserted 2, which
    // is where the CURSOR goes, not where the operator stops.
    run_keys(&mut e, "zf}");
    let f = e.buffer().folds()[0];
    assert_eq!(f.start_row, 0);
    assert_eq!(f.end_row, 1);
}

#[test]
fn za_toggles_fold_under_cursor() {
    let mut e = editor_with("a\nb\nc\nd");
    e.buffer_mut().add_fold(1, 2, true);
    e.jump_cursor(1, 0);
    run_keys(&mut e, "za");
    assert!(!e.buffer().folds()[0].closed);
    run_keys(&mut e, "za");
    assert!(e.buffer().folds()[0].closed);
}

#[test]
fn zr_opens_all_folds_zm_closes_all() {
    let mut e = editor_with("a\nb\nc\nd\ne\nf");
    e.buffer_mut().add_fold(0, 1, true);
    e.buffer_mut().add_fold(2, 3, true);
    e.buffer_mut().add_fold(4, 5, true);
    run_keys(&mut e, "zR");
    assert!(e.buffer().folds().iter().all(|f| !f.closed));
    run_keys(&mut e, "zM");
    assert!(e.buffer().folds().iter().all(|f| f.closed));
}

#[test]
fn ze_clears_all_folds() {
    let mut e = editor_with("a\nb\nc\nd");
    e.buffer_mut().add_fold(0, 1, true);
    e.buffer_mut().add_fold(2, 3, false);
    run_keys(&mut e, "zE");
    assert!(e.buffer().folds().is_empty());
}

#[test]
fn editing_inside_fold_invalidates_it() {
    let mut e = editor_with("a\nb\nc\nd");
    e.buffer_mut().add_fold(1, 2, true);
    e.jump_cursor(1, 0);
    // Insert a char on a row covered by the fold.
    run_keys(&mut e, "iX<Esc>");
    // Fold should be gone — vim opens (drops) folds on edit.
    assert!(e.buffer().folds().is_empty());
}

#[test]
fn zd_removes_fold_under_cursor() {
    let mut e = editor_with("a\nb\nc\nd");
    e.buffer_mut().add_fold(1, 2, true);
    e.jump_cursor(2, 0);
    run_keys(&mut e, "zd");
    assert!(e.buffer().folds().is_empty());
}

#[test]
fn take_fold_ops_observes_z_keystroke_dispatch() {
    // 0.0.38 (Patch C-δ.4): every `z…` keystroke routes through
    // `Editor::apply_fold_op`, which queues a `FoldOp` for hosts to
    // observe via `take_fold_ops` AND applies the op locally so
    // buffer fold storage stays in sync.
    use hjkl_engine::FoldOp;
    let mut e = editor_with("a\nb\nc\nd");
    e.buffer_mut().add_fold(1, 2, true);
    e.jump_cursor(1, 0);
    // Drain any queue from the buffer setup above (none expected,
    // but be defensive).
    let _ = e.take_fold_ops();
    run_keys(&mut e, "zo");
    run_keys(&mut e, "zM");
    let ops = e.take_fold_ops();
    assert_eq!(ops.len(), 2);
    assert!(matches!(ops[0], FoldOp::OpenAt(1)));
    assert!(matches!(ops[1], FoldOp::CloseAll));
    // Second drain returns empty.
    assert!(e.take_fold_ops().is_empty());
}

#[test]
fn edit_pipeline_emits_invalidate_fold_op() {
    // The edit pipeline routes its fold invalidation through
    // `apply_fold_op` so hosts can observe + dedupe.
    use hjkl_engine::FoldOp;
    let mut e = editor_with("a\nb\nc\nd");
    e.buffer_mut().add_fold(1, 2, true);
    e.jump_cursor(1, 0);
    let _ = e.take_fold_ops();
    run_keys(&mut e, "iX<Esc>");
    let ops = e.take_fold_ops();
    assert!(
        ops.iter().any(|op| matches!(op, FoldOp::Invalidate { .. })),
        "expected at least one Invalidate op, got {ops:?}"
    );
}

// ─── Fold subsystem regression tests (issue #244) ─────────────────────────

/// BUG 2 regression: closing a fold with the cursor inside the fold body
/// must snap the cursor to the fold's start_row (vim behaviour).
#[test]
fn close_fold_snaps_cursor_to_start_row() {
    // View: rows 0-4. Fold covers rows 1-3. Cursor starts on row 2
    // (inside the fold body). Closing the fold must snap cursor to row 1.
    let mut e = editor_with("a\nb\nc\nd\ne");
    e.buffer_mut().add_fold(1, 3, false); // open fold, rows 1-3
    e.jump_cursor(2, 0); // cursor inside fold body
    run_keys(&mut e, "zc"); // close the fold
    let (row, _col) = e.cursor();
    assert_eq!(
        row, 1,
        "cursor should snap to fold start_row=1, got row={row}"
    );
    // Row 2 and 3 must now be hidden.
    assert!(e.buffer().is_row_hidden(2), "row 2 should be hidden");
    assert!(e.buffer().is_row_hidden(3), "row 3 should be hidden");
}

/// BUG 2 regression: toggling (za) a fold closed with the cursor on a
/// hidden row snaps cursor to start_row.
#[test]
fn toggle_fold_closed_snaps_cursor_to_start_row() {
    let mut e = editor_with("a\nb\nc\nd\ne");
    e.buffer_mut().add_fold(1, 3, false); // open fold
    e.jump_cursor(3, 0); // cursor on last hidden row
    run_keys(&mut e, "za"); // toggle to closed
    let (row, _col) = e.cursor();
    assert_eq!(
        row, 1,
        "cursor should snap to fold start_row=1 after toggle-close, got row={row}"
    );
}

/// BUG 2 regression: after closing a fold that strands the cursor, j/k
/// should step over the fold as a single visual unit.
#[test]
fn j_after_fold_close_steps_over_fold() {
    // View: rows 0-4. Fold rows 1-3 (closed). Cursor at start_row=1.
    // j from row 1 should go to row 4 (first visible row after fold).
    let mut e = editor_with_rows(5, 10);
    e.buffer_mut().add_fold(1, 3, true); // already closed
    e.jump_cursor(1, 0); // at fold start (visible)
    run_keys(&mut e, "j"); // step down
    let (row, _) = e.cursor();
    assert_eq!(
        row, 4,
        "j from fold start_row=1 should land on row 4 (after fold), got row={row}"
    );
}

/// BUG 2 regression: k from the row after a closed fold should jump back
/// to the fold's start_row.
#[test]
fn k_before_fold_jumps_to_fold_start() {
    let mut e = editor_with_rows(5, 10);
    e.buffer_mut().add_fold(1, 3, true); // closed, rows 1-3 hidden
    e.jump_cursor(4, 0); // row after fold
    run_keys(&mut e, "k"); // step up
    let (row, _) = e.cursor();
    assert_eq!(
        row, 1,
        "k from row 4 should land on fold start_row=1, got row={row}"
    );
}

/// BUG 2 regression: zo (open fold) with cursor on start_row must NOT
/// move the cursor (it was already visible).
#[test]
fn open_fold_keeps_cursor_on_start_row() {
    let mut e = editor_with("a\nb\nc\nd");
    e.buffer_mut().add_fold(1, 2, true); // closed
    e.jump_cursor(1, 0); // cursor at fold start (visible)
    run_keys(&mut e, "zo"); // open fold
    let (row, _) = e.cursor();
    assert_eq!(
        row, 1,
        "zo from fold start_row=1 must keep cursor at row 1, got row={row}"
    );
}
