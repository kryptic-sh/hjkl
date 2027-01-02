//! The syntax of the open buffers: language, grammars, highlight spans, folds.

use hjkl_engine::Host;
use hjkl_engine_tui::EditorRatatuiExt;

use hjkl_buffer::{
    FoldIndex,
    View,
};

use super::App;
use super::syntax::{
    BufferId,
    DetectOptions,
    RenderOutput,
};

/// `height` screen rows from `top`, as a count of document rows: closed folds
/// hide rows that take no screen row.
fn height_past_folds(buf: &View, top: usize, height: usize) -> usize {
    // BUG 1 fix: `height` is measured in SCREEN rows, but closed folds
    // hide doc rows without consuming a screen row.  The renderer walks
    // more doc rows than `height` to fill the screen; rows beyond
    // `top + height` would miss syntax spans.  Expand the requested
    // doc-row range by counting hidden rows inside it so the syntax
    // layer covers the full visible doc range.
    //
    // One fold snapshot for the whole walk (`with_folds` holds the
    // content lock once) instead of `is_row_hidden` per row, which
    // re-locked and deep-cloned the fold `Vec` O(height) times per
    // syntax recompute. `row_count()` locks too, so it is read first.
    let row_count = buf.row_count();
    buf.with_folds(|folds| {
        // One merged-interval index for the whole walk: each "is this
        // doc row hidden" query is O(log F) instead of a linear scan
        // of the fold list per row.
        let fold_index = FoldIndex::new(folds);
        let mut screen = 0usize;
        let mut doc = top;
        while screen < height && doc < row_count {
            if fold_index.hides_row(doc) {
                // Hidden rows cost no screen rows but advance doc.
                doc += 1;
            } else {
                screen += 1;
                doc += 1;
            }
        }
        // `doc` is now the first doc row beyond the visible window.
        // The span range must cover `top..doc`, i.e. `doc - top` rows.
        doc.saturating_sub(top).max(height)
    })
}

impl App {
    /// Re-attach the grammar for `slot_idx`, honouring the slot's already
    /// detected filetype before re-deriving from the path.
    ///
    /// `slot.settings.filetype` is the buffer's language resolved at open time
    /// through the filetype seam, so an extensionless file detected by
    /// shebang/modeline keeps its grammar across re-attach — the path alone
    /// would re-resolve to Unknown. A file with no filetype at all falls back
    /// to the path lookup, which is a no-op (`Unknown`) for plain text.
    pub(crate) fn set_language_for_slot(&mut self, idx: usize) {
        let (buffer_id, filetype) = {
            let slot = &self.slots[idx];
            (slot.buffer_id, slot.settings.filetype.clone())
        };
        if !filetype.is_empty() {
            let _ = self.syntax.set_language_by_name(buffer_id, &filetype);
        } else if let Some(p) = self.slots[idx].filename.clone() {
            let _ = self.syntax.set_language_for_path(buffer_id, &p);
        }
    }

    /// Re-run the filetype seam for `slot_idx` against freshly loaded
    /// `content` and re-attach the grammar. Used by the reload paths (`:e`,
    /// autoreload), where vim re-detects on BufRead: a file that gained a
    /// shebang or modeline `ft=` picks up its language on reload, and one
    /// that lost them falls back to plain text.
    pub(crate) fn redetect_language_for_slot(&mut self, idx: usize, content: &str) {
        let (buffer_id, path, modeline, modelines) = {
            let slot = &self.slots[idx];
            (
                slot.buffer_id,
                slot.filename.clone(),
                slot.settings.modeline,
                slot.settings.modelines as usize,
            )
        };
        let Some(path) = path else { return };
        let opts = DetectOptions {
            modeline,
            modelines,
        };
        match self.syntax.detect_language(&path, Some(content), &opts) {
            Some(name) => {
                self.slots[idx].set_filetype(&name);
                let _ = self.syntax.set_language_by_name(buffer_id, &name);
            }
            None => {
                self.slots[idx].set_filetype("");
                let _ = self.syntax.set_language_for_path(buffer_id, &path);
            }
        }
        let filetype = self.slots[idx].settings().filetype.clone();
        for wid in self.windows_for_slot(idx) {
            if let Some(ed) = self.window_editors.get_mut(&wid) {
                ed.settings_mut().filetype.clone_from(&filetype);
            }
        }
    }

    /// Propagate a `:set filetype=…` on the focused editor to the slot
    /// template and re-attach grammar + LSP — vim's FileType-autocmd
    /// behaviour, which a bare engine `:set ft=` previously skipped (the
    /// value lived only on the focused window's editor, so nothing re-attached
    /// and the slot's template stayed stale). Called after a successful `:set`
    /// whose body named `filetype` / `ft`.
    pub(crate) fn apply_live_filetype_set(&mut self) {
        let idx = self.focused_slot_idx();
        let filetype = self.active_editor().settings().filetype.clone();
        self.slots[idx].set_filetype(&filetype);
        // Buffer-local: every window already showing this slot sees the same
        // filetype (the focused window's editor was just written by the
        // engine; the others were not).
        for wid in self.windows_for_slot(idx) {
            if let Some(ed) = self.window_editors.get_mut(&wid) {
                ed.settings_mut().filetype.clone_from(&filetype);
            }
        }
        self.set_language_for_slot(idx);
        self.lsp_attach_buffer(idx);
        self.pending_recompute = true;
    }

    /// Poll in-flight async grammar loads and wire any that completed.
    ///
    /// Returns `true` when at least one load resolved and a redraw is needed.
    pub(crate) fn poll_grammar_loads(&mut self) -> bool {
        let events = self.syntax.poll_pending_loads();
        if events.is_empty() {
            return false;
        }
        for event in &events {
            use crate::syntax::LoadEventKind;
            hjkl_syntax::SyntaxLayer::dispatch_load_event(event, |kind| match kind {
                LoadEventKind::Ready { id, name } => {
                    tracing::debug!("grammar load complete: {name} (buffer {id})");
                    // Re-attach the grammar now that it's ready — by the
                    // slot's detected filetype, so a content-detected
                    // extensionless buffer keeps the grammar the path alone
                    // cannot resolve.
                    if let Some(idx) = self.slots.iter().position(|s| s.buffer_id == id) {
                        self.set_language_for_slot(idx);
                    }
                }
                LoadEventKind::Failed { id, name, error } => {
                    tracing::debug!("grammar load failed: {name} (buffer {id}): {error}");
                    self.bus.error(format!("grammar {name}: {error}"));
                }
            });
        }
        true
    }

    /// Run `render_viewport` for the active buffer and install the result.
    /// Clears the slot's spans when no grammar is attached or it is still loading.
    pub(crate) fn recompute_and_install(&mut self) {
        if !self.syntax_enabled || !self.active().features.syntax {
            return;
        }
        let buffer_id = self.active().buffer_id;
        let (top, height) = self.shown_rows();

        let active_idx = self.focused_slot_idx();
        self.sync_highlight_options();
        let buf = self.slots[active_idx].buffer();

        let effective_height = height_past_folds(buf, top, height);

        let out = self
            .syntax
            .render_viewport(buffer_id, buf, top, effective_height);

        self.install_rendered(active_idx, out);

        self.refresh_git_signs();
        self.refresh_blame();

        self.apply_auto_folds(active_idx, buffer_id);
    }

    /// `(top, height)` of the rows that the windows showing the focused slot
    /// cover between them.
    fn shown_rows(&self) -> (usize, usize) {
        // Compute union viewport across all windows showing the same slot.
        let focused_slot = self.focused_slot_idx();
        let (focused_top, focused_height) = {
            let vp = self.active_editor().host().viewport();
            (vp.top_row, vp.height as usize)
        };
        let mut union_top = focused_top;
        let mut union_bot = focused_top + focused_height;
        // Each window's scroll comes from its own editor (#151 Phase D);
        // collect (win_id, rect) first to avoid borrowing self twice.
        let wins: Vec<(crate::app::window::WindowId, crate::app::window::LayoutRect)> = self
            .windows
            .iter()
            .enumerate()
            .filter_map(|(i, w)| {
                let w = w.as_ref()?;
                if w.slot == focused_slot {
                    w.last_rect.map(|r| (i, r))
                } else {
                    None
                }
            })
            .collect();
        for (wid, rect) in wins {
            let top = self.window_scroll(wid).0;
            union_top = union_top.min(top);
            union_bot = union_bot.max(top + rect.h as usize);
        }
        (union_top, union_bot - union_top)
    }

    fn sync_highlight_options(&mut self) {
        // Push colorizer option state from the active editor's settings before
        // rendering — Options own the source of truth, SyntaxLayer mirrors so
        // walk_rows can gate without a re-borrow into the editor.
        let (clz, clz_ft, rb) = {
            let s = self.active_editor().settings();
            (
                s.colorizer,
                s.colorizer_filetypes.clone(),
                s.rainbow_brackets,
            )
        };
        self.syntax.set_colorizer(clz, clz_ft);
        self.syntax.set_rainbow_brackets(rb);
    }

    /// Put the spans and the tree-sitter gutter signs of a render on slot
    /// `active_idx`, or clear its spans where there was none.
    fn install_rendered(&mut self, active_idx: usize, out: Option<RenderOutput>) {
        // When a language server owns this buffer's diagnostics, drop the
        // tree-sitter parse-error gutter signs: one syntax error makes TS
        // error-recovery flag a cascade of downstream lines, which conflicts
        // with the server's precise per-line diagnostics. Keep TS signs only
        // as a fallback for buffers with no LSP attached.
        let suppress_ts_diag_signs = self.slot_has_lsp(active_idx);

        if let Some(out) = out {
            let start = out.key.1;
            let end = start + out.spans.len();
            self.patch_syntax_spans_for_slot(active_idx, start..end, &out.spans);
            self.slots[active_idx].diag_signs = if suppress_ts_diag_signs {
                Vec::new()
            } else {
                out.signs
            };
        } else {
            // No spans available (no language or grammar still loading).
            // Clear stale spans and let the renderer draw plain text.
            self.install_syntax_spans_for_slot(active_idx, &[]);
        }
    }

    fn apply_auto_folds(&mut self, active_idx: usize, buffer_id: BufferId) {
        // --- Auto-folds (foldmethod=expr / marker) ---
        // After render_viewport triggers a reparse, extract fold ranges and
        // apply them to the buffer. Runs only when dirty_gen or `'foldmethod'`
        // differs from the last fold pass — never per-frame.
        let (fdm, fen, fls) = {
            // Settings are per-window (#151 Phase D): read the focused window's
            // editor, where `:set foldmethod=…` lands.
            let s = self.active_editor().settings();
            (s.foldmethod, s.foldenable, s.foldlevelstart)
        };
        let dg = self.slots[active_idx].buffer().dirty_gen();
        let last_fold = self.slots[active_idx].last_fold_applied;
        let fold_key = (dg, fdm);

        if fen && last_fold != Some(fold_key) {
            use hjkl_engine::types::FoldMethod;
            match fdm {
                FoldMethod::Expr => {
                    // Extract fold ranges from the (now fresh) tree.
                    // `extract_fold_ranges` returns `None` when the grammar is
                    // not yet ready (still loading or unknown extension). In
                    // that case we must NOT record the fold memo as processed —
                    // the next recompute after the grammar finishes loading will
                    // see `last_fold_applied != Some((dg, fdm))` and re-run
                    // against the now-ready tree.
                    let ranges_opt = {
                        let buf = self.slots[active_idx].buffer();
                        self.syntax.extract_fold_ranges(buffer_id, buf)
                    };
                    if let Some(ranges) = ranges_opt {
                        // set_auto_folds preserves open/closed state for
                        // folds at the same start_row; a NEW fold starts
                        // closed when its nesting level exceeds `fls`
                        // (vim's `foldlevelstart` rule — it derives the
                        // levels from the ranges' containment); manual folds
                        // are never touched. Called even when `ranges` is
                        // EMPTY: deleting the last foldable construct in a
                        // file has to remove its fold, and skipping the call
                        // left the stale one behind.
                        self.slots[active_idx]
                            .buffer_mut()
                            .set_auto_folds(&ranges, fls);
                        // Grammar was ready and extraction ran (even if no
                        // folds found). Mark this generation+method as processed.
                        self.slots[active_idx].last_fold_applied = Some(fold_key);
                    }
                    // If ranges_opt is None (grammar not ready),
                    // last_fold_applied stays at the old value — retried on
                    // the next recompute_and_install when the load completes.
                }
                FoldMethod::Marker => {
                    // Marker folds are grammar-independent: a pure text scan over
                    // the rope. They work on any file, so there is no "not ready"
                    // state — always record dirty_gen. We recognize TWO marker
                    // pairs: the configured `:set foldmarker=open,close` (default
                    // vim `{{{` / `}}}`, used when unset or malformed) AND the
                    // universal `#region` / `#endregion` convention.
                    let fmr = self.active_editor().settings().foldmarker.clone();
                    let (open, close) = match fmr.split_once(',') {
                        Some((o, c)) if !o.is_empty() && !c.is_empty() => {
                            (o.to_string(), c.to_string())
                        }
                        _ => (
                            hjkl_bonsai::DEFAULT_FOLD_MARKER_OPEN.to_string(),
                            hjkl_bonsai::DEFAULT_FOLD_MARKER_CLOSE.to_string(),
                        ),
                    };
                    // Always call set_auto_folds (even with an empty range list)
                    // so that removing the last marker also removes its fold.
                    let ranges = {
                        let buf = self.slots[active_idx].buffer();
                        hjkl_bonsai::extract_marker_fold_ranges_rope_multi(
                            &buf.rope(),
                            &[
                                (open.as_str(), close.as_str()),
                                (
                                    hjkl_bonsai::DEFAULT_REGION_MARKER_OPEN,
                                    hjkl_bonsai::DEFAULT_REGION_MARKER_CLOSE,
                                ),
                            ],
                        )
                    };
                    self.slots[active_idx]
                        .buffer_mut()
                        .set_auto_folds(&ranges, fls);
                    self.slots[active_idx].last_fold_applied = Some(fold_key);
                }
                FoldMethod::Manual => {
                    // Drop folds the auto engine created under a previous
                    // foldmethod — vim recomputes folds when foldmethod
                    // changes, and `manual` starts from none. Manual (`zf`)
                    // folds are kept: they are exactly what this mode owns.
                    self.slots[active_idx].buffer_mut().set_auto_folds(&[], fls);
                    self.slots[active_idx].last_fold_applied = Some(fold_key);
                }
            }
        }
    }

    /// `:syntax on` / `:syntax off` — toggle bonsai highlighting app-wide.
    pub(crate) fn set_syntax_enabled(&mut self, enabled: bool) {
        if self.syntax_enabled == enabled {
            return;
        }
        self.syntax_enabled = enabled;
        if !enabled {
            for slot in &mut self.slots {
                slot.diag_signs.clear();
            }
            // styled_spans live on the window editors, not the slot (#151
            // Stage 2b) — clear those.
            for ed in self.window_editors.values_mut() {
                ed.install_ratatui_syntax_spans(&[]);
            }
        } else {
            for i in 0..self.slots.len() {
                self.set_language_for_slot(i);
            }
            self.recompute_and_install();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run the auto-fold pass and report `(start_row, end_row, closed)`.
    fn folds_after(app: &mut App) -> Vec<(usize, usize, bool)> {
        app.recompute_and_install();
        app.active_editor()
            .buffer()
            .folds()
            .iter()
            .map(|f| (f.start_row, f.end_row, f.closed))
            .collect()
    }

    /// The auto-fold pass must apply `foldlevelstart` as a LEVEL, not as a
    /// "closed / open" boolean: it used to compute `default_closed = fls == 0`
    /// and hand that one flag to `set_auto_folds`, so `foldlevelstart=1` — the
    /// value that in vim opens the top level and closes what is nested inside
    /// it — opened everything.
    ///
    /// Grammar-free on purpose: `foldmethod=marker` reaches the same
    /// `set_auto_folds` call with nested ranges and needs no tree-sitter
    /// parser, so this runs in the normal lane.
    #[test]
    fn auto_fold_pass_applies_foldlevelstart_as_a_level() {
        use hjkl_engine::BufferEdit;
        // outer marker fold 0..4 (level 1) wrapping an inner one 1..3 (level 2).
        const SRC: &str = "outer {{{\ninner {{{\nbody\nend }}}\nend }}}\ntail";

        let mut app = App::new(None, false, None, None).unwrap();
        BufferEdit::replace_all(app.active_editor_mut().buffer_mut(), SRC);
        app.dispatch_ex("set foldmethod=marker foldlevelstart=0");
        assert_eq!(
            folds_after(&mut app),
            vec![(0, 4, true), (1, 3, true)],
            "foldlevelstart=0 must close both levels"
        );

        let mut app = App::new(None, false, None, None).unwrap();
        BufferEdit::replace_all(app.active_editor_mut().buffer_mut(), SRC);
        app.dispatch_ex("set foldmethod=marker foldlevelstart=1");
        assert_eq!(
            folds_after(&mut app),
            vec![(0, 4, false), (1, 3, true)],
            "foldlevelstart=1 must open the outer marker fold and close the nested one"
        );

        let mut app = App::new(None, false, None, None).unwrap();
        BufferEdit::replace_all(app.active_editor_mut().buffer_mut(), SRC);
        app.dispatch_ex("set foldmethod=marker foldlevelstart=2");
        assert_eq!(
            folds_after(&mut app),
            vec![(0, 4, false), (1, 3, false)],
            "foldlevelstart=2 must open both levels"
        );
    }
}
