//! Primary edit mutation funnel and row-range splicing on [`Editor`].

use super::Editor;
use super::content_edits::{
    content_edits_from_buffer_edit,
    edit_to_editops,
};
use crate::buf_helpers::{
    apply_buffer_edit,
    buf_cursor_pos,
    buf_cursor_rc,
    buf_cursor_row,
    buf_line,
    buf_line_chars,
    buf_row_count,
    buf_set_cursor_rc,
};

/// Pre-edit geometry captured before applying a buffer mutation so
/// marks, folds, and jump-list entries can be rebased against the
/// resulting row delta.
#[derive(Clone, Copy)]
struct EditRebasePlan {
    pre_row: usize,
    pre_rows: usize,
    charwise_join: Option<(usize, usize, usize)>,
    rebase_row: usize,
}

impl<H: crate::types::Host> Editor<hjkl_buffer::View, H> {
    /// Apply `edit` against the buffer and return the inverse so the
    /// host can push it onto an undo stack. Side effects: dirty
    /// flag, change-list ring, mark / jump-list shifts, change_log
    /// append, fold invalidation around the touched rows.
    ///
    /// The primary edit funnel — both FSM operators and ex commands
    /// route mutations through here so the side effects fire
    /// uniformly.
    pub fn mutate_edit(&mut self, edit: hjkl_buffer::Edit) -> hjkl_buffer::Edit {
        if let Some(noop) = self.refuse_edit() {
            let _ = edit;
            return noop;
        }
        self.shift_extra_selections(&edit);
        let plan = self.edit_rebase_plan(&edit);
        self.snapshot_u_line(plan.pre_row);
        // Capture the pre-edit cursor for the dot mark (`'.` / `` `. ``).
        // Vim's `:h '.` says "the position where the last change was made",
        // meaning the change-start, not the post-insert cursor. We snap it
        // here before `apply_buffer_edit` moves the cursor.
        let pre_edit_pos = buf_cursor_rc(&self.buffer);

        let inverse = self.apply_edit_to_buffer(edit);
        let post_edit_pos = buf_cursor_rc(&self.buffer);
        // Row-count delta the edit produced, needed both to decide how
        // folds react (below) and to shift marks/jumplist (below).
        // Computed here, right after the buffer mutation, so both use
        // the same value.
        let post_rows = buf_row_count(&self.buffer);
        let delta = post_rows as isize - plan.pre_rows as isize;

        self.shift_marks_and_folds(plan, &inverse, post_edit_pos.0, delta);
        self.record_change(pre_edit_pos, post_edit_pos);
        self.mark_content_dirty();
        inverse
    }

    /// Return a self-inverse no-op edit when the buffer refuses mutations,
    /// or `None` when the edit may proceed.
    fn refuse_edit(&self) -> Option<hjkl_buffer::Edit> {
        // `nomodifiable` OR the BLAME view overlay short-circuits every
        // mutation funnel: no buffer change, no dirty flag, no undo entry,
        // no change-log emission. We swallow the requested `edit` and hand
        // back a self-inverse no-op (`InsertStr` of an empty string at the
        // current cursor) so callers that push the return value onto an undo
        // stack still get a structurally valid round trip.
        // Note: `readonly` no longer blocks edits here — it only gates `:w`.
        if !self.settings.modifiable || self.view == crate::ViewMode::Blame {
            Some(hjkl_buffer::Edit::InsertStr {
                at: buf_cursor_pos(&self.buffer),
                text: String::new(),
            })
        } else {
            None
        }
    }

    /// Rewrite secondary selections against the pre-edit buffer geometry,
    /// dropping any selection that cannot be tracked exactly.
    fn shift_extra_selections(&mut self, edit: &hjkl_buffer::Edit) {
        // Multi-cursor (#63): every edit cascades, so the secondary selections
        // have to be rewritten against the *pre-edit* geometry or they end up
        // pointing at the wrong text. This is the single edit funnel, so doing it
        // here covers every mutation in the engine by construction. BOTH ends move
        // together, and a selection the shift cannot track exactly is dropped
        // whole, never guessed and never half-tracked — see `selection_shift`.
        if self.extra_selections.is_empty() {
            return;
        }
        // `JoinLines` geometry depends on how long each row was *before* the
        // join, so the metrics have to be read here — after `apply_buffer_edit`
        // they describe the wrong buffer.
        let rows = buf_row_count(&self.buffer);
        let lens: Vec<usize> = (0..rows).map(|r| buf_line_chars(&self.buffer, r)).collect();
        self.extra_selections.retain_mut(|s| {
            match crate::selection_shift::shift_sel(
                *s,
                edit,
                |r| lens.get(r).copied().unwrap_or(0),
                rows,
            ) {
                Some(shifted) => {
                    *s = shifted;
                    true
                }
                None => false,
            }
        });
    }

    /// Compute the pre-edit row count, cursor row, charwise join span, and
    /// mark/fold rebase anchor row for `edit`.
    fn edit_rebase_plan(&self, edit: &hjkl_buffer::Edit) -> EditRebasePlan {
        let pre_row = buf_cursor_row(&self.buffer);
        let pre_rows = buf_row_count(&self.buffer);
        // The row marks, folds and jumps rebase from. A linewise delete removes
        // exactly its own rows, which start above the cursor when the motion
        // went upward (`dk`, `d'a`); every other edit rebases from the cursor.
        // A charwise delete across rows joins its last row onto its first,
        // which survives: only the rows between and the last one go.
        let charwise_join = match edit {
            hjkl_buffer::Edit::DeleteRange {
                start,
                end,
                kind: hjkl_buffer::MotionKind::Char,
            }
            | hjkl_buffer::Edit::Replace { start, end, .. }
                if start.row != end.row =>
            {
                let (top, bot) = if (start.row, start.col) <= (end.row, end.col) {
                    (start, end)
                } else {
                    (end, start)
                };
                Some((top.row, bot.row, top.col))
            }
            hjkl_buffer::Edit::DeleteRange {
                kind:
                    hjkl_buffer::MotionKind::Char
                    | hjkl_buffer::MotionKind::Line
                    | hjkl_buffer::MotionKind::Block,
                ..
            }
            | hjkl_buffer::Edit::Replace { .. }
            | hjkl_buffer::Edit::InsertChar { .. }
            | hjkl_buffer::Edit::InsertStr { .. }
            | hjkl_buffer::Edit::JoinLines { .. }
            | hjkl_buffer::Edit::SplitLines { .. }
            | hjkl_buffer::Edit::InsertBlock { .. }
            | hjkl_buffer::Edit::DeleteBlockChunks { .. } => None,
        };
        let rebase_row = match edit {
            hjkl_buffer::Edit::DeleteRange {
                start,
                end,
                kind: hjkl_buffer::MotionKind::Line,
            } => start.row.min(end.row),
            // `gJ` keeps `row` and folds the rows after it into it.
            hjkl_buffer::Edit::JoinLines { row, .. } => row + 1,
            hjkl_buffer::Edit::DeleteRange {
                kind: hjkl_buffer::MotionKind::Char | hjkl_buffer::MotionKind::Block,
                ..
            }
            | hjkl_buffer::Edit::InsertChar { .. }
            | hjkl_buffer::Edit::InsertStr { .. }
            | hjkl_buffer::Edit::SplitLines { .. }
            | hjkl_buffer::Edit::Replace { .. }
            | hjkl_buffer::Edit::InsertBlock { .. }
            | hjkl_buffer::Edit::DeleteBlockChunks { .. } => match charwise_join {
                Some((top, _, _)) => top + 1,
                None => pre_row,
            },
        };
        EditRebasePlan {
            pre_row,
            pre_rows,
            charwise_join,
            rebase_row,
        }
    }

    /// Snapshot `pre_row` for `U` (`:h U`) line-undo tracking when the edit
    /// moves onto a different row.
    fn snapshot_u_line(&mut self, pre_row: usize) {
        // `U` (`:h U`) bookkeeping: remember `pre_row`'s text before the
        // first change lands on it, so `undo_line` can restore it later.
        // Reset (fresh snapshot) whenever a change lands on a DIFFERENT
        // row than the one currently tracked. `undo_line` sets
        // `suppress_u_line_track` around its own restoring edits so this
        // generic path doesn't clobber the toggle swap it just performed.
        if self.suppress_u_line_track {
            return;
        }
        let mut bank = self.change_bank.lock().unwrap();
        let fresh = !matches!(&bank.u_line, Some((row, _)) if *row == pre_row);
        if fresh {
            bank.u_line = Some((pre_row, buf_line(&self.buffer, pre_row).unwrap_or_default()));
        }
    }

    /// Emit change-log and `ContentEdit` events, apply `edit` to the buffer,
    /// and return its inverse.
    fn apply_edit_to_buffer(&mut self, edit: hjkl_buffer::Edit) -> hjkl_buffer::Edit {
        // Map the underlying buffer edit to a SPEC EditOp for
        // change-log emission before consuming it. Coarse — see
        // change_log field doc on the struct. Skipped entirely when no
        // host subscribed (default): the Vec build + payload clone were
        // the per-edit cost the opt-in exists to remove.
        if self.buffer.change_log_enabled() {
            self.buffer.extend_change_log(edit_to_editops(&edit));
        }
        // Compute ContentEdit fan-out from the pre-edit buffer state.
        // Done before `apply_buffer_edit` consumes `edit` so we can
        // inspect the operation's fields and the buffer's pre-edit row
        // bytes (needed for byte_of_row / col_byte conversion). Edits
        // are pushed onto pending_content_edits for host drain.
        let content_edits = content_edits_from_buffer_edit(&self.buffer, &edit);
        self.buffer.extend_pending_content_edits(content_edits);
        // 0.0.42 (Patch C-δ.7): the `apply_edit` reach is centralized
        // in [`crate::buf_helpers::apply_buffer_edit`] (option (c) of
        // the 0.0.42 plan — see that fn's doc comment). The free fn
        // takes `&mut hjkl_buffer::View` so the editor body itself
        // no longer carries a `self.buffer.<inherent>` hop.
        apply_buffer_edit(&mut self.buffer, edit)
    }

    /// Invalidate folds for same-row-count edits, or migrate marks,
    /// jump-list entries, and folds when the row count changed.
    fn shift_marks_and_folds(
        &mut self,
        plan: EditRebasePlan,
        inverse: &hjkl_buffer::Edit,
        post_row: usize,
        delta: isize,
    ) {
        if delta == 0 {
            // No row-count change: approximate vim's "opening the fold
            // you just edited inside" by dropping any fold covering
            // either the pre-edit or post-edit cursor row. This catches
            // the common single-line edit shapes but is a blunt
            // approximation — see `apply_fold_op`'s Invalidate doc.
            //
            // When the edit DOES change the row count, folds instead go
            // through `shift_marks_after_edit` -> `rebase_folds` below,
            // which grows/shrinks/clips/drops a fold precisely instead of
            // always dropping it (#audit-r2 fix 1).
            let lo = plan.pre_row.min(post_row);
            let hi = plan.pre_row.max(post_row);
            self.apply_fold_op(crate::types::FoldOp::Invalidate {
                start_row: lo,
                end_row: hi,
            });
            return;
        }
        // Shift / drop marks + jump-list entries (and folds, via
        // `rebase_folds` inside `shift_marks_after_edit`) to track the row
        // delta the edit produced. Without this, every line-changing
        // edit silently invalidates `'a`-style positions.
        if let Some((top, bot, top_col)) = plan.charwise_join {
            self.join_row_marks(bot, top, |c| c + top_col);
        }
        // Each joined row's marks follow its text to where it now
        // starts on `row`: the length `row` had before that join, plus
        // the space the join put in.
        if let hjkl_buffer::Edit::SplitLines {
            row,
            cols,
            inserted_spaces,
        } = inverse
        {
            for (i, (&col, &space)) in cols.iter().zip(inserted_spaces).enumerate() {
                let start = col + usize::from(space);
                self.join_row_marks(row + 1 + i, *row, |c| c + start);
            }
        }
        self.shift_marks_after_edit(plan.rebase_row, delta);
    }

    /// Update the dot mark (`'.` / `` `. ``) and change-list ring in
    /// `change_bank` for this edit.
    fn record_change(&mut self, pre_edit_pos: (usize, usize), post_edit_pos: (usize, usize)) {
        // Dot mark / changelist record the PRE-edit position (change
        // start), matching vim's `:h '.` semantics — verified against real
        // nvim across single-/multi-char inserts, appends, `dw`, `dd`, and
        // `x`: `g;` / `` `. `` always land at the change's *start*, never
        // wherever the cursor ended up after typing. Previously `'.` used
        // the post-edit cursor (diverged from nvim on `iX<Esc>j`) and `g;`
        // used it too (diverged on any multi-char change: `AY<Esc>` at the
        // end of a 3-char line landed `g;` on col 4, past the Y, instead
        // of col 3, on it).
        //
        // A whole insert-mode session (`AXYZ<Esc>`) is vim's ONE change,
        // not three, even though each keystroke is its own `mutate_edit`
        // call — confirmed against real nvim (a second `g;` right after
        // `AXYZ<Esc>` errors "at start of changelist" rather than finding
        // a second entry). Detect burst continuation by comparing this
        // edit's pre-edit position against the PREVIOUS call's post-edit
        // position: an unbroken typing stream leaves the cursor exactly
        // where the next keystroke's edit begins. A `cw`-style
        // delete-then-insert combo also chains this way naturally (the
        // delete's post-edit cursor is the insert's start), so it lands
        // `g;` at the deletion point — matching vim's "one logical
        // change" treatment of the whole combo.
        //
        // Per-buffer (audit B3): both the dot mark and the change-list ring
        // live in the shared `ChangeBank`, so an edit here is visible to
        // `` `. `` / `g;` from any other window/split on this same buffer.
        let mut bank = self.change_bank.lock().unwrap();
        let same_burst = bank.last_edit_end == Some(pre_edit_pos);
        if !same_burst {
            bank.last_edit = Some(pre_edit_pos);
            // Append to the change-list ring (skip when the cursor sits on
            // the same cell as the last entry — back-to-back keystrokes on
            // one column shouldn't pollute the ring). A new edit while
            // walking the ring trims the forward half, vim style.
            if bank.list.last() != Some(&pre_edit_pos) {
                if let Some(idx) = bank.cursor.take() {
                    bank.list.truncate(idx + 1);
                }
                bank.list.push(pre_edit_pos);
                let len = bank.list.len();
                if len > crate::types::CHANGE_LIST_MAX {
                    bank.list.drain(0..len - crate::types::CHANGE_LIST_MAX);
                }
            }
        }
        bank.cursor = None;
        bank.last_edit_end = Some(post_edit_pos);
    }

    /// Replace rows `top..=bot` (0-based, inclusive) with `new_lines` via a
    /// single bounded [`hjkl_buffer::Edit::Replace`] splice.
    ///
    /// Shared by [`Editor::toggle_comment_range`] and
    /// [`Editor::filter_range`] (audit D1 / D4): both used to rebuild the
    /// entire document as a `Vec<String>` + rejoin on every call —
    /// O(document size) for a range-scoped edit — which made `gcc` /
    /// `gc{motion}` and `:!`/`:%!` filters cost a full-document
    /// reallocation even when touching a single line. Routing through
    /// [`Editor::mutate_edit`] instead touches only the affected char span
    /// in the rope, so cost is O(edit size).
    ///
    /// `new_lines` may have a different row count than `bot - top + 1`
    /// (a filter can add/remove/keep lines) — including empty (deletes
    /// the range entirely). This is why the caller passes rows rather
    /// than a pre-joined string: `&[]` (delete) and `&[String::new()]`
    /// (replace with one blank line) join to the same `""` but must
    /// splice differently — the former must also swallow one of the
    /// range's boundary newlines, the latter must not.
    ///
    /// The boundary-newline math mirrors `do_delete_range`'s
    /// `MotionKind::Line` case (which already handles vim's "last row
    /// keeps no trailing newline" rule): when `bot` is not the buffer's
    /// last row, the replace span runs through the newline *after* `bot`
    /// and the inserted text re-adds it; when `bot` *is* the last row,
    /// the span instead runs from the end of row `top - 1` (swallowing
    /// the newline *before* `top`) so the buffer never grows a trailing
    /// empty row that didn't exist before.
    ///
    /// Cursor lands at `(top, 0)` — vim-commentary / filter parity —
    /// overriding wherever [`hjkl_buffer::Edit::Replace`] would otherwise
    /// leave it (end of the inserted text).
    ///
    /// Callers must call [`Editor::push_undo`] first so the whole
    /// operation lands as a single undo step (same contract `restore`
    /// callers already followed).
    pub(super) fn splice_row_range(&mut self, top: usize, bot: usize, new_lines: &[String]) {
        let row_count = buf_row_count(&self.buffer);
        let bot_is_last_row = bot + 1 >= row_count;
        let joined = new_lines.join("\n");

        let (start, end, with) = if !bot_is_last_row {
            // Rows exist after `bot` — span through the newline that
            // separates `bot` from `bot + 1` and re-add it (unless the
            // range is being deleted outright, i.e. `new_lines` is empty).
            let with = if new_lines.is_empty() {
                String::new()
            } else {
                format!("{joined}\n")
            };
            (
                hjkl_buffer::Position::new(top, 0),
                hjkl_buffer::Position::new(bot + 1, 0),
                with,
            )
        } else if top > 0 {
            // `bot` is the last row but rows exist before `top` — span
            // from the end of row `top - 1` (swallowing the newline
            // before `top`) through end-of-buffer, mirroring the
            // linewise-delete "no trailing-newline orphan" rule.
            let prev_end_col = buf_line_chars(&self.buffer, top - 1);
            let bot_end_col = buf_line_chars(&self.buffer, bot);
            let with = if new_lines.is_empty() {
                String::new()
            } else {
                format!("\n{joined}")
            };
            (
                hjkl_buffer::Position::new(top - 1, prev_end_col),
                hjkl_buffer::Position::new(bot, bot_end_col),
                with,
            )
        } else {
            // Whole buffer is the range (`top == 0`, `bot` == last row).
            let bot_end_col = buf_line_chars(&self.buffer, bot);
            (
                hjkl_buffer::Position::new(0, 0),
                hjkl_buffer::Position::new(bot, bot_end_col),
                joined,
            )
        };

        self.mutate_edit(hjkl_buffer::Edit::Replace { start, end, with });
        buf_set_cursor_rc(&mut self.buffer, top, 0);
    }
}
