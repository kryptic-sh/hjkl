//! Refreshing git state: gutter signs, blame and the explorer's status.

use hjkl_app::git::{
    GitChange,
    GitChangeKind,
};
use hjkl_app::git_worker::{
    BlameJob,
    GitJob,
};
use hjkl_buffer_tui::Sign;
use ratatui::style::{
    Color,
    Style,
};

use super::App;

/// Convert a host-agnostic [`GitChange`] into a ratatui-flavored [`Sign`].
///
/// The glyph encodes the change *kind* (`+` add, `~` modify, `_` delete); the
/// colour encodes *staged state*. Unstaged changes keep the per-kind colours
/// (green / yellow / red). Staged changes (already in the index) render in
/// **blue** regardless of kind, so the gutter shows at a glance which changes
/// are staged vs not. Unstaged signs sit at a slightly higher priority so an
/// overlapping row reads as "still has unstaged work".
fn change_to_sign(c: GitChange) -> Sign {
    let ch = match c.kind {
        GitChangeKind::Add => '+',
        GitChangeKind::Modify => '~',
        GitChangeKind::Delete => '_',
    };
    let (style, priority) = if c.staged {
        (Style::default().fg(Color::Blue), 49)
    } else {
        let color = match c.kind {
            GitChangeKind::Add => Color::Green,
            GitChangeKind::Modify => Color::Yellow,
            GitChangeKind::Delete => Color::Red,
        };
        (Style::default().fg(color), 50)
    };
    Sign {
        row: c.row,
        ch,
        style,
        priority,
    }
}

impl App {
    /// Queue a git diff-sign refresh for the current buffer (throttled).
    pub(crate) fn refresh_git_signs(&mut self) {
        self.refresh_git_signs_inner(false);
    }

    /// Queue a git diff-sign refresh for the current buffer, bypassing
    /// the 250 ms throttle. Also recomputes the explorer's on-disk git base so
    /// save / stage / checkout sites all get fresh sidebar colors.
    pub(crate) fn refresh_git_signs_force(&mut self) {
        self.refresh_git_signs_inner(true);
        self.recompute_explorer_git_base();
    }

    pub(crate) fn refresh_git_signs_inner(&mut self, force: bool) {
        use std::time::{
            Duration,
            Instant,
        };
        const REFRESH_MIN_INTERVAL: Duration = Duration::from_millis(250);

        let Some(path) = self.slot_read_path(self.focused_slot_idx()) else {
            let slot = self.active_mut();
            slot.git_signs.clear();
            slot.last_git_dirty_gen = None;
            return;
        };

        // Lazily probe and cache whether the file's directory is inside a git
        // repo. This probe runs once per slot and is cached on `git_repo_present`.
        // When the result is `false`, skip all git logic (no libgit2 diff calls).
        if self.active().git_repo_present.is_none() {
            let present = hjkl_app::git::path_in_repo(&path);
            self.active_mut().git_repo_present = Some(present);
        }
        if self.active().git_repo_present == Some(false) {
            let slot = self.active_mut();
            slot.git_signs.clear();
            slot.last_git_dirty_gen = None;
            return; // gate: no-repo → skip all git work
        }

        let dg = self.active_editor().buffer().dirty_gen();
        if !force && self.active().last_git_dirty_gen == Some(dg) {
            return;
        }
        let now = Instant::now();
        if !force && now.duration_since(self.active().last_git_refresh_at) < REFRESH_MIN_INTERVAL {
            return;
        }

        // O(1) rope clone — Arc-clone of the root node. Worker thread
        // materializes the byte buffer; main thread pays nothing here.
        let rope = self.active_editor().buffer().rope();
        let buffer_id = self.active().buffer_id;
        self.active_mut().last_git_refresh_at = now;

        self.git_worker.submit(GitJob {
            buffer_id,
            path,
            rope,
            dirty_gen: dg,
        });
    }

    /// Drain completed git-sign results from the worker and install them.
    pub(crate) fn poll_git_signs(&mut self) -> bool {
        let mut redraw = false;
        while let Some(result) = self.git_worker.try_recv() {
            if let Some(slot) = self
                .slots
                .iter_mut()
                .find(|s| s.buffer_id == result.buffer_id)
                && slot
                    .last_git_dirty_gen
                    .is_none_or(|dg| dg <= result.dirty_gen)
            {
                slot.git_signs = result.changes.into_iter().map(change_to_sign).collect();
                slot.is_untracked = result.is_untracked;
                slot.last_git_dirty_gen = Some(result.dirty_gen);
                redraw = true;
            }
        }
        if redraw {
            self.refresh_explorer_git();
        }
        redraw
    }

    /// Overlay open dirty buffers' git state onto the cached disk base and
    /// re-tag the explorer tree. Cheap: no git syscalls. No-op when the
    /// explorer is closed or its root isn't in a git repo.
    ///
    /// The merged map starts from `git_base` (on-disk state), then upgrades
    /// any entry whose buffer is open and dirty (has git signs or is
    /// untracked). When a buffer's edits are undone so it matches HEAD,
    /// `git_signs` is empty → no overlay → the node falls back to
    /// `git_base` (clean). Returns `true` when the tree was re-tagged.
    pub(crate) fn refresh_explorer_git(&mut self) -> bool {
        let Some(pane) = self.tabs[self.active_tab].explorer.as_ref() else {
            return false;
        };
        if !pane.tree.repo_present {
            return false;
        }
        let mut map = pane.tree.git_base.clone();
        let root = pane.tree.root.clone();
        for (idx, slot) in self.slots.iter().enumerate() {
            let Some(fname) = self.slot_read_path(idx) else {
                continue;
            };
            // Overlay only reflects UNSAVED buffer state on top of the disk base.
            // Use `is_dirty` (buffer differs from the on-disk file), NOT
            // `git_signs` (buffer-vs-HEAD): after `git add` the file is saved
            // (not dirty) but still differs from HEAD, so keying on git_signs
            // would mask the freshly-staged status. The disk base already holds
            // the correct staged/modified/untracked for the saved-on-disk file.
            let cand = if slot.is_untracked {
                hjkl_app::git::ExplorerGit::Untracked
            } else if self.is_dirty(idx) {
                hjkl_app::git::ExplorerGit::Modified
            } else {
                continue;
            };
            if let Some(key) = hjkl_app::git::explorer_key_for(&fname, &root) {
                // Merge with precedence: keep the higher-priority status.
                let entry = map.entry(key).or_insert(cand);
                if crate::app::explorer::git_status_priority(cand)
                    > crate::app::explorer::git_status_priority(*entry)
                {
                    *entry = cand;
                }
            }
        }
        let pane = self.tabs[self.active_tab].explorer.as_mut().unwrap();
        pane.tree.retag_git(&map);
        true
    }

    /// Recompute the explorer's on-disk git status base via git, then
    /// re-apply the live overlay. Call when on-disk git state may have
    /// changed (save / stage / checkout). No-op when explorer is closed or
    /// root is not in a git repo.
    pub(crate) fn recompute_explorer_git_base(&mut self) -> bool {
        let Some(pane) = self.tabs[self.active_tab].explorer.as_ref() else {
            return false;
        };
        if !pane.tree.repo_present {
            return false;
        }
        let root = pane.tree.root.clone();
        let base = hjkl_app::git::explorer_status_map(&root);
        if let Some(pane) = self.tabs[self.active_tab].explorer.as_mut() {
            pane.tree.git_base = base;
        }
        self.refresh_explorer_git()
    }

    /// Queue a git blame refresh for the current buffer (throttled).
    ///
    /// No-op when neither `blame_inline` nor the BLAME view is on (and
    /// clears stale data in that case). `force = true` bypasses the dirty-gen
    /// dedup and the 250 ms throttle so the column populates immediately on
    /// toggle.
    pub(crate) fn refresh_blame(&mut self) {
        self.refresh_blame_inner(false);
    }

    /// Force-refresh blame, bypassing the throttle and dirty-gen dedup.
    /// Used by `toggle_blame_column` so data populates immediately on enable.
    pub(crate) fn refresh_blame_force(&mut self) {
        self.refresh_blame_inner(true);
    }

    fn refresh_blame_inner(&mut self, force: bool) {
        use std::time::{
            Duration,
            Instant,
        };
        const BLAME_MIN_INTERVAL: Duration = Duration::from_millis(250);

        // When neither inline nor blame-view is on, clear stale data and bail.
        let blame_inline = self.active_editor().settings().blame_inline;
        let blame_view = self.active_editor().is_blame();
        if !blame_inline && !blame_view {
            let slot = self.active_mut();
            slot.blame.clear();
            slot.last_blame_dirty_gen = None;
            return;
        }

        let Some(path) = self.slot_read_path(self.focused_slot_idx()) else {
            let slot = self.active_mut();
            slot.blame.clear();
            slot.last_blame_dirty_gen = None;
            return;
        };

        let dg = self.active_editor().buffer().dirty_gen();
        if !force && self.active().last_blame_dirty_gen == Some(dg) {
            return;
        }

        let now = Instant::now();
        if !force && now.duration_since(self.active().last_blame_refresh_at) < BLAME_MIN_INTERVAL {
            return;
        }

        let rope = self.active_editor().buffer().rope();
        let buffer_id = self.active().buffer_id;
        self.active_mut().last_blame_refresh_at = now;

        self.blame_worker.submit(BlameJob {
            buffer_id,
            path,
            rope,
            dirty_gen: dg,
        });
    }

    /// Drain completed blame results from the worker and install them.
    pub(crate) fn poll_blame(&mut self) -> bool {
        let mut redraw = false;
        while let Some(result) = self.blame_worker.try_recv() {
            if let Some(slot) = self
                .slots
                .iter_mut()
                .find(|s| s.buffer_id == result.buffer_id)
                && slot
                    .last_blame_dirty_gen
                    .is_none_or(|dg| dg <= result.dirty_gen)
            {
                slot.blame = result.blame;
                slot.last_blame_dirty_gen = Some(result.dirty_gen);
                redraw = true;
            }
        }
        redraw
    }
}
