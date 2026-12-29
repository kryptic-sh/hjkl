//! Per-line gutter diff computation and in-memory unified diffs.

use std::path::Path;

use git2::{
    DiffOptions,
    Patch,
};

use super::{
    head_blob,
    index_blob,
    open_repo_for,
};

/// One per-row git-diff change. Hosts convert to their own render
/// type (e.g. `hjkl_buffer::Sign` for the ratatui TUI).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GitChange {
    pub row: usize,
    pub kind: GitChangeKind,
    /// `true` when this change lives in the index (HEAD↔index — already
    /// staged), `false` when it is a worktree/buffer change not yet staged
    /// (index↔buffer). Hosts render staged rows with a distinct gutter glyph.
    pub staged: bool,
}

/// The kind of change on a given row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitChangeKind {
    Add,
    Modify,
    Delete,
}

/// Compute git diff changes for `path` against its HEAD blob, comparing
/// against `current` (the editor's in-memory buffer bytes — pass
/// `lines.join("\n")` + trailing `\n` for non-empty content to match
/// what `:w` would write).
///
/// Errors are swallowed — out-of-repo, no HEAD blob, or any git2
/// failure returns an empty Vec.
pub fn changes_for_bytes(path: &Path, current: &[u8]) -> Vec<GitChange> {
    try_changes_with_bytes(path, current).unwrap_or_default()
}

/// Collect per-row [`GitChange`]s from a computed context-0 [`Patch`], tagging
/// each with `staged`. Rows are in the patch's *new*-side coordinates.
fn collect_row_changes(patch: &Patch, staged: bool) -> Result<Vec<GitChange>, git2::Error> {
    let mut changes = Vec::new();
    for h in 0..patch.num_hunks() {
        let (hunk, _) = patch.hunk(h)?;
        let new_start = hunk.new_start() as usize;
        let new_lines = hunk.new_lines() as usize;
        let old_lines = hunk.old_lines() as usize;

        if new_lines == 0 && old_lines > 0 {
            changes.push(GitChange {
                row: new_start.saturating_sub(1),
                kind: GitChangeKind::Delete,
                staged,
            });
        } else if old_lines == 0 && new_lines > 0 {
            for i in 0..new_lines {
                changes.push(GitChange {
                    row: (new_start + i).saturating_sub(1),
                    kind: GitChangeKind::Add,
                    staged,
                });
            }
        } else {
            for i in 0..new_lines {
                changes.push(GitChange {
                    row: (new_start + i).saturating_sub(1),
                    kind: GitChangeKind::Modify,
                    staged,
                });
            }
        }
    }
    Ok(changes)
}

/// Compute gutter changes split into **unstaged** (index↔buffer) and **staged**
/// (HEAD↔index) sets.
///
/// When nothing is staged the index equals HEAD, so the staged set is empty and
/// the unstaged set is exactly HEAD↔buffer — identical to the pre-staging
/// behavior. Untracked / no-HEAD files yield an empty Vec (the `[Untracked]`
/// status tag carries that signal; per-line `+` floods are noise).
///
/// Per-row dedup: when a row carries both a staged and an unstaged change (e.g.
/// a line was staged then edited again), the **unstaged** change wins — that's
/// what the user is actively looking at. Staged rows are attributed in index
/// coordinates; with concurrent unstaged edits above them the mapping is
/// approximate, which is acceptable for a gutter hint.
fn try_changes_with_bytes(path: &Path, current: &[u8]) -> Result<Vec<GitChange>, git2::Error> {
    let (repo, rel) = open_repo_for(path)?;

    // Untracked or no HEAD → no per-line changes.
    let Some(head_blob) = head_blob(&repo, &rel)? else {
        return Ok(Vec::new());
    };
    let index_blob = index_blob(&repo, &rel)?;

    // Unstaged: index (or HEAD when there's no index entry) ↔ buffer.
    let unstaged_old = index_blob.as_ref().unwrap_or(&head_blob);
    let mut opts = DiffOptions::new();
    opts.context_lines(0);
    let patch = Patch::from_blob_and_buffer(unstaged_old, None, current, None, Some(&mut opts))?;
    let mut changes = collect_row_changes(&patch, false)?;

    // Staged: HEAD ↔ index, only when the index differs from HEAD.
    if let Some(idx) = index_blob.as_ref()
        && idx.id() != head_blob.id()
    {
        let mut opts = DiffOptions::new();
        opts.context_lines(0);
        let patch = Patch::from_blobs(&head_blob, None, idx, None, Some(&mut opts))?;
        let staged = collect_row_changes(&patch, true)?;
        let unstaged_rows: std::collections::HashSet<usize> =
            changes.iter().map(|c| c.row).collect();
        for c in staged {
            if !unstaged_rows.contains(&c.row) {
                changes.push(c);
            }
        }
    }

    changes.sort_by_key(|c| c.row);
    Ok(changes)
}

/// Build a unified diff (`@@`-style) between two in-memory byte buffers, with
/// no git repository required. `old` is the baseline (e.g. on-disk content),
/// `new` the comparison (e.g. the editor buffer); `old_label`/`new_label`
/// become the `--- a/<>` / `+++ b/<>` header paths. Returns the full patch
/// text, or `None` on a git2 error. Identical inputs yield `Some("")` (no diff).
///
/// Used by `:DiffOrig` (buffer vs disk) and reusable for the dirty-buffer
/// reload-diff prompt.
pub fn unified_diff(old: &[u8], new: &[u8], old_label: &str, new_label: &str) -> Option<String> {
    let mut opts = DiffOptions::new();
    opts.context_lines(3);
    let mut patch = Patch::from_buffers(
        old,
        Some(Path::new(old_label)),
        new,
        Some(Path::new(new_label)),
        Some(&mut opts),
    )
    .ok()?;
    let buf = patch.to_buf().ok()?;
    Some(buf.as_str().unwrap_or_default().to_string())
}
