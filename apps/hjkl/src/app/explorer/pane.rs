//! The explorer pane: its window, from opening to revealing a file in it.

use hjkl_engine::Host;
use std::path::PathBuf;

use super::ExplorerTree;
use crate::app::App;

// ── App-level explorer state ───────────────────────────────────────────────────

/// Tracks the open explorer window + slot so `toggle_explorer` can close it.
#[derive(Debug, Clone)]
pub struct ExplorerPane {
    /// WindowId of the explorer window in the active tab's layout.
    pub win_id: crate::app::window::WindowId,
    /// The tree model.
    pub tree: ExplorerTree,
    /// The `dirty_gen` of the explorer buffer at the last successful reconcile.
    /// Prevents re-running the diff on an unchanged buffer.
    pub last_reconcile_gen: u64,
    /// The last-reconciled buffer state: `(id, absolute_path, is_dir)` per
    /// line, index 0 = root. This is the baseline for `reconcile()`.
    /// Kept in sync with every reconcile cycle and every
    /// `explorer_rebuild_buffer` call so the diff always starts from the
    /// correct "last-known-good" state. The `id` is the one the row was
    /// rendered with.
    pub baseline: Vec<(u64, PathBuf, bool)>,
    /// Undo stack: each entry is one reconcile transaction
    /// (`Vec<AppliedOp>`) that can be reverted by [`App::explorer_undo`].
    pub undo_stack: Vec<Vec<super::apply::AppliedOp>>,
    /// Redo stack: each entry is the redo journal produced by
    /// [`super::apply::revert_ops`], ready to be re-applied by
    /// [`App::explorer_redo`].
    pub redo_stack: Vec<Vec<super::apply::AppliedOp>>,
    /// Where `dd` moves entries. Always [`hjkl_app::trash::TrashRoot::Xdg`] in
    /// production — the injectable variant exists so a test can point the trash
    /// at its own `TempDir` instead of overriding `XDG_CACHE_HOME`.
    ///
    /// That override is what made the `dd`/`u`/`<C-r>` tests flaky: the
    /// environment is process-global, so while one of them held the override,
    /// any *other* test thread constructing an `App` resolved
    /// `$XDG_CACHE_HOME/hjkl/swap` — creating an `hjkl/` directory inside the
    /// overriding test's own explorer root. A stray directory sorts above the
    /// file the test meant to delete, so `j` then `dd` targeted `hjkl/` and the
    /// victim survived ("dd must trash"). An explicit root has no such reach.
    pub trash_root: hjkl_app::trash::TrashRoot,
}

// ── App methods ────────────────────────────────────────────────────────────────

impl App {
    /// `true` when the focused window's slot is the explorer buffer.
    pub(crate) fn explorer_buf_focused(&self) -> bool {
        let fw = self.focused_window();
        self.windows
            .get(fw)
            .and_then(|w| w.as_ref())
            .is_some_and(|w| self.slots.get(w.slot).is_some_and(|s| s.is_explorer()))
    }

    /// `<leader>e` toggle: closed → open + focus; open → close.
    ///
    /// Session-only: this does NOT write `explorer.open` back to the user's
    /// config. That key is the STARTUP preference, owned by the user through
    /// `:set explorer.open=…` (see `dock::App::set_explorer_open`) and read
    /// once by `dock::App::restore_dock_state_from_config`. Toggling the dock
    /// during a session is not a statement about how the next one should start,
    /// and writing it on every toggle meant the last toggle before quitting
    /// silently rewrote a preference the user had set deliberately.
    pub(crate) fn toggle_explorer(&mut self) {
        if self.tabs[self.active_tab].explorer.is_some() {
            self.close_explorer();
        } else {
            self.open_explorer();
        }
    }

    /// Open the explorer window as the left dock (#63 Phase A — outside
    /// every tab's `LayoutTree`, visible on every tab).
    fn open_explorer(&mut self) {
        use hjkl_buffer::View;
        use hjkl_engine::{
            BufferEdit,
            Settings,
        };

        // Capture the file the user was editing so we can reveal it.
        let active_file = self.active().filename.clone();

        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let mut tree = ExplorerTree::new(cwd);

        // Reveal the active file's path before rendering, so the initial cursor
        // lands on it and its ancestor dirs are expanded. `reveal` is robust to
        // relative-vs-absolute path forms (it canonicalizes), and returns `None`
        // when the file isn't under the root — so no `starts_with` pre-gate (that
        // wrongly rejected files opened with a relative path, since cwd is
        // absolute).
        let reveal_row: Option<usize> = active_file.as_deref().and_then(|p| tree.reveal(p));

        let text = tree.render_text();
        // Compute initial folds from the `expanded` set (only root is open).
        let initial_folds = tree.compute_folds();
        // Nodes are rebuilt by new() above; no extra rebuild needed.

        let buffer_id = self.next_buffer_id;
        self.next_buffer_id += 1;

        // No editor built here (#151 Stage 2b — see `build_slot`'s doc): the
        // register/marks/search/change-bank Arcs and the viewport are wired
        // onto the window editor by `reconcile_window_editors` below, and
        // the reveal cursor is applied to the real window editor afterward
        // via `set_explorer_window_cursor`.
        let mut view = View::new();
        if !text.is_empty() {
            BufferEdit::replace_all(&mut view, &text);
        }
        // Apply initial folds so collapsed dirs hide their subtrees on open.
        view.set_folds(&initial_folds);
        // Settings for the explorer: no line numbers, no sign column, cursorline on.
        let settings = Settings {
            filetype: "explorer".to_string(),
            number: false,
            relativenumber: false,
            signcolumn: hjkl_engine::types::SignColumnMode::No,
            cursorline: true,
            foldcolumn: 0,
            // A line is one file name: wrapped, `:w` would see two.
            auto_wrap: false,
            ..Settings::default()
        };

        let slot = crate::app::BufferSlot {
            kind: crate::app::BufKind::Explorer,
            features: crate::app::BufferFeatures {
                syntax: false,
                lsp: false,
                hover: false,
                end_of_buffer: false,
            },
            ..crate::app::BufferSlot::new(buffer_id, view, settings)
        };
        self.slots.push(slot);
        let slot_idx = self.slots.len() - 1;

        // Save the outgoing window's cursor/scroll before changing focus.
        self.sync_viewport_from_editor();

        // Install as the ACTIVE TAB's left dock — an ordinary leaf of that
        // tab's `LayoutTree`, woven in as the full-height leftmost column.
        // Its width comes from config (as the split's `Fixed` allocation),
        // not a ratio, so it survives every resize unchanged.
        let new_win_id = self.install_left_dock(slot_idx, crate::app::dock::DockKind::Explorer);

        // Focus the new explorer window.
        self.set_focused_window(new_win_id);
        self.reconcile_window_editors();
        self.sync_viewport_to_editor();

        // Build the initial baseline from the freshly-built tree nodes.
        let initial_baseline = tree.baseline();

        // Record the dirty_gen AFTER set_content so the first reconcile check
        // starts from the correct generation and doesn't fire immediately.
        let initial_gen = self.slots[slot_idx].buffer().dirty_gen();

        self.tabs[self.active_tab].explorer = Some(ExplorerPane {
            win_id: new_win_id,
            tree,
            last_reconcile_gen: initial_gen,
            baseline: initial_baseline,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            trash_root: hjkl_app::trash::TrashRoot::Xdg,
        });

        // Overlay any already-dirty open buffers onto the freshly-built tree
        // so an edited buffer is immediately colored without waiting for the
        // next git-sign poll cycle.
        self.refresh_explorer_git();

        // Apply the reveal cursor position if we found the active file.
        if let Some(row) = reveal_row {
            self.set_explorer_window_cursor(row, 0, None);
        }
    }

    /// Close the active tab's explorer dock and remove its slot. Unweaving the
    /// leaf (and collapsing its fixed split onto the main area) is
    /// `teardown_left_dock`'s job; this drops the pane state that goes with it
    /// and moves focus onto a regular window.
    fn close_explorer(&mut self) {
        if self.tabs[self.active_tab].explorer.take().is_none() {
            return;
        }
        self.teardown_left_dock();
        let target = self
            .editor_target_window()
            .or_else(|| self.layout().leaves().into_iter().next())
            .unwrap_or_else(|| self.focused_window());
        self.set_focused_window(target);
        self.sync_viewport_to_editor();
    }

    /// Copy the explorer buffer's CURRENT fold state into its per-window
    /// `window_folds` snapshot.
    ///
    /// Window-level folds (the multi-split feature) render an UNFOCUSED window
    /// from `app.window_folds[win]`, NOT from the live buffer — but the explorer
    /// mutates its buffer folds directly (`toggle_fold_at`, `reveal_row`,
    /// `set_folds`) while it is usually unfocused. Without this the snapshot
    /// goes stale: `BufferView` keeps drawing the old fold layout while the
    /// glyph/color overlay (which reads the live buffer) paints the new one, so
    /// the two desync and the tree renders garbled. Call after every explorer
    /// fold mutation.
    pub(crate) fn sync_explorer_window_folds(&mut self) {
        let Some(win_id) = self.tabs[self.active_tab]
            .explorer
            .as_ref()
            .map(|ep| ep.win_id)
        else {
            return;
        };
        let Some(slot_idx) = self.explorer_slot_idx() else {
            return;
        };
        let folds = self.slots[slot_idx].buffer().folds();
        self.window_folds.insert(win_id, folds);
    }

    /// Set the explorer window editor's cursor (and optionally scroll top)
    /// directly (#151 Phase D, B' step 2). The per-window editor is the single
    /// source of truth — callers pass the target row/col instead of staging it
    /// in the now-removed `layout::Window` cursor mirror. `top = None` leaves
    /// the current scroll.
    ///
    /// Falls back to setting the slot's own `View` cursor (#151 Stage 2b — no
    /// slot bridge editor anymore) when no window editor exists yet — e.g. a
    /// unit test driving the explorer without a reconcile tick. That cursor
    /// becomes the initial cursor the next `make_view_editor` call picks up
    /// for this slot. `top` is dropped in that fallback (no viewport to set):
    /// the only caller passing `Some` already reads a live window editor's
    /// viewport to compute it, so it can never hit this branch.
    pub(crate) fn set_explorer_window_cursor(
        &mut self,
        row: usize,
        col: usize,
        top: Option<usize>,
    ) {
        let Some(win_id) = self.tabs[self.active_tab]
            .explorer
            .as_ref()
            .map(|e| e.win_id)
        else {
            return;
        };
        let Some(slot_idx) = self.explorer_slot_idx() else {
            return;
        };
        match self.window_editors.get_mut(&win_id) {
            Some(editor) => {
                editor.jump_cursor(row, col);
                if let Some(t) = top {
                    editor.host_mut().viewport_mut().top_row = t;
                }
            }
            None => {
                let clamped = self.slots[slot_idx]
                    .buffer()
                    .clamp_position(hjkl_buffer::Position::new(row, col));
                self.slots[slot_idx].buffer_mut().set_cursor(clamped);
            }
        }
    }

    /// "Follow" the active buffer in the explorer: when the explorer is open,
    /// reveal the active buffer's file (expand its ancestors) and move the
    /// explorer's selection to it — so the buffer you're editing is the
    /// highlighted row in the tree. Does NOT change window focus. No-op for
    /// scratch buffers or files outside the tree root.
    pub(crate) fn explorer_reveal_active(&mut self) {
        if self.tabs[self.active_tab].explorer.is_none() {
            return;
        }
        let Some(fname) = self.active().filename.clone() else {
            return;
        };
        // Tree nodes are absolute (root = cwd); the active filename may be cwd-
        // relative. Resolve to absolute before matching.
        let abs = if fname.is_absolute() {
            fname
        } else {
            std::env::current_dir()
                .map(|c| c.join(&fname))
                .unwrap_or(fname)
        };

        let Some(slot_idx) = self.explorer_slot_idx() else {
            return;
        };

        // Locate the target row, syncing ancestor `expanded` state. `reveal`
        // rebuilds the tree from disk ONLY when the node is missing (e.g. a
        // freshly-created file), which changes the node count.
        let (win_id, row, structural) = {
            let Some(ep) = self.tabs[self.active_tab].explorer.as_mut() else {
                return;
            };
            if !abs.starts_with(&ep.tree.root) {
                return; // file isn't under the explorer's root
            }
            let before = ep.tree.nodes.len();
            let row = ep.tree.reveal(&abs);
            let structural = ep.tree.nodes.len() != before;
            (ep.win_id, row, structural)
        };

        if structural {
            // The node list changed (new file appeared): rebuild the buffer so
            // it matches, applying folds from the now-updated `expanded` set
            // (ancestors opened by `reveal`). Only paid on the rare new-file
            // path — NOT on every buffer switch.
            self.explorer_rebuild_buffer();
            self.recompute_explorer_git_base();
        }

        let Some(row) = row else {
            return;
        };

        if !structural {
            // Common case: open ONLY the folds enclosing the target row in the
            // buffer, leaving every other dir's fold state intact. This avoids
            // the full `set_content` + fold-recompute reset that collapsed
            // search-revealed dirs, hid the target row (cursorline landed on
            // the wrong line), and reshuffled the scroll position.
            self.slots[slot_idx].buffer_mut().reveal_row(row);
            self.sync_explorer_window_folds();
        }

        // Move the explorer selection to the revealed row and scroll it into
        // view ONLY if it isn't already visible. The check must be FOLD-AWARE:
        // collapsed dirs above the cursor make the raw row index much larger
        // than its on-screen position, so a naive `row >= top + height` compare
        // wrongly scrolled the pane every time a (clearly visible) file was
        // clicked. Walk visible rows from `top_row` instead.
        let cur_top = self.window_scroll(win_id).0;
        let height = self
            .windows
            .get(win_id)
            .and_then(|w| w.as_ref())
            .and_then(|w| w.last_rect)
            .map_or(0, |rc| rc.h as usize);
        let new_top = if height == 0 {
            cur_top
        } else if row < cur_top {
            row
        } else {
            // Is `row` among the `height` visible rows starting at `cur_top`?
            let buf = self.slots[slot_idx].buffer();
            let mut r = cur_top;
            let mut visible = false;
            for _ in 0..height {
                if r == row {
                    visible = true;
                    break;
                }
                match buf.next_visible_row(r) {
                    Some(n) => r = n,
                    None => break,
                }
            }
            if visible {
                cur_top
            } else {
                // Off the bottom: make `row` the last visible line by walking
                // back `height - 1` visible rows from it.
                let mut t = row;
                for _ in 0..height.saturating_sub(1) {
                    match buf.prev_visible_row(t) {
                        Some(p) => t = p,
                        None => break,
                    }
                }
                t
            }
        };
        // Set the explorer window editor cursor + scroll directly (#151 Phase D).
        self.set_explorer_window_cursor(row, 0, Some(new_top));
    }
}
