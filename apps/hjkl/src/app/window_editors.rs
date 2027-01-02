//! What each window keeps of its buffer: editor, cursor, scroll, folds, spans.

use super::{
    App,
    STATUS_LINE_HEIGHT,
    window,
};
use crate::host::TuiHost;
use hjkl_buffer::{
    Position,
    View,
};
use hjkl_engine::{
    Editor,
    Host,
    Options,
};
use hjkl_engine_tui::EditorRatatuiExt;
use hjkl_vim::VimEditorExt;

/// Rebase a document row against one `ContentEdit` (#151 Phase E). The edit
/// replaced rows `[start, old_end]` with `[start, new_end]`:
/// - above the change (`row <= start`) → unchanged;
/// - inside it (`start < row <= old_end`) → clamp to the new end;
/// - below it (`row > old_end`) → shift by the net row delta.
fn rebase_row_for_edit(row: usize, start: usize, old_end: usize, new_end: usize) -> usize {
    if row <= start {
        row
    } else if row <= old_end {
        row.min(new_end)
    } else {
        (row as isize + (new_end as isize - old_end as isize)).max(0) as usize
    }
}

impl App {
    /// Install fresh ratatui-styled syntax spans into every window editor
    /// showing slot `idx` (#151 Stage 2b — `styled_spans` live on the
    /// window's `Editor`, not the shared `Buffer`, so a buffer open in N
    /// splits needs N installs).
    pub(crate) fn install_syntax_spans_for_slot(
        &mut self,
        idx: usize,
        spans: &[Vec<(usize, usize, ratatui::style::Style)>],
    ) {
        for wid in self.windows_for_slot(idx) {
            if let Some(ed) = self.window_editors.get_mut(&wid) {
                // Borrowed install — each editor interns its own copy of the
                // spans, but the ratatui-typed table is never cloned per
                // window.
                ed.install_ratatui_syntax_spans(spans);
            }
        }
    }

    /// Patch a row range of ratatui-styled syntax spans into every window
    /// editor showing slot `idx`. See [`Self::install_syntax_spans_for_slot`].
    pub(crate) fn patch_syntax_spans_for_slot(
        &mut self,
        idx: usize,
        rows: std::ops::Range<usize>,
        spans: &[Vec<(usize, usize, ratatui::style::Style)>],
    ) {
        for wid in self.windows_for_slot(idx) {
            if let Some(ed) = self.window_editors.get_mut(&wid) {
                ed.patch_ratatui_syntax_spans_range(rows.clone(), spans);
            }
        }
    }

    /// Shift installed syntax spans across `edits` in every window editor
    /// showing slot `idx`. See [`Self::install_syntax_spans_for_slot`].
    pub(crate) fn shift_syntax_spans_for_slot(
        &mut self,
        idx: usize,
        edits: &[hjkl_engine::types::ContentEdit],
    ) {
        for wid in self.windows_for_slot(idx) {
            if let Some(ed) = self.window_editors.get_mut(&wid) {
                ed.shift_syntax_spans_for_edits(edits);
            }
        }
    }

    /// Undo-preserving whole-buffer content replace for slot `idx`, from a
    /// site with no specific window in scope (e.g. an async format-worker
    /// result). Routes through a live window editor showing the slot when
    /// one exists (matches interactive `Editor::set_content_undoable`
    /// exactly); otherwise falls back to the slot-level headless path (#151
    /// Stage 2b rule 5 escape hatch — see `BufferSlot::set_content_undoable_headless`).
    pub(crate) fn set_content_undoable_for_slot(&mut self, idx: usize, text: &str) {
        if let Some(&wid) = self.windows_for_slot(idx).first()
            && let Some(ed) = self.window_editors.get_mut(&wid)
        {
            ed.set_content_undoable(text);
            return;
        }
        self.slots[idx].set_content_undoable_headless(text);
    }

    /// The editor for window `win_id` (the View — single source of per-window
    /// cursor/viewport/is_blame, #151). `window_editors` no longer has a
    /// static per-slot fallback to reach for (#151 Stage 2b removed the slot
    /// bridge editor) — panics if the entry is missing, which the invariant
    /// (a key exists here iff `windows[id]` is `Some`) guarantees never
    /// happens once `reconcile_window_editors` has run at least once (always
    /// true after `App::new` returns).
    pub(crate) fn window_editor(&self, win_id: window::WindowId) -> &Editor<View, TuiHost> {
        self.window_editors
            .get(&win_id)
            .expect("window_editors must have an entry for every open window")
    }

    /// Cursor `(row, col)` for slot `idx`, read from a window editor showing it
    /// (#151 single source of truth) — the focused window if it shows the slot,
    /// else any window on the slot, else the slot's own (not generally
    /// meaningful) `View` cursor. For per-slot machinery (swap metadata,
    /// autoreload) that must pick one view's cursor.
    pub(crate) fn slot_cursor(&self, idx: usize) -> (usize, usize) {
        let win_id = if self
            .windows
            .get(self.focused_window())
            .and_then(|w| w.as_ref())
            .map(|w| w.slot)
            == Some(idx)
        {
            Some(self.focused_window())
        } else {
            self.windows
                .iter()
                .enumerate()
                .find_map(|(id, w)| w.as_ref().filter(|w| w.slot == idx).map(|_| id))
        };
        match win_id.and_then(|id| self.window_editors.get(&id)) {
            Some(e) => {
                let c = e.buffer().cursor();
                (c.row, c.col)
            }
            None => {
                let c = self.slots[idx].buffer().cursor();
                (c.row, c.col)
            }
        }
    }

    pub(crate) fn window_cursor(&self, win_id: window::WindowId) -> (usize, usize) {
        self.window_editors.get(&win_id).map_or((0, 0), |e| {
            let c = e.buffer().cursor();
            (c.row, c.col)
        })
    }

    /// Scroll origin `(top_row, top_col)` of window `win_id`, read from its own
    /// editor's viewport (#151 Phase D — the single source of truth).
    pub(crate) fn window_scroll(&self, win_id: window::WindowId) -> (usize, usize) {
        self.window_editors.get(&win_id).map_or((0, 0), |e| {
            let vp = e.host().viewport();
            (vp.top_row, vp.top_col)
        })
    }

    /// Seed a freshly-created window's editor with an inherited cursor + scroll
    /// (#151 Phase D) — used by splits so the new window opens at the source
    /// window's position. The window editor must already exist (call
    /// `reconcile_window_editors` first). No-op if absent.
    pub(crate) fn seed_window_editor(
        &mut self,
        win_id: window::WindowId,
        cursor_row: usize,
        cursor_col: usize,
        top_row: usize,
        top_col: usize,
    ) {
        if let Some(e) = self.window_editors.get_mut(&win_id) {
            e.jump_cursor(cursor_row, cursor_col);
            let vp = e.host_mut().viewport_mut();
            vp.top_row = top_row;
            vp.top_col = top_col;
        }
    }

    /// Bring what window `win_id` keeps of its buffer back inside it: the
    /// cursor, the Visual anchors and the top row. An edit made through
    /// another view moves none of them. Positions already inside stay put.
    pub(crate) fn clamp_window_to_buffer(&mut self, win_id: window::WindowId) {
        let Some(ed) = self.window_editors.get_mut(&win_id) else {
            return;
        };
        let clamp = |ed: &Editor<View, TuiHost>, (row, col): (usize, usize)| {
            let inside = ed.buffer().clamp_position(Position::new(row, col));
            (inside.row, inside.col)
        };
        let last_row = ed.buffer().row_count().saturating_sub(1);

        let cursor = ed.buffer().cursor();
        let (row, col) = clamp(ed, (cursor.row, cursor.col));
        if (row, col) != (cursor.row, cursor.col) {
            ed.set_cursor_quiet(row, col);
        }

        let anchor = ed.visual_anchor();
        if ed.visual_line_anchor() > last_row {
            ed.set_visual_line_anchor(last_row);
        }
        // Set after the line anchor, whose setter can overwrite it.
        let anchor = clamp(ed, anchor);
        if ed.visual_anchor() != anchor {
            ed.set_visual_anchor(anchor);
        }
        let block = ed.block_anchor();
        let inside = clamp(ed, block);
        if inside != block {
            ed.set_block_anchor(inside);
        }

        let viewport = ed.host_mut().viewport_mut();
        viewport.top_row = viewport.top_row.min(last_row);
    }

    /// Rebase the cursor + scroll of every *sibling* window (one showing
    /// `slot_idx`, other than `excluded`) against `edits` produced by an edit
    /// of that slot (#151 Phase E — multi-window same-buffer cursor rebase).
    /// Each `ContentEdit` replaces document rows `[start, old_end]` with
    /// `[start, new_end]`: a sibling position below the change shifts by the
    /// net row delta, one inside the change clamps to the new end, one above is
    /// untouched. Row-level only (the impactful case); the focused window's own
    /// cursor is owned by the engine and not touched here.
    pub(crate) fn rebase_sibling_cursors(
        &mut self,
        slot_idx: usize,
        excluded: Option<window::WindowId>,
        edits: &[hjkl_engine::types::ContentEdit],
    ) {
        if edits.is_empty() {
            return;
        }
        let siblings: Vec<window::WindowId> = self
            .windows
            .iter()
            .enumerate()
            .filter_map(|(id, w)| w.as_ref().map(|w| (id, w.slot)))
            .filter(|&(id, s)| s == slot_idx && Some(id) != excluded)
            .map(|(id, _)| id)
            .collect();
        for sid in siblings {
            let Some(e) = self.window_editors.get_mut(&sid) else {
                continue;
            };
            let cur = e.buffer().cursor();
            let mut row = cur.row;
            let mut top = e.host().viewport().top_row;
            for ed in edits {
                let start = ed.start_position.0 as usize;
                let old_end = ed.old_end_position.0 as usize;
                let new_end = ed.new_end_position.0 as usize;
                row = rebase_row_for_edit(row, start, old_end, new_end);
                top = rebase_row_for_edit(top, start, old_end, new_end);
            }
            if row != cur.row {
                e.set_cursor_quiet(row, cur.col);
            }
            e.host_mut().viewport_mut().top_row = top;
        }
    }

    /// Fetch (or create) the shared changelist bank for `buffer_id` (audit
    /// B3). Every window's view editor attached to the same `buffer_id`
    /// must be wired to the SAME `Arc` so `g;`/`` `. `` in one split see
    /// edits made from another split on that buffer. Callers pair this with
    /// `Editor::set_current_buffer_id(buffer_id)` /
    /// `Editor::set_change_bank_arc(..)` at every site that retargets an
    /// editor's buffer (mirrors how the other shared banks are wired
    /// alongside `set_current_buffer_id`).
    pub(crate) fn change_bank_for(
        &mut self,
        buffer_id: u64,
    ) -> std::sync::Arc<std::sync::Mutex<hjkl_engine::ChangeBank>> {
        self.change_banks
            .entry(buffer_id)
            .or_insert_with(|| {
                std::sync::Arc::new(std::sync::Mutex::new(hjkl_engine::ChangeBank::default()))
            })
            .clone()
    }

    /// Build a fresh per-window view editor onto `slot_idx`'s shared `Buffer`.
    /// Copies the slot's settings template so the new view renders
    /// identically; the cursor starts at the slot's own (not-generally-
    /// meaningful) `View` cursor — callers positioning a specific window
    /// (splits, swap recovery, startup `+N`/`+/pat`) explicitly re-seed via
    /// [`Self::seed_window_editor`] or by driving the window editor directly
    /// after this returns. Viewport dims default to the focused window's
    /// CURRENT editor dims when one exists (reasonable placeholder for a
    /// split, and correct for headless/`--nvim-api` mode, where
    /// `build_app` seeds the focused window's dims once up front and every
    /// later window should inherit that rather than a real terminal size
    /// that doesn't exist); falls back to the real terminal size for the
    /// very first window (nothing in `window_editors` yet). Either way the
    /// renderer publishes each window's real pane size on the next frame
    /// regardless (`publish_viewport_size`), so this is only a placeholder until then.
    pub(crate) fn make_view_editor(&self, slot_idx: usize) -> Editor<View, TuiHost> {
        let slot = &self.slots[slot_idx];
        let view = View::new_view(slot.buffer().content_arc());
        let mut ed = hjkl_vim::vim_editor(view, TuiHost::new(), Options::default());
        *ed.settings_mut() = slot.settings().clone();
        ed.set_current_buffer_id(slot.buffer_id);
        // Inherit the slot's own cursor so the first view onto a buffer keeps
        // any pre-window positioning (startup `+/pat` search, `+N`, a split
        // inheriting the source cursor) that a caller stashed there.
        let src_cursor = slot.buffer().cursor();
        ed.set_cursor_quiet(src_cursor.row, src_cursor.col);
        // Last-search is a shared bank (audit B2) wired by the caller
        // (`reconcile_window_editors`) via `set_search_arc` right after this
        // returns — no per-window copy needed, `n`/`N` see it live.
        let (w, h) = self
            .window_editors
            .get(&self.focused_window())
            .map(|e| {
                let vp = e.host().viewport();
                (vp.width, vp.height)
            })
            .or_else(|| {
                ttyr::terminal::size()
                    .ok()
                    .map(|(w, h)| (w, h.saturating_sub(STATUS_LINE_HEIGHT)))
            })
            .unwrap_or((80, 24));
        {
            let vp = ed.host_mut().viewport_mut();
            vp.width = w;
            vp.height = h;
        }
        ed.set_viewport_height(h);
        ed
    }

    /// Reconcile every window's editor with its current slot's `Buffer`
    /// (#151 Phase D). Rebuilds a window editor only when its content `Arc` no
    /// longer matches its slot's — so a pure slot-index reindex (e.g. after
    /// `:bd`) preserves the window's cursor, while a true buffer switch rebuilds
    /// the view (carrying over the window's [`OptScope::WindowLocal`] options).
    /// Drops editors for windows that are now `None`.
    pub(crate) fn reconcile_window_editors(&mut self) {
        self.debug_assert_window_kinds();
        let targets: Vec<(window::WindowId, usize)> = self
            .windows
            .iter()
            .enumerate()
            .filter_map(|(i, w)| w.as_ref().map(|w| (i, w.slot)))
            .collect();
        let live: std::collections::HashSet<window::WindowId> =
            targets.iter().map(|(id, _)| *id).collect();
        self.window_editors.retain(|id, _| live.contains(id));
        for (wid, slot) in targets {
            if slot >= self.slots.len() {
                continue;
            }
            let slot_content = self.slots[slot].buffer().content_arc();
            let prev_settings = match self.window_editors.get(&wid) {
                Some(e) if std::sync::Arc::ptr_eq(&e.buffer().content_arc(), &slot_content) => {
                    continue;
                }
                Some(e) => Some(e.settings().clone()),
                None => None,
            };
            let mut ed = self.make_view_editor(slot);
            if let Some(prev) = &prev_settings
                && !self.slots[slot].is_special()
            {
                hjkl_engine::options_registry::copy_scope(
                    ed.settings_mut(),
                    prev,
                    hjkl_engine::options_registry::OptScope::WindowLocal,
                );
            }
            ed.set_registers_arc(self.registers.clone());
            ed.set_global_marks_arc(self.global_marks.clone());
            ed.set_last_substitute_arc(self.last_substitute.clone());
            ed.set_abbrevs_arc(self.abbrevs.clone());
            ed.set_search_arc(self.search.clone());
            // Per-buffer changelist bank (audit B3): fetch-or-create the
            // bank keyed by this window's slot's buffer_id, and swap it
            // in — this is the point where a window's editor actually
            // (re)targets a buffer, so it is where the change-bank Arc
            // must be re-resolved too (unlike the five banks above,
            // which are one Arc for the whole session and never change).
            let bid = self.slots[slot].buffer_id;
            let bank = self.change_bank_for(bid);
            ed.set_change_bank_arc(bank);
            self.window_editors.insert(wid, ed);
        }
    }

    /// Invalidate sibling windows' folds across `edits` produced by an edit of
    /// `slot_idx`.
    ///
    /// History: `event_loop.rs`'s inline post-dispatch sync blocks each
    /// hand-duplicated pieces of [`App::settle`] instead of calling it, and
    /// this piece — sibling `window_folds` invalidation — was dropped from
    /// every copy. Without it, a sibling split's fold snapshot kept stale rows
    /// after an edit. The diff-pair refresh that used to live here is done once
    /// per settle (a no-op when no slot changed).
    pub(crate) fn shift_sibling_folds(
        &mut self,
        slot_idx: usize,
        excluded: Option<window::WindowId>,
        edits: &[hjkl_engine::types::ContentEdit],
    ) {
        // Window-level folds: an edit updates any fold in OTHER windows
        // showing this same slot, mirroring what the engine now does for the
        // focused window's own (shared-buffer) folds (audit-r2 fix 1):
        // a same-row-count edit (delta == 0) still just invalidates
        // (drops) any fold it overlapped — matching `mutate_edit`'s
        // cursor-band `Invalidate` — but a row-count-changing edit shifts
        // survivors by the row delta (growing/shrinking/clipping/dropping
        // as appropriate) via `shift_folds_after_edit`, the exact rule
        // `Editor::shift_marks_after_edit` -> `rebase_folds` applies to the
        // focused window. Without this, a sibling split's fold snapshot
        // would keep the stale-row bug fix 1 just closed, just for
        // unfocused windows.
        if edits.is_empty() {
            return;
        }
        let siblings: Vec<usize> = self
            .windows
            .iter()
            .enumerate()
            .filter_map(|(id, w)| w.as_ref().map(|w| (id, w.slot)))
            .filter(|&(id, s)| s == slot_idx && Some(id) != excluded)
            .map(|(id, _)| id)
            .collect();
        for sid in siblings {
            if let Some(folds) = self.window_folds.get_mut(&sid) {
                for e in edits {
                    let edit_start = e.start_position.0 as usize;
                    let old_end_row = e.old_end_position.0 as usize;
                    let new_end_row = e.new_end_position.0 as usize;
                    let delta = new_end_row as isize - old_end_row as isize;
                    if delta == 0 {
                        let lo = edit_start;
                        let hi = old_end_row.max(new_end_row);
                        hjkl_buffer::invalidate_folds(folds, lo, hi);
                    } else {
                        let drop_end = old_end_row.max(edit_start);
                        let shift_threshold = drop_end.max(edit_start + 1);
                        hjkl_buffer::shift_folds_after_edit(
                            folds,
                            edit_start,
                            drop_end,
                            shift_threshold,
                            delta,
                        );
                    }
                }
            }
        }
    }
}
