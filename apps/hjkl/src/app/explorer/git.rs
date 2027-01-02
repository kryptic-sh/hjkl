//! Git in the explorer: status rollup, staging, discarding and committing.

use super::ExplorerNode;
use crate::app::App;

// ── Git status rollup ─────────────────────────────────────────────────────────

/// Precedence order for directory rollup: higher index = higher priority.
pub fn git_status_priority(s: hjkl_app::git::ExplorerGit) -> u8 {
    use hjkl_app::git::ExplorerGit::*;
    match s {
        Deleted => 1,
        Untracked => 2,
        Staged => 3,
        Modified => 4,
    }
}

/// Roll up git status from descendant files onto ancestor directory nodes.
///
/// After `push_children` has populated the flat DFS-ordered list, this pass
/// sets each dir node's `git` to the highest-priority status among its
/// descendants. Relies on DFS order: every node at index `i+1..` whose depth
/// is greater than `nodes[i].depth` belongs to the subtree of `nodes[i]`.
pub(super) fn roll_up_dir_status(nodes: &mut [ExplorerNode]) {
    for i in 0..nodes.len() {
        if !nodes[i].is_dir {
            continue;
        }
        let dir_depth = nodes[i].depth;
        let mut best: Option<hjkl_app::git::ExplorerGit> = nodes[i].git;
        // Split the slice so we can read `tail[j]` while holding a mutable ref
        // to `head[i]` later. `tail` starts at i+1.
        let tail = &nodes[i + 1..];
        for desc in tail {
            if desc.depth <= dir_depth {
                break; // left the subtree
            }
            if let Some(s) = desc.git {
                best = Some(match best {
                    None => s,
                    Some(b) => {
                        if git_status_priority(s) > git_status_priority(b) {
                            s
                        } else {
                            b
                        }
                    }
                });
            }
        }
        nodes[i].git = best;
    }
}

impl App {
    // ── Git path operations ───────────────────────────────────────────────────

    /// `ga` — stage or unstage the node under the cursor.
    ///
    /// If the node's git status is [`ExplorerGit::Staged`] the path is
    /// unstaged; otherwise it is staged. After success the explorer git base is
    /// recomputed and the buffer is rebuilt so the gutter colours update
    /// immediately.
    pub(crate) fn explorer_git_stage_toggle(&mut self) {
        let Some(node) = self.explorer_cursor_node() else {
            return;
        };
        let Some(ep) = self.tabs[self.active_tab].explorer.as_ref() else {
            return;
        };
        if !ep.tree.repo_present {
            return;
        }
        let Some(root) = hjkl_app::git::repo_root(&node.path) else {
            return;
        };
        let result = if node.git == Some(hjkl_app::git::ExplorerGit::Staged) {
            hjkl_app::git::unstage_path(&root, &node.path)
        } else {
            hjkl_app::git::stage_path(&root, &node.path)
        };
        match result {
            Err(e) => {
                self.bus.error(format!("Git stage failed: {e}"));
            }
            Ok(()) => {
                self.recompute_explorer_git_base();
                self.explorer_rebuild_buffer();
                self.refresh_git_signs_force();
            }
        }
    }

    /// `gr` — open a confirm overlay to discard worktree changes for the node
    /// under the cursor.
    ///
    /// Only opens the confirm when the node has tracked worktree changes
    /// (Modified or Deleted). Untracked files are skipped — `git checkout`
    /// does not affect them and it would be a surprising no-op. The confirm
    /// prompt reads "Discard changes to <name>? (y/n)".
    pub(crate) fn explorer_git_discard(&mut self) {
        let Some(node) = self.explorer_cursor_node() else {
            return;
        };
        let Some(ep) = self.tabs[self.active_tab].explorer.as_ref() else {
            return;
        };
        if !ep.tree.repo_present {
            return;
        }
        // Only offer discard for paths that have tracked worktree changes.
        // Untracked → `git checkout` would fail / be a no-op; Staged → use `ga`
        // to unstage first. Directories with a rolled-up status (git == None)
        // also proceed — `git checkout -- <dir>` is recursive over tracked files.
        let allow = match node.git {
            Some(hjkl_app::git::ExplorerGit::Modified | hjkl_app::git::ExplorerGit::Deleted) => {
                true
            }
            None if node.is_dir => true,
            _ => false,
        };
        if !allow {
            return;
        }
        self.explorer_git_discard_confirm = Some(node.path);
    }

    /// Called when the user confirms a git-discard with `y`.
    pub(crate) fn explorer_commit_git_discard(&mut self) {
        let Some(path) = self.explorer_git_discard_confirm.take() else {
            return;
        };
        let Some(root) = hjkl_app::git::repo_root(&path) else {
            self.bus.error("Git discard failed: path not in a repo");
            return;
        };
        match hjkl_app::git::discard_path(&root, &path) {
            Ok(()) => {
                self.recompute_explorer_git_base();
                self.explorer_rebuild_buffer();
                self.refresh_git_signs_force();
            }
            Err(e) => {
                self.bus.error(format!("Git discard failed: {e}"));
            }
        }
    }

    /// `gc` — open COMMIT_EDITMSG in a split for committing staged changes.
    ///
    /// Resolves the explorer tree root as the git root. Opens the repo's
    /// `COMMIT_EDITMSG` file pre-filled with a comment template and
    /// `git status --short --branch`. On window close the commit hook in
    /// `close_focused_window` runs `git commit --cleanup=strip -F <msg_file>`.
    pub(crate) fn explorer_git_commit(&mut self) {
        // Resolve root from the explorer tree.
        let root = match self.tabs[self.active_tab].explorer.as_ref() {
            Some(ep) => {
                if !ep.tree.repo_present {
                    self.bus.warn("not a git repository");
                    return;
                }
                match hjkl_app::git::repo_root(&ep.tree.root) {
                    Some(r) => r,
                    None => {
                        self.bus.warn("not a git repository");
                        return;
                    }
                }
            }
            None => {
                self.bus.warn("not a git repository");
                return;
            }
        };

        let Some(msg_file) = hjkl_app::git::commit_edit_path(&root) else {
            self.bus.error("could not resolve COMMIT_EDITMSG path");
            return;
        };

        let template = hjkl_app::git::commit_template(&root);
        if let Err(e) = std::fs::write(&msg_file, &template) {
            self.bus
                .error(format!("could not write commit template: {e}"));
            return;
        }

        // Focus a regular editor window first (same as explorer_open_split).
        self.focus_editor_window_for_open();

        // Open the COMMIT_EDITMSG in a horizontal split.
        let s = Self::explorer_open_path(&msg_file);
        self.do_split(&s);

        // Find the newly focused slot (the split just opened) and attach ctx.
        let slot_idx = self.focused_slot_idx();
        self.slots[slot_idx].commit_ctx =
            Some(crate::app::buffer_slot::CommitCtx { root, msg_file });
    }

    /// Route a key when `explorer_git_discard_confirm` is active.
    pub(crate) fn handle_explorer_git_discard_confirm_key(&mut self, key: ttyr::event::KeyEvent) {
        use ttyr::event::KeyCode;
        match key.key {
            KeyCode::Char('y') | KeyCode::Char('Y') => {
                self.explorer_commit_git_discard();
            }
            KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => {
                self.explorer_git_discard_confirm = None;
            }
            _ => {} // consume but do nothing
        }
    }
}
