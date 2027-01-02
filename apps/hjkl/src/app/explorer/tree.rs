//! The tree model: the explorer's rows and what is expanded.

use std::collections::{
    HashMap,
    HashSet,
};
use std::path::{
    Path,
    PathBuf,
};
use std::sync::atomic::{
    AtomicU64,
    Ordering,
};

use super::git::roll_up_dir_status;

/// One visible row in the flattened tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExplorerNode {
    pub path: PathBuf,
    /// Nesting depth: root is depth 0, its children depth 1, …
    pub depth: usize,
    pub is_dir: bool,
    /// True when this node is the last child of its parent (`└╴` vs `├╴`).
    pub is_last: bool,
    /// For each ancestor level above this node (excluding the root): whether
    /// that ancestor has a following sibling (draw a `│` in that column).
    /// Length `depth - 1` for `depth >= 1`; empty for the root.
    pub branches: Vec<bool>,
    /// Git status for this path (from the workdir status map). `None` when the
    /// path is clean or the explorer root is outside a git repo.
    pub git: Option<hjkl_app::git::ExplorerGit>,
}

/// The first row id of the next tree build. One counter for the process: a row
/// yanked or cut before a rebuild, in this explorer, in another tab's or in one
/// since closed, then carries an id no buffer has, and pasting it is a create.
static NEXT_ROW_ID: AtomicU64 = AtomicU64::new(1);

/// Pure tree model. Owned by `ExplorerPane` on `App`.
#[derive(Debug, Clone)]
pub struct ExplorerTree {
    /// Root of the tree (cwd when the explorer was opened).
    pub(crate) root: PathBuf,
    /// Directories whose fold is OPEN (absolute paths).
    /// The full tree is always in `nodes`; this set drives fold closed/open state.
    /// The root is always open by default.
    pub(super) expanded: HashSet<PathBuf>,
    /// Flattened depth-first list of ALL nodes (entire tree, regardless of
    /// expansion). Collapsed dirs are present but their subtrees are hidden via
    /// buffer folds. Indexed 1:1 with buffer lines after `render_text`.
    pub(crate) nodes: Vec<ExplorerNode>,
    /// When `false`, entries whose name starts with `.` are hidden. Defaults to
    /// `true` (dotfiles shown), which is [`hjkl_fs::project`]'s policy and so
    /// what the file picker lists and both grep paths search; `H` narrows the
    /// tree below that for the session. The `.git` dir is skipped regardless.
    pub(crate) show_hidden: bool,
    /// When `true` (default), the tree lists exactly what [`hjkl_fs::project`]
    /// calls the project — ignore-file rules honoured, ignored directories
    /// pruned rather than walked. `I` turns that off to reveal ignored entries,
    /// which is the one explorer view WIDER than the shared policy: those paths
    /// are deliberately not listed by the pickers or searched by `:grep`.
    pub(crate) respect_gitignore: bool,
    /// Last-known on-disk git status map (keyed by the same absolute paths as
    /// [`hjkl_app::git::explorer_status_map`] produces). Populated on each
    /// full rebuild; used by [`Self::retag_git`] for cheap live overlay.
    pub(crate) git_base: HashMap<PathBuf, hjkl_app::git::ExplorerGit>,
    /// Path → git status, re-derived from the nodes' `git` fields after every
    /// rebuild / retag (i.e. after directory rollups). The render overlay
    /// resolves per-row colors through this instead of rebuilding a map from
    /// `nodes` on every frame (P7: the tree's git state only changes on
    /// reconcile).
    pub(crate) git_map: HashMap<PathBuf, hjkl_app::git::ExplorerGit>,
    /// `true` when `root` is inside a git repository (cached from the last
    /// rebuild). Gates `retag_git` so no git syscalls occur per keystroke
    /// outside a repo.
    pub(crate) repo_present: bool,
    /// The id of `nodes[0]` in this build; the rest count up from it.
    first_id: u64,
}

impl ExplorerTree {
    /// Create a fresh tree rooted at `root`. The root starts expanded so its
    /// children are visible immediately. Dotfiles are shown by default;
    /// git-ignored entries are hidden by default.
    pub(crate) fn new(root: PathBuf) -> Self {
        let mut expanded = HashSet::new();
        expanded.insert(root.clone());
        let mut tree = Self {
            root,
            expanded,
            nodes: Vec::new(),
            first_id: 0,
            show_hidden: true,
            respect_gitignore: true,
            git_base: HashMap::new(),
            git_map: HashMap::new(),
            repo_present: false,
        };
        tree.rebuild();
        tree
    }

    /// Read one directory's children, sorted directories-first then by
    /// case-insensitive name.
    ///
    /// The default listing is [`hjkl_fs::project::list_dir`] — the same
    /// gitignore-and-dotfiles policy the file picker walks and both grep paths
    /// search, so a file visible here is a file those can find. The two
    /// explorer toggles are overrides ON that policy rather than a second
    /// implementation of it: `H` (`show_hidden = false`) additionally drops
    /// dotfiles, and `I` (`respect_gitignore = false`) additionally restores
    /// the ignored entries the shared walk pruned. `.git` stays out either way.
    fn read_children(&self, dir: &Path) -> Vec<(PathBuf, bool)> {
        let mut entries: Vec<(PathBuf, bool)> = if self.respect_gitignore {
            hjkl_fs::project::list_dir(dir)
        } else {
            // `I` — show ignored entries too. That is a wider set than any
            // configuration of the shared walk yields, so it is a plain
            // directory read with only the `.git` exclusion kept.
            match std::fs::read_dir(dir) {
                Ok(rd) => rd
                    .filter_map(|e| e.ok())
                    .filter(|e| e.file_name() != hjkl_fs::project::GIT_DIR)
                    .map(|e| {
                        let is_dir = e.file_type().is_ok_and(|t| t.is_dir());
                        (e.path(), is_dir)
                    })
                    .collect(),
                Err(_) => Vec::new(),
            }
        };
        if !self.show_hidden {
            entries.retain(|(p, _)| {
                !p.file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with('.'))
            });
        }
        entries.sort_by(|(a, a_dir), (b, b_dir)| {
            b_dir.cmp(a_dir).then_with(|| {
                let an = a.file_name().map(|n| n.to_string_lossy().to_lowercase());
                let bn = b.file_name().map(|n| n.to_string_lossy().to_lowercase());
                an.cmp(&bn)
            })
        });
        entries
    }

    /// Recursively append `dir`'s expanded children to `out`.
    ///
    /// `status` carries the git workdir status map built once per rebuild.
    /// Each file/dir node gets its `git` field set from the map. Deleted files
    /// (present in `status` with `ExplorerGit::Deleted` but absent from the
    /// filesystem) are injected at the end of the directory's child list and
    /// re-sorted so they appear in tree order.
    fn push_children(
        &self,
        dir: &Path,
        depth: usize,
        prefix: &[bool],
        out: &mut Vec<ExplorerNode>,
        status: &HashMap<PathBuf, hjkl_app::git::ExplorerGit>,
    ) {
        let mut children = self.read_children(dir);

        // Inject deleted files: paths in the status map whose parent is `dir`
        // and whose status is Deleted, that are not already present on disk.
        // Collect disk paths into owned set first to avoid borrow conflicts.
        let disk_paths: HashSet<PathBuf> = children.iter().map(|(p, _)| p.clone()).collect();
        for (abs_path, &git_status) in status.iter() {
            if git_status != hjkl_app::git::ExplorerGit::Deleted {
                continue;
            }
            if abs_path.parent() != Some(dir) {
                continue;
            }
            if disk_paths.contains(abs_path) {
                continue;
            }
            // Not on disk — inject as a file entry.
            children.push((abs_path.clone(), false));
        }

        // Re-sort: dirs first, then case-insensitive name (same order as read_children).
        children.sort_by(|(a, a_dir), (b, b_dir)| {
            b_dir.cmp(a_dir).then_with(|| {
                let an = a.file_name().map(|n| n.to_string_lossy().to_lowercase());
                let bn = b.file_name().map(|n| n.to_string_lossy().to_lowercase());
                an.cmp(&bn)
            })
        });

        let n = children.len();
        for (i, (path, is_dir)) in children.into_iter().enumerate() {
            let is_last = i + 1 == n;
            let git = status.get(&path).copied();
            out.push(ExplorerNode {
                path: path.clone(),
                depth,
                is_dir,
                is_last,
                branches: prefix.to_vec(),
                git,
            });
            // Lazy walk: descend ONLY into directories the user has expanded.
            // A collapsed dir contributes a single node and its subtree is left
            // unread — so opening the explorer in a huge tree (a home dir) only
            // reads the visible levels, never the whole disk. Re-expanding a dir
            // re-reads its one level (cheap); search reaches the rest via the
            // fuzzy file finder, not by walking everything up front.
            if is_dir && self.expanded.contains(&path) {
                let mut child_prefix = prefix.to_vec();
                child_prefix.push(!is_last);
                self.push_children(&path, depth + 1, &child_prefix, out, status);
            }
        }
    }

    /// Rebuild the flattened node list from the current expansion state.
    pub(crate) fn rebuild(&mut self) {
        // Build the git status map once for the whole walk. Empty when not in a
        // repo — no git2 calls are made inside push_children in that case.
        let status = hjkl_app::git::explorer_status_map(&self.root);
        self.repo_present = git2::Repository::discover(&self.root).is_ok();
        self.git_base.clone_from(&status);

        let mut out = Vec::new();
        let root = self.root.clone();
        out.push(ExplorerNode {
            path: root.clone(),
            depth: 0,
            is_dir: true,
            is_last: true,
            branches: Vec::new(),
            git: None, // root dir rollup applied below
        });
        // Always walk the full tree — every node (including children of collapsed
        // dirs) is added to `nodes`. Fold state is managed via `compute_folds`.
        self.push_children(&root, 1, &[], &mut out, &status);
        roll_up_dir_status(&mut out);
        self.first_id = NEXT_ROW_ID.fetch_add(out.len() as u64, Ordering::Relaxed);
        self.nodes = out;
        self.refresh_git_map();
    }

    /// Re-derive `git_map` from the nodes' `git` fields. Called after every
    /// mutation of node git state (`rebuild`, `retag_git`) so the render
    /// overlay's per-row path lookup never re-walks the node list per frame.
    fn refresh_git_map(&mut self) {
        self.git_map = self
            .nodes
            .iter()
            .filter_map(|n| n.git.map(|g| (n.path.clone(), g)))
            .collect();
    }

    /// The explorer no longer uses buffer folds: with the lazy walk a collapsed
    /// directory's children are simply absent from `nodes`, so the buffer text
    /// already *is* the visible tree (no hidden lines to fold away). Expand /
    /// collapse adds or removes nodes via `set_expanded` + `rebuild`, and the
    /// open/closed icon is driven directly by the `expanded` set in the render
    /// overlay. Kept returning an empty list so the existing `set_folds`
    /// call-sites (`open_explorer`, `explorer_rebuild_buffer`) stay unchanged.
    pub(crate) fn compute_folds(&self) -> Vec<hjkl_buffer::Fold> {
        Vec::new()
    }

    /// Re-tag every node's `git` field from `status` without a filesystem walk
    /// or tree-structure change, then recompute directory rollups.
    ///
    /// Used for live refresh on buffer edits: the caller merges the on-disk
    /// `git_base` with any in-memory overlay (open dirty buffers) and passes
    /// the result here. Cheap — O(nodes) with no git2 calls.
    pub(crate) fn retag_git(&mut self, status: &HashMap<PathBuf, hjkl_app::git::ExplorerGit>) {
        for node in &mut self.nodes {
            node.git = status.get(&node.path).copied();
        }
        roll_up_dir_status(&mut self.nodes);
        self.refresh_git_map();
    }

    /// Toggle the expansion of the directory at `path` in the `expanded` set.
    /// Test-only helper — runtime toggling flips the buffer fold directly via
    /// `toggle_fold_at` and syncs `expanded` with `set_expanded`.
    #[cfg(test)]
    pub(crate) fn toggle(&mut self, path: &Path) -> bool {
        if self.expanded.contains(path) {
            self.expanded.remove(path);
        } else {
            self.expanded.insert(path.to_path_buf());
        }
        true
    }

    /// `true` when `path` is an expanded directory. Drives the open/closed
    /// folder icon in the render overlay (the lazy explorer has no buffer folds,
    /// so the icon reads the `expanded` set directly).
    pub(crate) fn is_expanded(&self, path: &Path) -> bool {
        self.expanded.contains(path)
    }

    /// Set a directory's expanded (fold-open) state explicitly. Used to keep
    /// `expanded` in sync with the buffer's actual fold state after a toggle.
    pub(crate) fn set_expanded(&mut self, path: &Path, expanded: bool) {
        if expanded {
            self.expanded.insert(path.to_path_buf());
        } else {
            self.expanded.remove(path);
        }
    }

    /// Flip `show_hidden` and rebuild.
    pub(crate) fn toggle_hidden(&mut self) {
        self.show_hidden = !self.show_hidden;
        self.rebuild();
    }

    /// Flip `respect_gitignore` (show/hide git-ignored entries) and rebuild.
    pub(crate) fn toggle_gitignore(&mut self) {
        self.respect_gitignore = !self.respect_gitignore;
        self.rebuild();
    }

    /// Re-root the tree at `new_root`, preserving the existing `expanded` set.
    /// The new root is automatically added to `expanded`.
    pub(crate) fn set_root(&mut self, new_root: PathBuf) {
        self.root.clone_from(&new_root);
        self.expanded.insert(new_root);
        self.rebuild();
    }

    /// Open all ancestor dirs of `path` (add them to `expanded`) and return the
    /// row of `path` in `self.nodes`, or `None` if `path` is not under the root.
    ///
    /// With the full-tree model the node is always present in `nodes` (the full
    /// walk includes it regardless of expansion). This method only needs to open
    /// the ancestor folds via `expanded` — no filesystem re-walk needed. However
    /// when called from `open_explorer` (tree was just built) or externally a
    /// `rebuild` is sometimes needed; callers decide. Here we only update
    /// `expanded` and find the row in the already-built node list.
    ///
    /// Robust to path-form differences (relative vs absolute, symlinked cwd).
    pub(crate) fn reveal(&mut self, path: &Path) -> Option<usize> {
        // Determine `path` relative to root, tolerating canonicalization diffs.
        let rel = path
            .strip_prefix(&self.root)
            .ok()
            .map(|p| p.to_path_buf())
            .or_else(|| {
                let rc = std::fs::canonicalize(&self.root).ok()?;
                let pc = std::fs::canonicalize(path).ok()?;
                pc.strip_prefix(&rc).ok().map(|p| p.to_path_buf())
            })?;

        // Reconstruct the node path from the root + relative components.
        let mut target = self.root.clone();
        for comp in rel.components() {
            target = target.join(comp);
        }

        // Open every ancestor directory (add to `expanded` so folds open).
        self.expanded.insert(self.root.clone());
        let mut anc = target.parent();
        while let Some(p) = anc {
            self.expanded.insert(p.to_path_buf());
            if p == self.root {
                break;
            }
            anc = p.parent();
        }

        // With the full-tree model the node is always present. If it's not found
        // (e.g. path doesn't exist yet), fall back to a rebuild so new nodes are
        // picked up from disk.
        if let Some(row) = self.nodes.iter().position(|n| n.path == target) {
            return Some(row);
        }
        // Node not found — rebuild from disk (handles the initial open case where
        // the tree may not have been walked yet for a freshly-created path).
        self.rebuild();
        self.nodes.iter().position(|n| n.path == target)
    }

    /// The id row `row` carries. No other row of any build has it.
    fn row_id(&self, row: usize) -> u64 {
        self.first_id + row as u64
    }

    /// `(id, path, is_dir)` for every row of [`Self::render_text`], which is
    /// what `reconcile` diffs an edited buffer against.
    pub(super) fn baseline(&self) -> Vec<(u64, PathBuf, bool)> {
        self.nodes
            .iter()
            .enumerate()
            .map(|(row, n)| (self.row_id(row), n.path.clone(), n.is_dir))
            .collect()
    }

    /// Build the buffer text and line→node map for the current tree state.
    ///
    /// Each line in the returned `String` corresponds to `nodes[i]`, so
    /// `cursor_row` in the editor maps directly to `nodes[cursor_row]`.
    ///
    /// The buffer contains indentation spaces + the bare name + a hidden id
    /// tail (`<US><id>`, see [`Self::row_id`]) for all non-root lines.  The root line (index 0) has
    /// no id tail.  All glyphs are painted as a render overlay in `render/explorer_overlay.rs`.
    ///
    /// Column layout (identical to what was emitted before; the overlay paints
    /// the leading cells):
    ///   depth 0  : `"  " + name`               (no id tail)
    ///   depth ≥ 1: `" ".repeat(depth*2+2) + name[/] + US + id`
    pub(crate) fn render_text(&self) -> String {
        use super::reconcile::ID_SEP;
        let mut out = String::new();
        for (i, node) in self.nodes.iter().enumerate() {
            if i > 0 {
                out.push('\n');
            }
            let name_col = node.depth * 2 + 2;
            let name = if node.depth == 0 {
                node.path.file_name().map_or_else(
                    || node.path.to_string_lossy().into_owned(),
                    |n| n.to_string_lossy().into_owned(),
                )
            } else {
                let base = node
                    .path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                if node.is_dir {
                    format!("{base}/")
                } else {
                    base
                }
            };
            out.push_str(&" ".repeat(name_col));
            out.push_str(&name);
            // Non-root lines carry an id so reconcile can key on it.
            if node.depth > 0 {
                out.push(ID_SEP);
                out.push_str(&self.row_id(i).to_string());
            }
        }
        out
    }
}
