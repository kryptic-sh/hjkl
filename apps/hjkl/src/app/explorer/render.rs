//! What a frame needs from the explorer's text.

use std::path::{
    Path,
    PathBuf,
};

use super::ExplorerNode;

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
/// per-frame in `render/explorer_overlay.rs`): git status colors, the `expanded` set that drives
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
        use super::reconcile::ID_SEP;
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
/// `reconcile::parse_buffer` (which `reconcile()` calls internally),
/// then fills in `is_last` and `branches` by scanning forward in the depth
/// sequence, mirroring the logic used by `ExplorerTree::push_children` so the
/// guide overlay produced by `render/explorer_overlay.rs` stays aligned.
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
/// This is what the `render/explorer_overlay.rs` glyph/color overlay walks: deriving the tree
/// layout from the LIVE buffer text (rather than the last-reconciled
/// `ExplorerTree::nodes`) keeps icons, guides, and git colors aligned **while
/// the buffer is being edited** — before the Normal-mode reconcile rebuilds the
/// tree. A mid-edit `o`/`O` inserts a blank indented line; mapping the overlay
/// off the stale node list shifted every glyph below the edit down a row. Here
/// that blank line is a `None` slot, so everything stays put.
///
/// `git` is left `None` on every node — the overlay resolves git status by
/// path against the reconciled tree's status map (so a row's color follows its
/// path, not its row index). See `render/explorer_overlay.rs`.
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
        use super::reconcile::ID_SEP;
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
