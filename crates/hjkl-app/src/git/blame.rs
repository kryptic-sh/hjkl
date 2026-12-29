//! Per-line git blame attribution and commit message lookup.

use std::path::Path;

use git2::{
    BlameOptions,
    ErrorCode,
    Repository,
};

use super::open_repo_for;

// ---------------------------------------------------------------------------
// Blame (#202) — per-line attribution.
// ---------------------------------------------------------------------------

/// One line's git blame attribution. `commit` is the short (7-char) hash;
/// for an uncommitted (locally-modified, not yet committed) line, `is_uncommitted`
/// is true and the other fields carry placeholder values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlameInfo {
    pub commit: String,  // short hash, or "0000000" when uncommitted
    pub author: String,  // author name, or "You" when uncommitted
    pub time_unix: i64,  // author time (unix seconds), 0 when uncommitted
    pub summary: String, // commit summary line, or "Not Committed Yet"
    pub is_uncommitted: bool,
}

/// Convert a [`git2::BlameHunk`] to a [`BlameInfo`], looking up the commit
/// summary from `repo` when the hunk is committed.
fn hunk_to_info(repo: &Repository, hunk: &git2::BlameHunk<'_>) -> BlameInfo {
    let oid = hunk.final_commit_id();
    if oid.is_zero() {
        return BlameInfo {
            commit: "0000000".into(),
            author: "You".into(),
            time_unix: 0,
            summary: "Not Committed Yet".into(),
            is_uncommitted: true,
        };
    }
    let short = oid.to_string();
    let short = short[..7.min(short.len())].to_owned();
    let author = hunk
        .final_signature()
        .and_then(|s| s.name().ok().map(str::to_owned))
        .unwrap_or_else(|| "unknown".into());
    let time_unix = hunk.final_signature().map_or(0, |s| s.when().seconds());
    let summary = repo
        .find_commit(oid)
        .ok()
        .and_then(|c| c.summary().ok().flatten().map(str::to_owned))
        .unwrap_or_default();
    BlameInfo {
        commit: short,
        author,
        time_unix,
        summary,
        is_uncommitted: false,
    }
}

/// Blame a single line of a file, accounting for in-memory (unsaved) edits.
///
/// `row` is 0-based (editor convention). Returns `None` when the file is
/// outside a repo, has no HEAD, is untracked, or `row` is out of range.
pub fn blame_line(path: &Path, row: usize, current: &[u8]) -> Option<BlameInfo> {
    try_blame_line(path, row, current).ok().flatten()
}

fn try_blame_line(
    path: &Path,
    row: usize,
    current: &[u8],
) -> Result<Option<BlameInfo>, git2::Error> {
    let (repo, rel) = open_repo_for(path)?;
    // Guard no-HEAD (unborn branch / not found).
    match repo.head() {
        Ok(_) => {}
        Err(e) if e.code() == ErrorCode::UnbornBranch || e.code() == ErrorCode::NotFound => {
            return Ok(None);
        }
        Err(e) => return Err(e),
    }
    let mut opts = BlameOptions::new();
    let blame = repo.blame_file(&rel, Some(&mut opts))?;
    let blame = blame.blame_buffer(current)?;
    let Some(hunk) = blame.get_line(row + 1) else {
        return Ok(None);
    };
    Ok(Some(hunk_to_info(&repo, &hunk)))
}

/// Blame every line of the in-memory buffer for `path`.
///
/// Returns a `Vec` with one entry per line; entries are `None` only when
/// `get_line` yields nothing for that row (shouldn't happen in practice).
/// Out-of-repo / no-HEAD / untracked files return an empty `Vec`.
pub fn blame_file_all(path: &Path, current: &[u8]) -> Vec<Option<BlameInfo>> {
    try_blame_all(path, current).unwrap_or_default()
}

fn try_blame_all(path: &Path, current: &[u8]) -> Result<Vec<Option<BlameInfo>>, git2::Error> {
    let (repo, rel) = open_repo_for(path)?;
    match repo.head() {
        Ok(_) => {}
        Err(e) if e.code() == ErrorCode::UnbornBranch || e.code() == ErrorCode::NotFound => {
            return Ok(Vec::new());
        }
        Err(e) => return Err(e),
    }
    let mut opts = BlameOptions::new();
    let blame = repo.blame_file(&rel, Some(&mut opts))?;
    let blame = blame.blame_buffer(current)?;

    // Count lines: split on '\n', drop trailing empty entry if buffer ends with '\n'.
    let line_count = {
        let parts = current.split(|&b| b == b'\n');
        let count = parts.count();
        if current.ends_with(b"\n") && count > 0 {
            count - 1
        } else {
            count
        }
    };

    let mut result = Vec::with_capacity(line_count);
    for row in 0..line_count {
        let entry = blame.get_line(row + 1).map(|h| hunk_to_info(&repo, &h));
        result.push(entry);
    }
    Ok(result)
}

/// Full commit message for `short_hash` (resolved against the repo containing
/// `path`). Returns `None` when the repo can't be opened, the hash doesn't
/// resolve, or the commit has no message. Used by the blame-column hover popup.
pub fn commit_message(path: &Path, short_hash: &str) -> Option<String> {
    try_commit_message(path, short_hash).ok().flatten()
}

fn try_commit_message(path: &Path, short_hash: &str) -> Result<Option<String>, git2::Error> {
    let (repo, _rel) = open_repo_for(path)?;
    let commit = repo.revparse_single(short_hash)?.peel_to_commit()?;
    Ok(commit.message().ok().map(|m| m.trim_end().to_string()))
}
