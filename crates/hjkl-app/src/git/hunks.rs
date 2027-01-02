//! Diff hunk extraction and index/worktree stage, unstage, and revert.

use std::path::Path;

use git2::{
    DiffOptions,
    ErrorCode,
    Patch,
    Repository,
};

use super::process::git_command;
use super::{
    head_blob,
    index_blob,
    open_repo_for,
};

// ---------------------------------------------------------------------------
// Hunk model (#115) — group the diff into stage/revert/preview units.
// ---------------------------------------------------------------------------

/// One contiguous diff hunk between the HEAD blob and the current buffer.
///
/// Coordinates are git unified-diff convention (1-based; a zero-length side
/// uses the count as its start so `-0,0` never appears mid-file). `body` is the
/// ready-to-apply patch body (` `/`-`/`+` lines, each `\n`-terminated); `header`
/// is the matching `@@ -a,b +c,d @@` line. Together with a one-line
/// `diff --git` preamble these form a patch `git apply` accepts (Phase 2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hunk {
    pub old_start: usize,
    pub old_lines: usize,
    pub new_start: usize,
    pub new_lines: usize,
    pub header: String,
    pub body: String,
}

impl Hunk {
    /// 0-based inclusive current-buffer row range this hunk covers. A pure
    /// deletion (`new_lines == 0`) collapses to the single row the deletion
    /// sign sits on — matching [`GitChangeKind::Delete`](super::GitChangeKind::Delete) placement.
    pub fn new_row_range(&self) -> std::ops::RangeInclusive<usize> {
        if self.new_lines == 0 {
            let row = self.new_start.saturating_sub(1);
            row..=row
        } else {
            let start = self.new_start - 1;
            start..=start + self.new_lines - 1
        }
    }
}

/// Compute hunks for `path` against its HEAD blob, comparing against `current`
/// (the editor's in-memory bytes). Errors / out-of-repo / untracked / no HEAD
/// blob all yield an empty `Vec`, exactly like [`changes_for_bytes`](super::changes_for_bytes).
pub fn hunks_for_bytes(path: &Path, current: &[u8]) -> Vec<Hunk> {
    try_hunks_with_bytes(path, current).unwrap_or_default()
}

fn try_hunks_with_bytes(path: &Path, current: &[u8]) -> Result<Vec<Hunk>, git2::Error> {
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
        .map_err(|_| git2::Error::from_str("path outside repo workdir"))?
        .to_path_buf();

    let head = match repo.head() {
        Ok(h) => h,
        Err(e) if e.code() == ErrorCode::UnbornBranch || e.code() == ErrorCode::NotFound => {
            return Ok(Vec::new());
        }
        Err(e) => return Err(e),
    };
    let tree = head.peel_to_tree()?;
    let entry = match tree.get_path(&rel) {
        Ok(e) => e,
        Err(e) if e.code() == ErrorCode::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let blob = repo.find_blob(entry.id())?;

    // 3 lines of context — git's default, and what `git apply` expects.
    let mut opts = DiffOptions::new();
    opts.context_lines(3);
    let patch = Patch::from_blob_and_buffer(&blob, None, current, None, Some(&mut opts))?;

    Ok(hunks_from_patch(&patch))
}

/// Build [`Hunk`]s from a computed git2 [`Patch`]. Split out so the assembly
/// logic is reachable from tests without re-deriving the repo plumbing.
pub(super) fn hunks_from_patch(patch: &Patch) -> Vec<Hunk> {
    let mut hunks = Vec::new();
    for h in 0..patch.num_hunks() {
        let Ok((hunk, _)) = patch.hunk(h) else {
            continue;
        };
        let old_start = hunk.old_start() as usize;
        let old_lines = hunk.old_lines() as usize;
        let new_start = hunk.new_start() as usize;
        let new_lines = hunk.new_lines() as usize;

        let header = format!("@@ -{old_start},{old_lines} +{new_start},{new_lines} @@");

        let mut body = String::new();
        let n_lines = patch.num_lines_in_hunk(h).unwrap_or(0);
        for l in 0..n_lines {
            let Ok(line) = patch.line_in_hunk(h, l) else {
                continue;
            };
            // origin: ' ' context, '+' addition, '-' deletion. Other origins
            // (file headers, EOFNL markers) don't occur inside a hunk body.
            let origin = line.origin();
            if matches!(origin, ' ' | '+' | '-') {
                body.push(origin);
            }
            // Push content verbatim. Regular lines already carry their `\n`;
            // a no-trailing-newline line is newline-free and libgit2 emits the
            // `\ No newline at end of file` marker as a separate `>`/`<` line
            // whose content begins with `\n`. Forcing a trailing `\n` here
            // would make `git apply --cached` stage a blob that diverges from
            // the worktree at EOF.
            body.push_str(&String::from_utf8_lossy(line.content()));
        }

        hunks.push(Hunk {
            old_start,
            old_lines,
            new_start,
            new_lines,
            header,
            body,
        });
    }
    hunks
}

/// The hunk whose current-buffer row range contains `row` (0-based), if any.
/// Hunks are ordered and non-overlapping, so at most one matches.
pub fn hunk_at(hunks: &[Hunk], row: usize) -> Option<&Hunk> {
    hunks.iter().find(|h| h.new_row_range().contains(&row))
}

/// Unstaged hunks: index↔buffer (what `git add`/stage would move into the
/// index). When nothing is staged the index equals HEAD, so this is identical
/// to [`hunks_for_bytes`] (HEAD↔buffer). Use this for stage / revert / preview
/// of the change the user is actively editing, since the patch is relative to
/// the index and `git apply --cached` applies cleanly.
pub fn unstaged_hunks_for_bytes(path: &Path, current: &[u8]) -> Vec<Hunk> {
    try_unstaged_hunks(path, current).unwrap_or_default()
}

fn try_unstaged_hunks(path: &Path, current: &[u8]) -> Result<Vec<Hunk>, git2::Error> {
    let (repo, rel) = open_repo_for(path)?;
    let Some(head_blob) = head_blob(&repo, &rel)? else {
        return Ok(Vec::new());
    };
    let index_blob = index_blob(&repo, &rel)?;
    let old = index_blob.as_ref().unwrap_or(&head_blob);
    let mut opts = DiffOptions::new();
    opts.context_lines(3);
    let patch = Patch::from_blob_and_buffer(old, None, current, None, Some(&mut opts))?;
    Ok(hunks_from_patch(&patch))
}

/// Staged hunks: HEAD↔index (what is already staged and could be *unstaged*).
/// Empty when the index matches HEAD. Row ranges are in index coordinates;
/// when the staged region is unchanged in the buffer (the common case after
/// staging without further edits) those rows line up with buffer rows.
pub fn staged_hunks_for_path(path: &Path) -> Vec<Hunk> {
    try_staged_hunks(path).unwrap_or_default()
}

fn try_staged_hunks(path: &Path) -> Result<Vec<Hunk>, git2::Error> {
    let (repo, rel) = open_repo_for(path)?;
    let Some(head_blob) = head_blob(&repo, &rel)? else {
        return Ok(Vec::new());
    };
    let Some(index_blob) = index_blob(&repo, &rel)? else {
        return Ok(Vec::new());
    };
    if index_blob.id() == head_blob.id() {
        return Ok(Vec::new());
    }
    let mut opts = DiffOptions::new();
    opts.context_lines(3);
    let patch = Patch::from_blobs(&head_blob, None, &index_blob, None, Some(&mut opts))?;
    Ok(hunks_from_patch(&patch))
}

// ---------------------------------------------------------------------------
// Hunk stage / revert (#115 Phase 2) — mutate the index / worktree.
// ---------------------------------------------------------------------------

/// Outcome of a stage / revert attempt.
#[derive(Debug)]
pub enum HunkApplyError {
    /// `path` is not inside a git repository.
    NotInRepo,
    /// The repo path could not be turned into a workdir-relative path.
    PathResolution,
    /// The hunk holds U+FFFD, which stands in [`Hunk::body`] for bytes that
    /// are not UTF-8, so applying it could write the character in their place.
    /// A file that really holds U+FFFD there is refused too.
    NotUtf8,
    /// `git apply` ran but rejected the patch (stderr captured).
    ApplyFailed(String),
    /// Spawning `git` failed (not installed / I/O error).
    Spawn(String),
}

impl std::fmt::Display for HunkApplyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotInRepo => write!(f, "not in a git repository"),
            Self::PathResolution => write!(f, "could not resolve path within repo"),
            Self::NotUtf8 => write!(
                f,
                "the hunk has U+FFFD or bytes that are not UTF-8: \
                 stage, unstage or discard the whole file"
            ),
            Self::ApplyFailed(e) => write!(f, "git apply failed: {e}"),
            Self::Spawn(e) => write!(f, "could not run git: {e}"),
        }
    }
}

impl std::error::Error for HunkApplyError {}

/// Build a complete patch (with `diff --git` preamble) for `hunk` on the
/// workdir-relative path `rel`, suitable for `git apply`.
///
/// `git apply` needs the `a/`,`b/` path headers to know which file the hunk
/// targets; the `@@` header + body come straight from [`Hunk`]. The names are
/// always quoted, so that no byte of one is read as part of the patch.
pub(super) fn build_patch(rel: &Path, hunk: &Hunk) -> String {
    // Git paths always use `/`. `rel` comes from a native path, which on
    // Windows is `src\main.rs`, and `git apply` takes a backslash literally —
    // staging a hunk in any subdirectory failed there.
    let p = rel
        .components()
        .map(|c| escape_name(c.as_os_str().as_encoded_bytes()))
        .collect::<Vec<_>>()
        .join("/");
    format!(
        "diff --git \"a/{p}\" \"b/{p}\"\n--- \"a/{p}\"\n+++ \"b/{p}\"\n{}\n{}",
        hunk.header, hunk.body
    )
}

/// `name` as it goes between the quotes of a quoted name in a patch: C style,
/// with an octal escape for every byte outside printable ASCII, which `git`
/// reads back as the same bytes.
fn escape_name(name: &[u8]) -> String {
    let mut out = String::with_capacity(name.len());
    for &byte in name {
        match byte {
            b'"' | b'\\' => {
                out.push('\\');
                out.push(char::from(byte));
            }
            b' '..=b'~' => out.push(char::from(byte)),
            _ => {
                out.push('\\');
                for shift in [6, 3, 0] {
                    out.push(char::from(b'0' + ((byte >> shift) & 7)));
                }
            }
        }
    }
    out
}

/// Resolve `path` to `(repo_workdir, workdir_relative_path)`.
fn resolve_in_repo(
    path: &Path,
) -> Result<(std::path::PathBuf, std::path::PathBuf), HunkApplyError> {
    let canon = path.canonicalize().map_err(|_| HunkApplyError::NotInRepo)?;
    let parent = canon.parent().unwrap_or_else(|| Path::new("."));
    let repo = Repository::discover(parent).map_err(|_| HunkApplyError::NotInRepo)?;
    let workdir = repo
        .workdir()
        .ok_or(HunkApplyError::NotInRepo)?
        .canonicalize()
        .map_err(|_| HunkApplyError::PathResolution)?;
    let rel = canon
        .strip_prefix(&workdir)
        .map_err(|_| HunkApplyError::PathResolution)?
        .to_path_buf();
    Ok((workdir, rel))
}

/// Apply the patch of `hunk` for `path` with `git <args>`, unless the hunk
/// does not hold the file's bytes ([`HunkApplyError::NotUtf8`]).
fn apply_hunk(path: &Path, hunk: &Hunk, args: &[&str]) -> Result<(), HunkApplyError> {
    if hunk.body.contains(char::REPLACEMENT_CHARACTER) {
        return Err(HunkApplyError::NotUtf8);
    }
    let (workdir, rel) = resolve_in_repo(path)?;
    run_git_apply(&workdir, args, &build_patch(&rel, hunk))
}

/// Stage `hunk` for `path` into the git index (`git apply --cached`).
///
/// Operates on the on-disk file's relationship to HEAD, so callers must ensure
/// the buffer is saved first (the hunk was computed from buffer bytes that must
/// match disk for the patch to apply cleanly).
pub fn stage_hunk(path: &Path, hunk: &Hunk) -> Result<(), HunkApplyError> {
    apply_hunk(path, hunk, &["apply", "--cached", "-"])
}

/// Revert `hunk` in the worktree (`git apply --reverse`), discarding that
/// change and restoring the index version of those lines on disk. Pair with an
/// unstaged hunk (index↔buffer) so the discard targets the index baseline.
pub fn revert_hunk(path: &Path, hunk: &Hunk) -> Result<(), HunkApplyError> {
    apply_hunk(path, hunk, &["apply", "--reverse", "-"])
}

/// Unstage `hunk` from the index (`git apply --cached --reverse`), moving that
/// change back out of the index toward HEAD. Pair with a staged hunk
/// (HEAD↔index). The worktree / buffer is untouched, so no save is required.
pub fn unstage_hunk(path: &Path, hunk: &Hunk) -> Result<(), HunkApplyError> {
    apply_hunk(path, hunk, &["apply", "--cached", "--reverse", "-"])
}

/// Run `git <args>` in `cwd`, feeding `patch` on stdin.
fn run_git_apply(cwd: &Path, args: &[&str], patch: &str) -> Result<(), HunkApplyError> {
    use std::io::Write;
    use std::process::Stdio;

    let mut child = git_command()
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| HunkApplyError::Spawn(e.to_string()))?;

    child
        .stdin
        .as_mut()
        .ok_or_else(|| HunkApplyError::Spawn("no stdin".into()))?
        .write_all(patch.as_bytes())
        .map_err(|e| HunkApplyError::Spawn(e.to_string()))?;

    let out = child
        .wait_with_output()
        .map_err(|e| HunkApplyError::Spawn(e.to_string()))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(HunkApplyError::ApplyFailed(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ))
    }
}
