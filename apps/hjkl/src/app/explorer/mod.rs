//! File-explorer as a real read-only buffer window (#55) — Neovim neo-tree/oil style.
//!
//! The tree **model** (`ExplorerTree`: root, expanded set, flat node list) is
//! kept from the previous implementation. `render_text` produces the buffer
//! text and a line→node map. Everything else (custom render, key handler,
//! focus flag, scroll, selection, mouse zone) is gone — the engine provides
//! those for free because the explorer is now a real left window in the layout
//! tree.

#[cfg(test)]
mod tests;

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

// ── Tree model ─────────────────────────────────────────────────────────────────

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
    expanded: HashSet<PathBuf>,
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
    fn baseline(&self) -> Vec<(u64, PathBuf, bool)> {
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
    /// no id tail.  All glyphs are painted as a render overlay in `render/window_view.rs`.
    ///
    /// Column layout (identical to what was emitted before; the overlay paints
    /// the leading cells):
    ///   depth 0  : `"  " + name`               (no id tail)
    ///   depth ≥ 1: `" ".repeat(depth*2+2) + name[/] + US + id`
    pub(crate) fn render_text(&self) -> String {
        use super::explorer_reconcile::ID_SEP;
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

// ── App-level explorer state ───────────────────────────────────────────────────

/// Tracks the open explorer window + slot so `toggle_explorer` can close it.
#[derive(Debug, Clone)]
pub struct ExplorerPane {
    /// WindowId of the explorer window in the active tab's layout.
    pub win_id: super::window::WindowId,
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
    pub undo_stack: Vec<Vec<super::explorer_reconcile::AppliedOp>>,
    /// Redo stack: each entry is the redo journal produced by
    /// [`super::explorer_reconcile::revert_ops`], ready to be re-applied by
    /// [`App::explorer_redo`].
    pub redo_stack: Vec<Vec<super::explorer_reconcile::AppliedOp>>,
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

// ── Render-derivation cache ────────────────────────────────────────────────────

/// Per-frame handle to the explorer's text-derived render data (#312 / P7).
///
/// Every field is an `Arc` clone of the cached build, so handing one out per
/// frame is O(1). Rebuilt only when the explorer buffer's `dirty_gen` (or the
/// tree root) changes — see [`ExplorerRenderCache`].
#[derive(Debug, Clone)]
pub struct ExplorerRenderData {
    /// Whole-buffer text (the buffer's own `dirty_gen`-cached `Arc<String>`).
    pub text: std::sync::Arc<String>,
    /// Byte range `[start, end)` of every buffer row, with `split('\n')`
    /// semantics — index N is buffer row N, including the trailing empty row
    /// a document-final newline produces.
    pub line_spans: std::sync::Arc<Vec<(usize, usize)>>,
    /// One conceal per row carrying an `<US><id>` tail, hiding the tail.
    pub conceals: std::sync::Arc<Vec<hjkl_buffer_tui::Conceal>>,
    /// Tree layout parsed from the live buffer text, 1:1 with buffer rows.
    /// Empty when the explorer pane is closed (no root to resolve against).
    pub overlay_nodes: std::sync::Arc<Vec<Option<ExplorerNode>>>,
}

impl ExplorerRenderData {
    /// The text of buffer row `row`, with `str::lines()` semantics (a single
    /// trailing `\r` stripped). `None` past the last row.
    ///
    /// Replaces the old `text.lines().nth(row)` walk, which was O(row) per
    /// call and therefore O(viewport × N) per frame.
    pub fn line(&self, row: usize) -> Option<&str> {
        let &(start, end) = self.line_spans.get(row)?;
        let line = &self.text[start..end];
        Some(line.strip_suffix('\r').unwrap_or(line))
    }
}

/// `dirty_gen`-keyed cache for the explorer's text-derived render data.
///
/// The explorer pane redoes the same whole-buffer passes on every frame while
/// visible (a common steady state): a rope→String copy, a conceal per line, a
/// full re-parse of the tree text, and an O(row) line walk per visible row.
/// None of that depends on anything but the buffer text (plus the tree root),
/// and the text only changes through `set_content` / an edit — both of which
/// bump `dirty_gen`. So key the whole bundle on `(buffer_id, dirty_gen, root)`
/// and rebuild only then. The `buffer_id` is in the key because closing and
/// reopening the explorer builds a FRESH slot whose `dirty_gen` restarts from
/// zero — without it a reopen at the same root could hit data built from the
/// previous pane's text.
///
/// Deliberately NOT cached here (they change without a text edit, so they stay
/// per-frame in `render/window_view.rs`): git status colors, the `expanded` set that drives
/// the dir icon, folds, cursor/selection.
#[derive(Debug, Default)]
pub struct ExplorerRenderCache {
    /// `(buffer id, dirty_gen, tree root)` the cached data was built from.
    key: Option<(hjkl_lsp::BufferId, u64, Option<PathBuf>)>,
    data: Option<ExplorerRenderData>,
}

impl ExplorerRenderCache {
    /// Return the render data for `text` (the buffer's `dirty_gen`-cached
    /// `Arc<String>`), rebuilding it only when the explorer buffer, its
    /// `dirty_gen`, or the tree root differs from the cached key.
    pub(crate) fn get(
        &mut self,
        buffer_id: hjkl_lsp::BufferId,
        dirty_gen: u64,
        root: Option<&Path>,
        text: std::sync::Arc<String>,
    ) -> ExplorerRenderData {
        if let (Some((cached_id, cached_gen, cached_root)), Some(data)) = (&self.key, &self.data)
            && *cached_id == buffer_id
            && *cached_gen == dirty_gen
            && cached_root.as_deref() == root
        {
            return data.clone();
        }

        // ── Line index + conceals, one pass over the text ────────────────────
        //
        // Conceals hide the `<US><id>` tail on each non-root line: the range
        // `[US byte .. end of line]` with an empty replacement. Byte offsets are
        // line-relative, matching the old `text.lines().enumerate()` build (a
        // trailing empty row carries no `US`, so it produces no conceal either
        // way).
        use super::explorer_reconcile::ID_SEP;
        let mut line_spans: Vec<(usize, usize)> = Vec::new();
        let mut conceals: Vec<hjkl_buffer_tui::Conceal> = Vec::new();
        let mut pos = 0usize;
        for raw in text.split('\n') {
            let start = pos;
            let end = pos + raw.len();
            pos = end + 1; // skip the '\n' separator
            let row = line_spans.len();
            line_spans.push((start, end));
            let line = raw.strip_suffix('\r').unwrap_or(raw);
            if let Some(us_byte) = line.find(ID_SEP) {
                conceals.push(hjkl_buffer_tui::Conceal {
                    row,
                    start_byte: us_byte,
                    end_byte: line.len(),
                    replacement: String::new(),
                });
            }
        }

        let overlay_nodes = match root {
            Some(r) => overlay_nodes_from_buffer(&text, r),
            None => Vec::new(),
        };

        let data = ExplorerRenderData {
            text,
            line_spans: std::sync::Arc::new(line_spans),
            conceals: std::sync::Arc::new(conceals),
            overlay_nodes: std::sync::Arc::new(overlay_nodes),
        };
        self.key = Some((buffer_id, dirty_gen, root.map(Path::to_path_buf)));
        self.data = Some(data.clone());
        data
    }
}

// ── nodes_from_buffer ──────────────────────────────────────────────────────────

/// Derive the render-tree (`Vec<ExplorerNode>`) from the current buffer text.
/// Used only in tests (round-trip assertions); production code now uses
/// `ExplorerTree::rebuild` for all render-tree updates.
///
/// Parses the buffer using the same indent→depth rules as
/// `explorer_reconcile::parse_buffer` (which `reconcile()` calls internally),
/// then fills in `is_last` and `branches` by scanning forward in the depth
/// sequence, mirroring the logic used by `ExplorerTree::push_children` so the
/// guide overlay produced by `render/window_view.rs` stays aligned.
///
/// The root line (line 0) becomes a depth-0 node for `path = root`.
/// Subsequent lines: `depth = ((indent - 2) / 2).max(1)`.
///
/// `is_last[i]` — scanning forward from `i`, if the first node whose
/// `depth < nodes[i].depth` is reached before finding a node with
/// `depth == nodes[i].depth`, then `is_last = true`.
///
/// `branches[i]` (length `depth - 1` for `depth >= 1`; empty for depth 0):
/// for each ancestor level `a` in `1..depth`, the entry is `!is_last` of the
/// most-recent earlier node at depth `a`. I.e. draw a vertical bar at an
/// ancestor column iff that ancestor still has a following sibling.
#[cfg_attr(not(test), allow(dead_code))]
pub fn nodes_from_buffer(text: &str, root: &Path) -> Vec<ExplorerNode> {
    overlay_nodes_from_buffer(text, root)
        .into_iter()
        .flatten()
        .collect()
}

/// Like [`nodes_from_buffer`], but returns ONE entry per buffer line — `None`
/// for blank / nameless lines — so the result indexes **1:1 with buffer rows**.
///
/// This is what the `render/window_view.rs` glyph/color overlay walks: deriving the tree
/// layout from the LIVE buffer text (rather than the last-reconciled
/// `ExplorerTree::nodes`) keeps icons, guides, and git colors aligned **while
/// the buffer is being edited** — before the Normal-mode reconcile rebuilds the
/// tree. A mid-edit `o`/`O` inserts a blank indented line; mapping the overlay
/// off the stale node list shifted every glyph below the edit down a row. Here
/// that blank line is a `None` slot, so everything stays put.
///
/// `git` is left `None` on every node — the overlay resolves git status by
/// path against the reconciled tree's status map (so a row's color follows its
/// path, not its row index). See `render/window_view.rs`.
pub fn overlay_nodes_from_buffer(text: &str, root: &Path) -> Vec<Option<ExplorerNode>> {
    // ── Pass 1: parse path / depth / is_dir, one slot per buffer line ────────
    struct RawNode {
        path: PathBuf,
        depth: usize,
        is_dir: bool,
    }

    // `split('\n')` (not `lines()`) so a trailing newline yields a final empty
    // slot, matching the buffer's row count exactly.
    let mut raw: Vec<Option<RawNode>> = Vec::new();
    let mut dir_stack: Vec<(usize, PathBuf)> = Vec::new(); // (depth, abs_path)

    for (line_idx, line) in text.split('\n').enumerate() {
        use super::explorer_reconcile::ID_SEP;
        if line_idx == 0 {
            // Root line — always depth 0, no id tail.
            raw.push(Some(RawNode {
                path: root.to_path_buf(),
                depth: 0,
                is_dir: true,
            }));
            dir_stack.push((0, root.to_path_buf()));
            continue;
        }
        // Strip the id tail (everything from the first ID_SEP onward) before
        // parsing indent/name. This leaves the name side verbatim.
        let left = if let Some(sep_pos) = line.find(ID_SEP) {
            &line[..sep_pos]
        } else {
            line
        };
        if left.trim().is_empty() {
            raw.push(None);
            continue;
        }
        let indent = left.len() - left.trim_start_matches(' ').len();
        let depth = ((indent.saturating_sub(2)) / 2).max(1);
        // Name is verbatim between indent and the stripped id tail.
        // Do NOT trim_end — whitespace in names must be preserved.
        let name_part = &left[indent..];
        let is_dir = name_part.ends_with('/');
        let name = if is_dir {
            &name_part[..name_part.len() - 1]
        } else {
            name_part
        };
        if name.is_empty() {
            raw.push(None);
            continue;
        }
        // Pop dir_stack entries at depth >= current.
        while dir_stack.last().is_some_and(|(d, _)| *d >= depth) {
            dir_stack.pop();
        }
        let parent = dir_stack
            .last()
            .filter(|(d, _)| *d == depth - 1)
            .map_or(root, |(_, p)| p.as_path());
        let path = parent.join(name);
        if is_dir {
            dir_stack.push((depth, path.clone()));
        }
        raw.push(Some(RawNode {
            path,
            depth,
            is_dir,
        }));
    }

    let n = raw.len();
    if n == 0 {
        return Vec::new();
    }

    // ── Pass 2: compute is_last (per real node; blanks are transparent) ──────
    let mut is_last_flags: Vec<bool> = vec![true; n];
    for i in 0..n {
        let Some(ref cur) = raw[i] else { continue };
        let d = cur.depth;
        for slot in raw.iter().skip(i + 1) {
            let Some(node) = slot else { continue };
            if node.depth < d {
                break; // left the parent's scope
            }
            if node.depth == d {
                is_last_flags[i] = false;
                break;
            }
        }
    }

    // ── Pass 3: compute branches, scattering into a per-line Option vec ──────
    // For each node at depth d (d >= 1), branches[a-1] for a in 1..d is
    // `!is_last` of the most-recent ancestor at depth a.
    let mut ancestor_is_last: Vec<Option<bool>> = vec![None; n + 2];

    let mut out: Vec<Option<ExplorerNode>> = Vec::with_capacity(n);
    for i in 0..n {
        let Some(ref cur) = raw[i] else {
            out.push(None);
            continue;
        };
        let d = cur.depth;
        // Update the ancestor table for this depth.
        if d < ancestor_is_last.len() {
            ancestor_is_last[d] = Some(is_last_flags[i]);
        }

        let branches: Vec<bool> = if d == 0 {
            Vec::new()
        } else {
            (1..d)
                .map(|a| {
                    // draw a bar if the ancestor at depth `a` is NOT last
                    ancestor_is_last
                        .get(a)
                        .and_then(|v| *v)
                        .is_some_and(|last| !last)
                })
                .collect()
        };

        out.push(Some(ExplorerNode {
            path: cur.path.clone(),
            depth: d,
            is_dir: cur.is_dir,
            is_last: is_last_flags[i],
            branches,
            git: None, // resolved by path in the render overlay
        }));
    }

    out
}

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
fn roll_up_dir_status(nodes: &mut [ExplorerNode]) {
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

// ── App methods ────────────────────────────────────────────────────────────────

use hjkl_engine::Host;
use hjkl_vim::VimEditorExt;

impl super::App {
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

        let slot = super::BufferSlot {
            kind: super::BufKind::Explorer,
            features: super::BufferFeatures {
                syntax: false,
                lsp: false,
                hover: false,
                end_of_buffer: false,
            },
            ..super::BufferSlot::new(buffer_id, view, settings)
        };
        self.slots.push(slot);
        let slot_idx = self.slots.len() - 1;

        // Save the outgoing window's cursor/scroll before changing focus.
        self.sync_viewport_from_editor();

        // Install as the ACTIVE TAB's left dock — an ordinary leaf of that
        // tab's `LayoutTree`, woven in as the full-height leftmost column.
        // Its width comes from config (as the split's `Fixed` allocation),
        // not a ratio, so it survives every resize unchanged.
        let new_win_id = self.install_left_dock(slot_idx, super::dock::DockKind::Explorer);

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

    /// Rebuild the explorer buffer text (after expand/collapse). Keeps the
    /// cursor row on the same path when possible.
    ///
    /// This is a full structural reset: it calls `set_content` (which clears
    /// undo history) and then syncs `baseline` and `last_reconcile_gen` so
    /// the next reconcile starts from the new content — not from the
    /// pre-toggle state. Undo across a fold-toggle is not expected.
    pub(crate) fn explorer_rebuild_buffer(&mut self) {
        let Some(slot_idx) = self.explorer_slot_idx() else {
            return;
        };
        let (text, win_id) = match self.tabs[self.active_tab].explorer.as_ref() {
            Some(ep) => (ep.tree.render_text(), ep.win_id),
            None => return,
        };
        // Stash the path currently under cursor before we rebuild.
        let prev_row = self.window_cursor(win_id).0;
        let prev_path = self.tabs[self.active_tab]
            .explorer
            .as_ref()
            .and_then(|ep| ep.tree.nodes.get(prev_row))
            .map(|n| n.path.clone());

        // Write new content directly (bypasses readonly guard intentionally).
        // set_content clears undo/redo — correct for structural nav (toggle/root).
        self.slots[slot_idx].set_content(&text);
        self.slots[slot_idx].snapshot_saved();
        let _ = self.slots[slot_idx].take_content_edits();
        let _ = self.slots[slot_idx].take_content_reset();

        // Apply folds derived from the current `expanded` set so collapsed dirs
        // hide their subtrees. Must happen after set_content so row indices are
        // correct for the new text. `set_folds` is idempotent when unchanged.
        let folds = self.tabs[self.active_tab]
            .explorer
            .as_ref()
            .map(|ep| ep.tree.compute_folds())
            .unwrap_or_default();
        self.slots[slot_idx].buffer_mut().set_folds(&folds);
        self.sync_explorer_window_folds();

        // Sync the baseline from the freshly-rendered tree so the next
        // reconcile diffs against the post-toggle state. Also update
        // last_reconcile_gen to the new dirty_gen so the structural reset
        // doesn't trigger a spurious reconcile.
        let new_baseline = self.tabs[self.active_tab]
            .explorer
            .as_ref()
            .map(|ep| ep.tree.baseline())
            .unwrap_or_default();
        let new_gen = self.slots[slot_idx].buffer().dirty_gen();
        if let Some(ep) = self.tabs[self.active_tab].explorer.as_mut() {
            ep.baseline = new_baseline;
            ep.last_reconcile_gen = new_gen;
        }

        // Try to keep cursor on the same path.
        let new_row = if let Some(ref p) = prev_path {
            self.tabs[self.active_tab]
                .explorer
                .as_ref()
                .and_then(|ep| ep.tree.nodes.iter().position(|n| &n.path == p))
                .unwrap_or(prev_row)
        } else {
            prev_row
        };
        let clamped = new_row.min(
            self.tabs[self.active_tab]
                .explorer
                .as_ref()
                .map_or(0, |ep| ep.tree.nodes.len().saturating_sub(1)),
        );
        self.set_explorer_window_cursor(clamped, 0, None);
    }

    /// Take the app's trash registry, with the active pane's trash root.
    fn take_explorer_trash(&mut self) -> (Vec<(String, PathBuf)>, hjkl_app::trash::TrashRoot) {
        let trash_root = self.tabs[self.active_tab]
            .explorer
            .as_ref()
            .map(|ep| ep.trash_root.clone())
            .unwrap_or_default();
        (std::mem::take(&mut self.explorer_trash), trash_root)
    }

    /// When the explorer is open and in Normal mode and the buffer has changed
    /// since the last reconcile, diff the buffer against the pane's explicit
    /// `baseline` and apply the resulting filesystem ops.
    ///
    /// **Git-aware rebuild model**: after applying ops the tree is rebuilt from
    /// disk + git so that tracked-but-deleted files reappear in red
    /// (git WT_DELETED injection). The buffer is fully reset via
    /// `explorer_rebuild_buffer` → `set_content`, which clears vim's undo
    /// stack. Explicit undo/redo is provided by the pane's `undo_stack` /
    /// `redo_stack` journal (see [`App::explorer_undo`] /
    /// [`App::explorer_redo`]).
    pub(crate) fn maybe_reconcile_explorer(&mut self) {
        use hjkl_engine::VimMode;

        // Nothing to do if the explorer is not open.
        if self.tabs[self.active_tab].explorer.is_none() {
            return;
        }

        // Find the explorer slot index.
        let Some(slot_idx) = self.explorer_slot_idx() else {
            return;
        };

        // Must be in Normal mode — don't reconcile mid-edit. The mode lives on
        // the explorer window's editor (#151 Phase D). When no window editor
        // exists yet (e.g. unit tests that drive the explorer without running
        // the reconcile tick — #151 Stage 2b: there's no slot-level editor to
        // fall back to anymore), default to Normal — an editor that was never
        // dispatched is always at rest in Normal mode, which is exactly what
        // the old slot-bridge-editor fallback always read too.
        let vim_mode = self.tabs[self.active_tab]
            .explorer
            .as_ref()
            .and_then(|e| self.window_editors.get(&e.win_id))
            .map_or(VimMode::Normal, |ed| ed.vim_mode());
        if vim_mode != VimMode::Normal {
            return;
        }

        // Read the buffer's current dirty_gen.
        let cur_gen = self.slots[slot_idx].buffer().dirty_gen();

        // Guard: nothing changed since last reconcile.
        let last_gen = self.tabs[self.active_tab]
            .explorer
            .as_ref()
            .map_or(0, |ep| ep.last_reconcile_gen);
        if cur_gen == last_gen {
            return;
        }

        // Clone what we need out of the tab's explorer pane before borrowing
        // self mutably.
        let (baseline, text, root) = {
            let ep = self.tabs[self.active_tab].explorer.as_ref().unwrap();
            let baseline = ep.baseline.clone();
            let text = self.slots[slot_idx].buffer().as_string();
            let root = ep.tree.root.clone();
            (baseline, text, root)
        };

        let ops = super::explorer_reconcile::reconcile(&baseline, &text, &root);

        if ops.is_empty() {
            // No fs changes. But the buffer may still hold cosmetic cruft that
            // parsed to nothing — most commonly a stray blank line left by
            // `o<Esc>` / `O<Esc>` (open-line with no name typed). If the text no
            // longer matches the tree's canonical render, rebuild to normalize
            // it away; otherwise just advance the gen (a pure cursor move on
            // unchanged content).
            let canonical = self.tabs[self.active_tab]
                .explorer
                .as_ref()
                .map(|ep| ep.tree.render_text())
                .unwrap_or_default();
            if text != canonical {
                self.explorer_rebuild_buffer(); // also syncs baseline + gen
            } else if let Some(ep) = self.tabs[self.active_tab].explorer.as_mut() {
                ep.last_reconcile_gen = cur_gen;
            }
            return;
        }

        // Take the trashed registry out so we can mutate it, and copy the trash
        // root out with it.
        let (mut trashed, trash_root) = self.take_explorer_trash();

        let (newly_created, applied, errors) =
            super::explorer_reconcile::apply_ops(&ops, &mut trashed, &trash_root);

        // Paths produced by this transaction (created / pasted-moved / renamed
        // destinations) — used below to land the cursor on the result (the
        // topmost when several), e.g. moving onto a pasted file.
        let result_paths: Vec<PathBuf> = {
            use super::explorer_reconcile::AppliedOp;
            applied
                .iter()
                .filter_map(|op| match op {
                    AppliedOp::Created(p) => Some(p.clone()),
                    AppliedOp::Restored { to, .. } => Some(to.clone()),
                    AppliedOp::Renamed { to, .. } => Some(to.clone()),
                    AppliedOp::MadeDir(_) | AppliedOp::Trashed { .. } => None,
                })
                .collect()
        };

        // Put the trashed registry back.
        self.explorer_trash = trashed;

        // A create that took its content from the trash looks like any other,
        // so say which did.
        for op in &applied {
            if let super::explorer_reconcile::AppliedOp::Restored { to, .. } = op
                && let Some(name) = to.file_name()
            {
                self.bus.info(format!(
                    "restored {} from the trash",
                    name.to_string_lossy()
                ));
            }
        }

        // Toast any errors, after the restores: only the newest messages are on
        // screen, and errors come last to stay visible.
        for err in &errors {
            self.bus.error(format!("explorer: {err}"));
        }

        // Keep open buffers consistent with what just happened on disk:
        // renamed files/dirs retarget their slots, trashed files flag theirs.
        self.retarget_slots_after_fs_ops(&applied);

        // Push to undo stack if ops actually happened; clear redo stack.
        if !applied.is_empty()
            && let Some(ep) = self.tabs[self.active_tab].explorer.as_mut()
        {
            ep.undo_stack.push(applied);
            ep.redo_stack.clear();
        }

        // Reveal newly-created nested items: expand the ancestor directories of
        // every result path so a multi-level create (`somedir/test.txt`) shows
        // the new leaf rather than leaving `somedir` collapsed. Walk each result
        // path's parents up to (and including) the root.
        if let Some(ep) = self.tabs[self.active_tab].explorer.as_mut() {
            let root = ep.tree.root.clone();
            for p in &result_paths {
                if !p.starts_with(&root) {
                    continue;
                }
                let mut dir = p.parent();
                while let Some(d) = dir {
                    ep.tree.set_expanded(d, true);
                    if d == root {
                        break;
                    }
                    dir = d.parent();
                }
            }
        }

        // Rebuild the tree from disk + git so that tracked-but-deleted files
        // appear as red nodes (WT_DELETED injection in push_children).
        if let Some(ep) = self.tabs[self.active_tab].explorer.as_mut() {
            ep.tree.rebuild();
        }
        // Reset the buffer content from the freshly-rebuilt tree and sync
        // baseline + last_reconcile_gen so the next tick is a no-op.
        self.explorer_rebuild_buffer();
        // Refresh git colors after rebuild.
        self.recompute_explorer_git_base();

        // Land the cursor on the transaction result (topmost created/pasted/
        // renamed path), overriding the sticky-cursor restore — so after a
        // paste you're on the pasted file.
        if !result_paths.is_empty() {
            let target = self.tabs[self.active_tab].explorer.as_ref().and_then(|ep| {
                ep.tree
                    .nodes
                    .iter()
                    .position(|n| result_paths.contains(&n.path))
                    .map(|row| (ep.win_id, row))
            });
            if let Some((_win_id, row)) = target {
                self.set_explorer_window_cursor(row, 0, None);
            }
        }

        // Spawn a background buffer for each newly-created file WITHOUT focusing
        // it — `open_new_slot` just builds the slot (no window/focus change), so
        // a long restructure session stays in the explorer. Skip files already
        // open in a slot.
        for path in newly_created {
            let already = self
                .slots
                .iter()
                .any(|s| s.filename.as_deref() == Some(path.as_path()));
            if !already && let Ok(idx) = self.open_new_slot(path) {
                self.check_and_arm_opened_slot(idx);
            }
        }
    }

    /// After a reconcile transaction touched disk, keep open buffers
    /// consistent with it:
    /// - `Renamed{from,to}`: any slot whose file IS `from`, or lives UNDER a
    ///   renamed directory `from`, is retargeted to the rebased path — so the
    ///   next `:w` writes the new location instead of silently recreating the
    ///   old path (which would fork the file).
    /// - `Trashed{original,..}`: a slot open on the trashed path (or under a
    ///   trashed directory) keeps its buffer + content and is flagged
    ///   [`super::DiskState::DeletedOnDisk`] with a one-shot warning —
    ///   mirroring the fs-watch/checktime delete path. An explicit `:w`
    ///   re-creates the file (vim semantics for an externally-deleted file).
    ///
    /// Ops are processed in journal order so multi-step transactions (the
    /// temp hop `a→tmp, b→a, tmp→b` of a name swap) resolve each slot to its
    /// correct final path.
    fn retarget_slots_after_fs_ops(&mut self, applied: &[super::explorer_reconcile::AppliedOp]) {
        use super::explorer_reconcile::AppliedOp;
        let mut any_rename = false;
        for op in applied {
            match op {
                AppliedOp::Renamed { from, to } => {
                    // Component-wise prefix match (Path::strip_prefix), NOT a
                    // string prefix — renaming dir `d` must rebase `d/inner.txt`
                    // but never the sibling `dx.txt`.
                    let targets: Vec<(usize, PathBuf)> = self
                        .slots
                        .iter()
                        .enumerate()
                        .filter_map(|(i, s)| {
                            if s.is_explorer() {
                                return None;
                            }
                            let p = s.filename.as_deref()?;
                            let rel = super::canon_for_match(p)
                                .strip_prefix(from)
                                .ok()?
                                .to_path_buf();
                            let new_path = if rel.as_os_str().is_empty() {
                                to.clone()
                            } else {
                                to.join(rel)
                            };
                            Some((i, new_path))
                        })
                        .collect();
                    for (i, new_path) in targets {
                        self.retarget_slot_file(i, new_path);
                        any_rename = true;
                    }
                }
                AppliedOp::Trashed { original, .. } => {
                    for i in 0..self.slots.len() {
                        if self.slots[i].is_explorer() {
                            continue;
                        }
                        let Some(p) = self.slots[i].filename.clone() else {
                            continue;
                        };
                        if super::canon_for_match(&p).strip_prefix(original).is_err() {
                            continue;
                        }
                        // Keep the buffer + content; flag + warn once — the
                        // same treatment checktime gives an external delete.
                        let prev = self.slots[i].disk_state;
                        self.slots[i].disk_state = super::DiskState::DeletedOnDisk;
                        if prev != super::DiskState::DeletedOnDisk {
                            self.bus.warn(format!(
                                "W: \"{}\" deleted on disk (moved to trash)",
                                p.display()
                            ));
                        }
                    }
                }
                _ => {}
            }
        }
        if any_rename {
            // Watch the new parent dirs / drop watches on the old ones.
            self.fs_watch_sync();
        }
    }

    /// Point slot `idx` at `new_path`, migrating every piece of state that
    /// hangs off the filename — the same set `:saveas` (`save_slot` with a
    /// new path) maintains, plus the pieces armed at open time:
    /// - LSP: `didClose` the old URI before the identity changes, `didOpen`
    ///   the new one after (the detach/attach pair `restart_lsp` uses).
    /// - swap: remove the old path's swap file, derive + re-arm the new one.
    /// - `"%` register, git re-probe, the name of the disk baseline.
    /// - syntax: re-detect the language (the extension may have changed).
    pub(super) fn retarget_slot_file(&mut self, idx: usize, new_path: PathBuf) {
        self.lsp_detach_buffer(idx);

        self.slots[idx].filename = Some(new_path.clone());
        self.swap_on_rename(idx, &new_path);
        self.slots[idx].git_repo_present = None; // re-probe for new path
        // `%` register — session-shared Arc, same one every editor (window or
        // otherwise) is wired to, so writing it directly needs no live editor
        // (#151 Stage 2b).
        self.registers
            .lock()
            .unwrap()
            .set_filename(Some(new_path.to_string_lossy().into_owned()));
        if let Some(disk) = self.slots[idx].disk.as_mut() {
            disk.renamed_to(&new_path);
        }

        // Language may change with the extension (`notes.txt` → `notes.rs`).
        // Content is unchanged by a rename, so the buffer is the content
        // source for the seam — an extensionless target with a shebang or
        // modeline `ft=` detects correctly too.
        let content = self.slots[idx].buffer().content_joined();
        self.redetect_language_for_slot(idx, &content);
        if idx == self.focused_slot_idx() {
            self.pending_recompute = true;
        }

        self.lsp_attach_buffer(idx);
    }

    fn rebuild_explorer_after_transaction(&mut self) {
        if let Some(ep) = self.tabs[self.active_tab].explorer.as_mut() {
            ep.tree.rebuild();
        }
        self.explorer_rebuild_buffer();
        self.recompute_explorer_git_base();
    }

    /// Undo the last explorer filesystem transaction.
    ///
    /// Pops one entry from `undo_stack`, reverses it on disk via
    /// [`super::explorer_reconcile::revert_ops`], pushes the redo journal, if
    /// any step could be reversed, onto `redo_stack`, and rebuilds the buffer
    /// so the tree reflects the reverted state. Returns `true` when something
    /// was undone.
    ///
    /// After this call `last_reconcile_gen` matches the new buffer gen so the
    /// subsequent `maybe_reconcile_explorer` tick is a no-op.
    pub(crate) fn explorer_undo(&mut self) -> bool {
        // Pop the top transaction from the undo stack.
        let txn = {
            let Some(ep) = self.tabs[self.active_tab].explorer.as_mut() else {
                return false;
            };
            match ep.undo_stack.pop() {
                Some(t) => t,
                None => return false,
            }
        };

        // Take the trashed registry (and the trash root alongside it).
        let (mut trashed, trash_root) = self.take_explorer_trash();

        let (redo_journal, errors) =
            super::explorer_reconcile::revert_ops(&txn, &mut trashed, &trash_root);

        // Put the trashed registry back and push to redo stack.
        self.explorer_trash = trashed;
        if let Some(ep) = self.tabs[self.active_tab].explorer.as_mut()
            && !redo_journal.is_empty()
        {
            ep.redo_stack.push(redo_journal);
        }

        for err in &errors {
            self.bus.error(format!("explorer undo: {err}"));
        }

        // Rebuild tree + buffer from disk + git.
        self.rebuild_explorer_after_transaction();

        true
    }

    /// Redo the last undone explorer filesystem transaction.
    ///
    /// Pops one entry from `redo_stack`, re-applies it via
    /// [`super::explorer_reconcile::apply_applied`], pushes the new applied
    /// journal back onto `undo_stack`, and rebuilds the buffer.
    pub(crate) fn explorer_redo(&mut self) {
        // Pop the top transaction from the redo stack.
        let redo_txn = {
            let Some(ep) = self.tabs[self.active_tab].explorer.as_mut() else {
                return;
            };
            match ep.redo_stack.pop() {
                Some(t) => t,
                None => return,
            }
        };

        // Take the trashed registry (and the trash root alongside it).
        let (mut trashed, trash_root) = self.take_explorer_trash();

        let (_newly_created, new_applied, errors) =
            super::explorer_reconcile::apply_applied(&redo_txn, &mut trashed, &trash_root);

        // Put the trashed registry back and push to undo stack.
        self.explorer_trash = trashed;
        if let Some(ep) = self.tabs[self.active_tab].explorer.as_mut()
            && !new_applied.is_empty()
        {
            ep.undo_stack.push(new_applied);
        }

        for err in &errors {
            self.bus.error(format!("explorer redo: {err}"));
        }

        // Rebuild tree + buffer from disk + git.
        self.rebuild_explorer_after_transaction();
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

    /// `o`/`O` when the cursor is on a DIRECTORY: create the new entry as a
    /// CHILD of that dir (not a sibling). Opens the dir's fold so the new line
    /// sits right under it, runs the normal open-line-below, then indents the
    /// fresh line to child depth so reconcile resolves the parent to this dir.
    /// Returns `false` (not handled) when the cursor isn't on a directory — the
    /// caller then lets the normal `o`/`O` create a sibling.
    pub(crate) fn explorer_open_in_dir(&mut self) -> bool {
        let node = match self.explorer_cursor_node() {
            Some(n) if n.is_dir => n,
            _ => return false,
        };
        let Some(_slot_idx) = self.explorer_slot_idx() else {
            return false;
        };
        // Expand the dir (lazy-load its one level) so the new line lands as its
        // first child, then re-render. If already expanded this is a cheap
        // re-read. `explorer_rebuild_buffer` keeps the cursor on the dir row.
        if let Some(ref mut ep) = self.tabs[self.active_tab].explorer
            && !ep.tree.is_expanded(&node.path)
        {
            ep.tree.set_expanded(&node.path, true);
            ep.tree.rebuild();
        }
        self.explorer_rebuild_buffer();
        // Open a line below + enter insert (autoindent copies the dir's indent).
        // Dispatch to the focused window's editor (#151 Phase D / #252) — that's
        // the one render + reconcile read; the slot editor is just a content
        // bridge and is never the dispatched editor.
        hjkl_vim_tui::handle_key(
            self.active_editor_mut(),
            &ttyr::event::KeyEvent::new(
                ttyr::event::KeyCode::Char('o'),
                ttyr::event::KeyModifiers::NONE,
            ),
        );
        // Indent the new line to CHILD depth (dir.depth + 1) so reconcile nests
        // it under this dir. Pad from the current cursor column (robust whether
        // or not autoindent already copied the dir's indent).
        let target_col = (node.depth + 1) * 2 + 2;
        let col = self.active_editor().cursor().1;
        if col < target_col {
            let pad = " ".repeat(target_col - col);
            self.active_editor_mut().insert_str(&pad);
        }
        true
    }

    /// `p` when the cursor is on a DIRECTORY: paste the cut/yanked tree lines
    /// INSIDE that dir (re-indented as its children) so `dd` a dir/file then
    /// `p` on another dir MOVES the entry into it. The pasted lines have their
    /// `<US><id>` tails stripped, so reconcile treats them as fresh creates —
    /// files are restored from trash by name (contents preserved), making the
    /// whole thing a real move.
    ///
    /// Returns `false` (not handled) when the cursor isn't on a directory or the
    /// register isn't a linewise tree block — the caller then runs the normal
    /// sibling paste.
    pub(crate) fn explorer_paste_in_dir(&mut self) -> bool {
        use super::explorer_reconcile::ID_SEP;
        // Guard: explorer slot must exist. Editing goes through the focused
        // window's editor (#151 Phase D / #252), not the slot bridge.
        if self.explorer_slot_idx().is_none() {
            return false;
        }
        let cursor_row = self.active_editor().cursor().0;
        // Node under the editor cursor must be a directory.
        let node = match self.tabs[self.active_tab]
            .explorer
            .as_ref()
            .and_then(|ep| ep.tree.nodes.get(cursor_row))
            .cloned()
        {
            Some(n) if n.is_dir => n,
            _ => return false,
        };

        // Register must hold a linewise tree block (from `dd`/`yy` of rows).
        let slot = self.active_editor().with_registers(|r| r.unnamed.clone());
        if !slot.linewise || slot.text.trim().is_empty() {
            return false;
        }

        // Strip the id tail from each line + drop blanks.
        let lines: Vec<String> = slot
            .text
            .trim_end_matches('\n')
            .split('\n')
            .map(|l| l.split(ID_SEP).next().unwrap_or(l).to_string())
            .filter(|l| !l.trim().is_empty())
            .collect();
        if lines.is_empty() {
            return false;
        }

        // Re-indent so the block's shallowest line becomes a child of this dir
        // (depth+1); deeper lines keep their relative offset.
        let min_indent = lines
            .iter()
            .map(|l| l.len() - l.trim_start_matches(' ').len())
            .min()
            .unwrap_or(0);
        let target_indent = (node.depth + 1) * 2 + 2;
        let delta = target_indent as isize - min_indent as isize;
        let block: String = lines
            .iter()
            .map(|l| {
                let cur = l.len() - l.trim_start_matches(' ').len();
                let new_indent = (cur as isize + delta).max(0) as usize;
                format!("{}{}", " ".repeat(new_indent), &l[cur..])
            })
            .collect::<Vec<_>>()
            .join("\n");

        // Expand the dir (lazy-load its one level) so the paste lands as visible
        // children right after the dir line, not after a collapsed subtree.
        if let Some(ref mut ep) = self.tabs[self.active_tab].explorer
            && !ep.tree.is_expanded(&node.path)
        {
            ep.tree.set_expanded(&node.path, true);
            ep.tree.rebuild();
        }
        // `explorer_rebuild_buffer` keeps the editor cursor on the dir's row, so
        // `paste_after` below targets the dir's first-child position.
        self.explorer_rebuild_buffer();

        // Install the re-indented, id-less block as a linewise register and
        // paste below the dir line.
        self.active_editor_mut().with_registers_mut(|r| {
            r.unnamed = hjkl_engine::Slot {
                text: block,
                linewise: true,
                ..Default::default()
            };
        });
        self.active_editor_mut().paste_after(1);
        true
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
        self.slots[slot_idx].commit_ctx = Some(super::types::CommitCtx { root, msg_file });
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
