//! Explorer and file-level git status queries.

use std::path::Path;

use git2::{
    ErrorCode,
    Repository,
    StatusOptions,
};

use super::open_repo_for;

// ── Explorer git status ────────────────────────────────────────────────────────

/// Coarse git status for a single file in the explorer tree.
///
/// Only one status is assigned per path; the precedence (checked in order
/// when multiple flags are set) is: Modified > Staged > Untracked > Deleted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExplorerGit {
    /// Worktree-modified or type-changed (not yet staged).
    Modified,
    /// Staged in the index (new, modified, renamed, or type-changed).
    Staged,
    /// New file in the worktree not tracked by git.
    Untracked,
    /// File deleted from worktree or index but not yet committed.
    Deleted,
}

/// Build a map of **absolute path → [`ExplorerGit`]** for all dirty paths
/// under `root`.
///
/// Returns an empty map when `root` is not inside a git repository (the gate
/// — no git2 calls are made after `Repository::discover` fails) or the repo
/// has no workdir (bare repo).
pub fn explorer_status_map(
    root: &Path,
) -> std::collections::HashMap<std::path::PathBuf, ExplorerGit> {
    try_explorer_status_map(root).unwrap_or_default()
}

fn try_explorer_status_map(
    root: &Path,
) -> Result<std::collections::HashMap<std::path::PathBuf, ExplorerGit>, git2::Error> {
    let repo = Repository::discover(root)?;
    let workdir = match repo.workdir() {
        Some(w) => workdir_spelled_like(w, root),
        None => return Ok(std::collections::HashMap::new()), // bare repo
    };

    let mut opts = StatusOptions::new();
    opts.include_untracked(true)
        .recurse_untracked_dirs(true)
        .include_ignored(false);

    let statuses = repo.statuses(Some(&mut opts))?;
    let mut map = std::collections::HashMap::new();

    for entry in statuses.iter() {
        let rel = match entry.path() {
            Ok(p) => std::path::PathBuf::from(p),
            Err(_) => continue, // non-UTF-8 path — skip
        };
        let abs = workdir.join(&rel);
        let flags = entry.status();

        let kind = if flags.intersects(git2::Status::WT_DELETED | git2::Status::INDEX_DELETED)
            && !flags.intersects(
                git2::Status::WT_MODIFIED
                    | git2::Status::WT_TYPECHANGE
                    | git2::Status::WT_NEW
                    | git2::Status::INDEX_NEW
                    | git2::Status::INDEX_MODIFIED
                    | git2::Status::INDEX_TYPECHANGE
                    | git2::Status::INDEX_RENAMED,
            ) {
            // Pure deletion with no higher-precedence flag.
            ExplorerGit::Deleted
        } else if flags.intersects(git2::Status::WT_MODIFIED | git2::Status::WT_TYPECHANGE) {
            ExplorerGit::Modified
        } else if flags.contains(git2::Status::WT_NEW) {
            ExplorerGit::Untracked
        } else if flags.intersects(
            git2::Status::INDEX_NEW
                | git2::Status::INDEX_MODIFIED
                | git2::Status::INDEX_TYPECHANGE
                | git2::Status::INDEX_RENAMED,
        ) {
            ExplorerGit::Staged
        } else if flags.intersects(git2::Status::WT_DELETED | git2::Status::INDEX_DELETED) {
            // Deletion alongside a higher-priority flag already handled above;
            // reaching here means deletion is the only flag.
            ExplorerGit::Deleted
        } else {
            continue; // CURRENT / clean — skip
        };

        map.insert(abs, kind);
    }

    Ok(map)
}

/// Return the key [`explorer_status_map`]`(root)` uses for `path`, or `None`
/// when `path` is not inside a git repo or resolving fails.
///
/// Reuses [`open_repo_for`] and spells the workdir the same way, so overlay
/// entries merge into the base map without key mismatches.
pub fn explorer_key_for(path: &Path, root: &Path) -> Option<std::path::PathBuf> {
    let (repo, rel) = open_repo_for(path).ok()?;
    let workdir = repo.workdir()?;
    Some(workdir_spelled_like(workdir, root).join(rel))
}

/// git2's workdir, spelled as the matching ancestor of `root` when `root` is
/// inside it.
///
/// git2 reports the workdir in its own form, while the explorer builds its
/// node paths from `root` as the cwd spelled it. On Windows the two differ
/// whenever a component of the cwd is an 8.3 short name (`C:\Users\RUNNER~1`,
/// common under `%TEMP%`), so keys built from git2's form never matched a
/// node and every file lost its git status. The answer is checked by
/// canonicalizing it, so a `root` that does not line up (relative, `..`)
/// falls back to git2's form rather than producing a wrong key.
fn workdir_spelled_like(workdir: &Path, root: &Path) -> std::path::PathBuf {
    let spelled = (|| {
        let canon_workdir = workdir.canonicalize().ok()?;
        let canon_root = root.canonicalize().ok()?;
        let depth = canon_root
            .strip_prefix(&canon_workdir)
            .ok()?
            .components()
            .count();
        let candidate = root.ancestors().nth(depth)?;
        (candidate.canonicalize().ok()? == canon_workdir).then(|| candidate.to_path_buf())
    })();
    spelled.unwrap_or_else(|| workdir.to_path_buf())
}

/// Returns `true` when `path` (or its parent directory) is inside a git
/// repository. Used to gate per-keystroke git-sign jobs: when `false`, no
/// `Repository::statuses` / diff calls are made.
///
/// The result is cheap enough to compute once and cache on [`BufferSlot`].
pub fn path_in_repo(path: &Path) -> bool {
    let Ok(canon) = path.canonicalize() else {
        return false;
    };
    let parent = canon.parent().unwrap_or_else(|| Path::new("."));
    Repository::discover(parent).is_ok()
}

/// `true` when the file exists in a git workdir but isn't present in
/// the HEAD tree (newly created, never committed). Drives the
/// `[Untracked]` status-line tag — distinct from the diff-changes path
/// which returns empty for untracked files (no per-line `+` flood).
pub fn is_untracked(path: &Path) -> bool {
    try_is_untracked(path).unwrap_or(false)
}

fn try_is_untracked(path: &Path) -> Result<bool, git2::Error> {
    let canon_path = path
        .canonicalize()
        .map_err(|e| git2::Error::from_str(&e.to_string()))?;
    let parent = canon_path.parent().unwrap_or_else(|| Path::new("."));
    let repo = Repository::discover(parent)?;
    let workdir = repo
        .workdir()
        .ok_or_else(|| git2::Error::from_str("bare repo has no workdir"))?;
    let rel = canon_path
        .strip_prefix(
            workdir
                .canonicalize()
                .map_err(|e| git2::Error::from_str(&e.to_string()))?,
        )
        .map_err(|_| git2::Error::from_str("path outside repo workdir"))?;
    let head = match repo.head() {
        Ok(h) => h,
        Err(e) if e.code() == ErrorCode::UnbornBranch || e.code() == ErrorCode::NotFound => {
            return Ok(true);
        }
        Err(e) => return Err(e),
    };
    let tree = head.peel_to_tree()?;
    match tree.get_path(rel) {
        Ok(_) => Ok(false),
        Err(e) if e.code() == ErrorCode::NotFound => Ok(true),
        Err(e) => Err(e),
    }
}
