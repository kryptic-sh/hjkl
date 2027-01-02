//! Settle: the one cleanup after an edit.
//!
//! Every edit path ends here instead of carrying its own copy of the
//! after-edit bookkeeping. Settle asks each slot what changed since its last
//! settled generation ([`BufferSlot::settled_gen`](super::BufferSlot)), so it
//! can run after anything — a key dispatch, an ex command, an LSP edit — twice
//! without harm, and cannot be skipped by a handler that forgot to say it
//! edited.

use hjkl_engine::Host;

use super::App;

impl App {
    /// The one cleanup after an edit: reconcile the focused view, then fan
    /// every slot's changes since it last settled into the syntax layer, the
    /// language server, sibling windows, folds and the diff pair.
    ///
    /// Idempotent: a second call with nothing new finds equal generations,
    /// drains empty queues and leaves the recompute gate unchanged.
    pub(crate) fn settle(&mut self) {
        self.settle_inner(false);
    }

    /// Like [`Self::settle`], but defers the syntax recompute to the event
    /// loop's [`pending_recompute`](Self::pending_recompute) flush (one query
    /// per drawn frame) instead of running it synchronously. Used by the
    /// keystroke arms and the mouse handlers, where a burst of events in one
    /// loop iteration would otherwise pay a tree-sitter query per event.
    pub(crate) fn settle_deferred(&mut self) {
        self.settle_inner(true);
    }

    /// Push one undo step for slot `idx` before an edit made outside a key
    /// dispatch (an LSP edit or format). Prefers the focused window when it
    /// shows the slot, else the first window showing it, so the snapshot
    /// carries a live window's cursor and marks; a slot with no window
    /// snapshots its own view headlessly.
    pub(crate) fn push_undo_for_slot(&mut self, idx: usize) {
        let focused_window = self.focused_window();
        let focused_shows_slot = self
            .windows
            .get(focused_window)
            .and_then(|w| w.as_ref())
            .is_some_and(|w| w.slot == idx);
        let wid = if focused_shows_slot {
            Some(focused_window)
        } else {
            self.windows_for_slot(idx).into_iter().next()
        };
        if let Some(wid) = wid
            && let Some(ed) = self.window_editors.get_mut(&wid)
        {
            ed.push_undo();
            return;
        }
        self.slots[idx].push_undo_headless();
    }

    fn settle_inner(&mut self, defer_recompute: bool) {
        // An edit made through another view (a language server's) can leave
        // the focused window outside its buffer, and everything below, as
        // well as the next frame, reads its cursor.
        self.clamp_window_to_buffer(self.focused_window());
        // Keymap-dispatched motions go through `apply_motion_kind` which does
        // not call `ensure_cursor_in_scrolloff` (the engine FSM `step()` path
        // does it explicitly); without this the cursor advances off-screen and
        // the viewport top_row never updates. Idempotent for in-bounds cursors.
        self.active_editor_mut().ensure_cursor_in_scrolloff();
        // Propagate a mode change (i/I/a/A/o/O via the app keymap) to the host
        // cursor shape. Idempotent when the mode did not change.
        self.active_editor_mut().emit_cursor_shape_if_changed();
        self.sync_viewport_from_editor();

        let focused_slot = self.focused_slot_idx();
        let focused_window = self.focused_window();
        let mut any_slot_changed = false;
        let mut any_content_reset = false;
        let mut any_had_fold_ops = false;

        for idx in 0..self.slots.len() {
            // A `:set` of `'endofline'` or `'fixendofline'` changes the text
            // the language server should hold without editing the buffer.
            if self.lsp_final_newline_is_stale(idx) {
                self.lsp_notify_change_for_slot(idx, &[]);
            }
            let dg = self.slots[idx].buffer().dirty_gen();
            if dg == self.slots[idx].settled_gen {
                continue;
            }
            any_slot_changed = true;
            let buffer_id = self.slots[idx].buffer_id;
            // The focused window's own cursor belongs to the engine; every
            // other window on the edited slot is a sibling to rebase. A
            // non-focused slot has no focused window, so all its windows are.
            let excluded = (idx == focused_slot).then_some(focused_window);

            let content_reset = self.slots[idx].take_content_reset();
            if content_reset {
                self.syntax.reset(buffer_id);
                self.install_syntax_spans_for_slot(idx, &[]);
            }
            let edits = self.slots[idx].take_content_edits();
            if !edits.is_empty() {
                self.syntax.apply_edits(buffer_id, &edits);
                self.shift_syntax_spans_for_slot(idx, &edits);
            }
            let dirty = self.slots[idx].take_dirty();
            if dirty && self.is_dirty(idx) {
                self.slots[idx].is_new_file = false;
            }
            // Content changed when a channel says so, or when `dirty_gen`
            // moved without `fold_gen` moving: only a fold mutation bumps both
            // (`View::folds_changed` bumps `fold_gen` and `dirty_gen`;
            // `View::apply_edit` bumps `dirty_gen` alone). So a changed
            // `dirty_gen` with an equal `fold_gen` is a content edit from some
            // direct buffer path that queued no edit and raised no dirty flag.
            // Notify the server in every such case;
            // `lsp_notify_change_for_slot`'s own generation guard keeps a
            // repeated call a no-op, and a fold-only bump sends nothing.
            let content_changed = content_reset
                || !edits.is_empty()
                || dirty
                || self.slots[idx].buffer().fold_gen() == self.slots[idx].settled_fold_gen;
            if content_changed {
                // After a content reset the queue holds only what came after
                // it, so the servers are sent the whole text.
                let changes: &[_] = if content_reset { &[] } else { &edits };
                self.lsp_notify_change_for_slot(idx, changes);
            }
            self.lsp_changes_drained(idx);
            self.shift_sibling_folds(idx, excluded, &edits);
            self.rebase_sibling_cursors(idx, excluded, &edits);
            // After the rebase, which works from each window's position before
            // the edit. A content reset queues no edits to rebase by.
            for wid in self.windows_for_slot(idx) {
                self.clamp_window_to_buffer(wid);
            }
            if !self.slots[idx].buffer().take_fold_ops().is_empty() {
                any_had_fold_ops = true;
            }
            any_content_reset |= content_reset;
            let settled_gen = self.slots[idx].buffer().dirty_gen();
            let settled_fold_gen = self.slots[idx].buffer().fold_gen();
            self.slots[idx].settled_gen = settled_gen;
            self.slots[idx].settled_fold_gen = settled_fold_gen;
        }

        if !self.diff_windows.is_empty() {
            // Alignment is gen-keyed: a no-op unless the participating
            // windows or buffer content actually changed.
            if any_slot_changed {
                self.refresh_diff_alignment();
            }
            // Scroll-bind the partner window to the focused one on every
            // settle: it follows the focused window's top_row, which moves on
            // a pure scroll or cursor motion with no content generation bump.
            self.sync_diff_scroll();
        }

        self.drain_engine_errors();

        // Only re-run the tree-sitter viewport query when something that
        // affects syntax spans changed: buffer content (dirty_gen), a content
        // reset, a fold toggle, or a viewport scroll/resize/buffer switch. A
        // pure cursor move (notably a mouse selection drag, which fires many
        // events per second) leaves all of these identical, so recomputing
        // would be wasted work. Selection, search and matchparen highlights are
        // render-time overlays and refresh each frame regardless of this gate.
        let view_now = {
            let buffer_id = self.active().buffer_id;
            let vp = self.active_editor().host().viewport();
            let dg = self.active_editor().buffer().dirty_gen();
            (buffer_id, vp.top_row, vp.height, dg)
        };
        let view_changed =
            any_content_reset || any_had_fold_ops || self.last_synced_syntax_view != Some(view_now);
        if view_changed || (!defer_recompute && self.pending_recompute) {
            // Record the view before branching: a deferred settle's recompute
            // is flushed by the event loop's `pending_recompute` pass, and
            // recording the view here stops a later deferred settle with
            // nothing new from queueing that pass again every frame.
            self.last_synced_syntax_view = Some(view_now);
            if defer_recompute {
                // Flushed once at the top of the event loop before drawing.
                self.pending_recompute = true;
            } else {
                // A synchronous recompute supersedes a deferred one.
                self.pending_recompute = false;
                self.recompute_and_install();
            }
        }
    }
}
