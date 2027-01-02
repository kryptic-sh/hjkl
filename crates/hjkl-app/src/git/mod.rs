//! Host-agnostic git diff change computation for the gutter.
//!
//! `changes_for_bytes(path, bytes)` returns a `Vec<GitChange>` describing
//! per-line changes between `bytes` and the file's blob in HEAD:
//!
//! - `GitChangeKind::Add` on rows that were added
//! - `GitChangeKind::Modify` on rows that were modified
//! - `GitChangeKind::Delete` above rows where lines were deleted
//!
//! Untracked files and files outside a git repo, files with no HEAD blob
//! (e.g. brand-new repo, no commits), or any git2 error returns an empty
//! `Vec` — the caller renders no git column.
//!
//! The diff is computed against the provided bytes (the editor's in-memory
//! buffer), so changes reflect unsaved edits. Hosts convert `GitChange` to
//! their own render type (e.g. `hjkl_buffer::Sign` for the ratatui TUI).

mod blame;
mod changes;
mod commands;
mod hunks;
mod process;
mod status;
#[cfg(test)]
mod tests;

use std::path::Path;

use git2::{
    ErrorCode,
    Repository,
};

pub use blame::{
    BlameInfo,
    blame_file_all,
    blame_line,
    commit_message,
};
pub use changes::{
    GitChange,
    GitChangeKind,
    changes_for_bytes,
    unified_diff,
};
pub use commands::{
    commit_edit_path,
    commit_template,
    commit_with_file,
    discard_path,
    repo_root,
    stage_path,
    stash_apply,
    stash_drop,
    unstage_path,
};
pub use hunks::{
    Hunk,
    HunkApplyError,
    hunk_at,
    hunks_for_bytes,
    revert_hunk,
    stage_hunk,
    staged_hunks_for_path,
    unstage_hunk,
    unstaged_hunks_for_bytes,
};
pub use status::{
    ExplorerGit,
    explorer_key_for,
    explorer_status_map,
    is_untracked,
    path_in_repo,
};

/// Resolve `path` to `(repo, workdir_relative_path)`, canonicalizing first so
/// relative single-component paths (e.g. `.gitignore`) don't yield an empty
/// parent — `Path::new("foo").parent()` returns `Some("")` not `None`, which
/// `Repository::discover` rejects.
fn open_repo_for(path: &Path) -> Result<(Repository, std::path::PathBuf), git2::Error> {
    let canon_path = path
        .canonicalize()
        .map_err(|e| git2::Error::from_str(&e.to_string()))?;
    let parent = canon_path.parent().unwrap_or_else(|| Path::new("."));
    let repo = Repository::discover(parent)?;
    let rel = {
        let workdir = repo
            .workdir()
            .ok_or_else(|| git2::Error::from_str("bare repo has no workdir"))?;
        canon_path
            .strip_prefix(
                workdir
                    .canonicalize()
                    .map_err(|e| git2::Error::from_str(&e.to_string()))?,
            )
            .map_err(|_| git2::Error::from_str("path outside repo workdir"))?
            .to_path_buf()
    };
    Ok((repo, rel))
}

/// The blob for `rel` in the HEAD tree, or `None` when there is no HEAD
/// (unborn branch / empty repo) or the path is not tracked in HEAD.
fn head_blob<'r>(repo: &'r Repository, rel: &Path) -> Result<Option<git2::Blob<'r>>, git2::Error> {
    let head = match repo.head() {
        Ok(h) => h,
        Err(e) if e.code() == ErrorCode::UnbornBranch || e.code() == ErrorCode::NotFound => {
            return Ok(None);
        }
        Err(e) => return Err(e),
    };
    let tree = head.peel_to_tree()?;
    match tree.get_path(rel) {
        Ok(entry) => Ok(Some(repo.find_blob(entry.id())?)),
        Err(e) if e.code() == ErrorCode::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// The blob for `rel` in the index (stage 0), or `None` when the path has no
/// index entry (untracked, or a conflict with no stage-0 entry).
fn index_blob<'r>(repo: &'r Repository, rel: &Path) -> Result<Option<git2::Blob<'r>>, git2::Error> {
    let index = repo.index()?;
    match index.get_path(rel, 0) {
        Some(entry) => Ok(Some(repo.find_blob(entry.id)?)),
        None => Ok(None),
    }
}
