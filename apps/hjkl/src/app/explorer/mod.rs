//! File-explorer as a real read-only buffer window (#55) — Neovim neo-tree/oil style.
//!
//! The tree **model** (`ExplorerTree`: root, expanded set, flat node list) is
//! kept from the previous implementation. `render_text` produces the buffer
//! text and a line→node map. Everything else (custom render, key handler,
//! focus flag, scroll, selection, mouse zone) is gone — the engine provides
//! those for free because the explorer is now a real left window in the layout
//! tree.

pub mod apply;
mod edit;
mod fs_steps;
mod git;
mod pane;
pub mod reconcile;
mod render;
#[cfg(test)]
mod tests;
mod tree;

use std::path::Path;

pub use git::git_status_priority;
pub use pane::ExplorerPane;
pub use render::{
    ExplorerRenderCache,
    ExplorerRenderData,
};
pub use tree::{
    ExplorerNode,
    ExplorerTree,
};

// ── App methods ────────────────────────────────────────────────────────────────

impl super::App {
    /// Current slot index of the ACTIVE TAB's explorer scratch buffer.
    ///
    /// Derived from the pane's window rather than by scanning slots for
    /// [`BufKind::Explorer`](super::BufKind::Explorer): explorers are per-tab
    /// (#63 Phase 3), so two tabs with the explorer open mean two explorer
    /// slots and a scan would pick whichever comes first — silently rewriting
    /// the other tab's tree. `BufKind` answers "is this slot an explorer?",
    /// never "*which* explorer"; that question only the owning pane's window
    /// can answer. The window's `slot` field stays right across the slot
    /// re-indexing that `:bd`/`:bn` cause.
    fn explorer_slot_idx(&self) -> Option<usize> {
        let win_id = self.tabs[self.active_tab].explorer.as_ref()?.win_id;
        self.windows.get(win_id)?.as_ref().map(|w| w.slot)
    }

    /// Enter/l/o on the explorer: toggle dir or open file.
    pub(crate) fn explorer_activate(&mut self) {
        // Determine the cursor row in the explorer window (its own editor).
        let cursor_row = {
            let wid = self.tabs[self.active_tab].explorer.as_ref().unwrap().win_id;
            self.window_cursor(wid).0
        };

        // Get the node at cursor.
        let node = self.tabs[self.active_tab]
            .explorer
            .as_ref()
            .and_then(|ep| ep.tree.nodes.get(cursor_row))
            .cloned();

        let Some(node) = node else { return };

        if node.is_dir {
            // Lazy expand/collapse: flip the dir's `expanded` state and rebuild.
            // Expanding reads that dir's one level from disk (instant); collapsing
            // drops its subtree from `nodes`. `explorer_rebuild_buffer` re-renders
            // and keeps the cursor on this dir's path.
            let path = node.path;
            if let Some(ref mut ep) = self.tabs[self.active_tab].explorer {
                let now = ep.tree.is_expanded(&path);
                ep.tree.set_expanded(&path, !now);
                ep.tree.rebuild();
            }
            self.explorer_rebuild_buffer();
        } else {
            // File: open in a regular editor window (prefers the last one
            // the user focused — see `editor_target_window`).
            self.focus_editor_window_for_open();
            let s = Self::explorer_open_path(&node.path);
            // Suppress the `"file" NL` open toast — opening from the tree is an
            // explicit action and the buffer visibly changes.
            self.suppress_open_notice = true;
            self.do_edit(&s, false);
            self.suppress_open_notice = false;
        }
    }

    // NOTE: window targeting for opens lives on `App` now —
    // `editor_target_window` / `focus_editor_window_for_open` (focus.rs)
    // replaced the old `nearest_non_explorer_window`, adding last-focused
    // preference and cmdline-window exclusion.

    // ── Cursor-node helpers ───────────────────────────────────────────────────

    /// Return the node currently under the explorer cursor.
    fn explorer_cursor_node(&self) -> Option<ExplorerNode> {
        let ep = self.tabs[self.active_tab].explorer.as_ref()?;
        let row = self.window_cursor(ep.win_id).0;
        ep.tree.nodes.get(row).cloned()
    }

    /// Path string for an open action (`:edit`/`:split`/… or the direct open
    /// helpers). Relative to the cwd when the file is under it (so buffer
    /// names match normally-opened files instead of showing absolute paths in
    /// the picker / buffer line), else absolute.
    fn explorer_open_path(path: &Path) -> String {
        if let Ok(cwd) = std::env::current_dir()
            && let Ok(rel) = path.strip_prefix(&cwd)
        {
            return rel.to_string_lossy().into_owned();
        }
        path.to_string_lossy().into_owned()
    }

    // ── Refresh / hidden / root ───────────────────────────────────────────────

    /// Toggle dotfile visibility and rebuild.
    pub(crate) fn explorer_toggle_hidden(&mut self) {
        if let Some(ref mut ep) = self.tabs[self.active_tab].explorer {
            ep.tree.toggle_hidden();
        }
        self.explorer_rebuild_buffer();
    }

    /// Toggle git-ignore honoring (show/hide ignored entries) and rebuild.
    pub(crate) fn explorer_toggle_gitignore(&mut self) {
        if let Some(ref mut ep) = self.tabs[self.active_tab].explorer {
            ep.tree.toggle_gitignore();
        }
        self.explorer_rebuild_buffer();
    }

    /// Move the tree root up to its parent directory.
    pub(crate) fn explorer_root_up(&mut self) {
        let parent = self.tabs[self.active_tab]
            .explorer
            .as_ref()
            .and_then(|ep| ep.tree.root.parent().map(|p| p.to_path_buf()));
        if let Some(parent) = parent {
            if let Some(ref mut ep) = self.tabs[self.active_tab].explorer {
                ep.tree.set_root(parent);
            }
            self.explorer_rebuild_buffer();
        }
    }

    // ── Open modes ───────────────────────────────────────────────────────────

    /// Open the file under cursor in a horizontal split.
    pub(crate) fn explorer_open_split(&mut self) {
        let node = match self.explorer_cursor_node() {
            Some(n) if !n.is_dir => n,
            _ => return,
        };
        self.focus_editor_window_for_open();
        let s = Self::explorer_open_path(&node.path);
        self.do_split(&s);
    }

    /// Open the file under cursor in a vertical split.
    pub(crate) fn explorer_open_vsplit(&mut self) {
        let node = match self.explorer_cursor_node() {
            Some(n) if !n.is_dir => n,
            _ => return,
        };
        self.focus_editor_window_for_open();
        let s = Self::explorer_open_path(&node.path);
        self.do_vsplit(&s);
    }

    /// Open the file under cursor in a new tab.
    pub(crate) fn explorer_open_tab(&mut self) {
        let node = match self.explorer_cursor_node() {
            Some(n) if !n.is_dir => n,
            _ => return,
        };
        let s = Self::explorer_open_path(&node.path);
        self.do_tabnew(&s);
    }

    /// Route an explorer [`AppAction`](crate::keymap_actions::AppAction) to the
    /// corresponding `explorer_*` method. Called from `dispatch_action` when the
    /// match arm groups all `Explorer*` variants together.
    pub(crate) fn dispatch_explorer_action(&mut self, action: crate::keymap_actions::AppAction) {
        use crate::keymap_actions::AppAction;
        match action {
            AppAction::ExplorerActivate => self.explorer_activate(),
            AppAction::ExplorerOpenSplit => self.explorer_open_split(),
            AppAction::ExplorerOpenVsplit => self.explorer_open_vsplit(),
            AppAction::ExplorerOpenTab => self.explorer_open_tab(),
            AppAction::ExplorerRootUp => self.explorer_root_up(),
            AppAction::ExplorerToggleHidden => self.explorer_toggle_hidden(),
            AppAction::ExplorerToggleGitignore => self.explorer_toggle_gitignore(),
            AppAction::ExplorerGitStageToggle => self.explorer_git_stage_toggle(),
            AppAction::ExplorerGitDiscard => self.explorer_git_discard(),
            AppAction::ExplorerGitCommit => self.explorer_git_commit(),
            _ => {}
        }
    }
}
