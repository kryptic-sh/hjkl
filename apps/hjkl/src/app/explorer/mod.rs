//! File-explorer as a real read-only buffer window (#55) — Neovim neo-tree/oil style.
//!
//! The tree **model** (`ExplorerTree`: root, expanded set, flat node list) is
//! kept from the previous implementation. `render_text` produces the buffer
//! text and a line→node map. Everything else (custom render, key handler,
//! focus flag, scroll, selection, mouse zone) is gone — the engine provides
//! those for free because the explorer is now a real left window in the layout
//! tree.

mod actions;
pub mod apply;
mod edit;
mod fs_steps;
mod git;
mod keys;
mod order;
mod pane;
mod paths;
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
}
