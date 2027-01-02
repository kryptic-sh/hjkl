//! Subprocess git commands for path staging, discard, commits and stashes.

use std::ffi::{
    OsStr,
    OsString,
};
use std::path::Path;
use std::process::Command;

use super::open_repo_for;
use super::process::git_command;

// ---------------------------------------------------------------------------
// Explorer git path operations (#Phase2a) — stage / unstage / discard / root.
// ---------------------------------------------------------------------------

/// Return the git workdir root for `path`, or `None` when `path` is not inside
/// a repository or the repo is bare.
///
/// This is the directory that should be passed as the `-C` argument to
/// `git -C <root> …` commands so they operate in the correct repo context.
pub fn repo_root(path: &Path) -> Option<std::path::PathBuf> {
    let (repo, _rel) = open_repo_for(path).ok()?;
    repo.workdir().map(|w| w.to_path_buf())
}

/// The variables that change how `git` reads a pathspec. They are cleared for
/// a command on a path: an inherited `GIT_LITERAL_PATHSPECS` turns the magic
/// of [`run_git_path_cmd`] into part of the name, and `GIT_ICASE_PATHSPECS`
/// widens it to names that differ in case.
const PATHSPEC_VARS: [&str; 4] = [
    "GIT_LITERAL_PATHSPECS",
    "GIT_GLOB_PATHSPECS",
    "GIT_NOGLOB_PATHSPECS",
    "GIT_ICASE_PATHSPECS",
];

/// Run `git -C <root> <args...> :(literal)<path>`: the command acts on the file
/// or directory of that name, whatever characters the name has. Callers put
/// the `--` separator at the end of `args`.
///
/// The magic is per pathspec, unlike `--literal-pathspecs`, which hooks and
/// filters would inherit and read their own patterns by.
///
/// An empty `path` is refused: behind the magic it matches the whole tree.
///
/// The path is not routed through `Path::to_str`: a non-UTF-8 path has no
/// `&str` form, and `Command::arg` passes the raw bytes on.
fn run_git_path_cmd(root: &Path, args: &[&str], path: &Path) -> Result<(), String> {
    if path.as_os_str().is_empty() {
        return Err("empty path".to_string());
    }
    let mut pathspec = OsString::from(":(literal)");
    pathspec.push(path);
    run_git_cmd(path_command(), root, args, &pathspec)
}

/// The `git` command of [`run_git_path_cmd`]: [`git_command`] without the
/// [`PATHSPEC_VARS`].
pub(super) fn path_command() -> Command {
    let mut command = git_command();
    for name in PATHSPEC_VARS {
        command.env_remove(name);
    }
    command
}

/// Run `git -C <root> <args...> <last>` on `command`, with no stdin.
///
/// Returns `Ok(())` on exit-code 0 and `Err(stderr)` otherwise.
fn run_git_cmd(
    mut command: Command,
    root: &Path,
    args: &[&str],
    last: &OsStr,
) -> Result<(), String> {
    use std::process::Stdio;

    let out = command
        .arg("-C")
        .arg(root)
        .args(args)
        .arg(last)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("could not run git: {e}"))?;

    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// Stage `path` into the git index (`git -C <root> add -- :(literal)<path>`).
/// An empty `path` is refused.
///
/// Works for files, directories (stages all changes recursively), new
/// (untracked) files, and deletions. `root` should come from [`repo_root`].
pub fn stage_path(root: &Path, path: &Path) -> Result<(), String> {
    run_git_path_cmd(root, &["add", "--"], path)
}

/// Unstage `path` from the index
/// (`git -C <root> reset -q -- :(literal)<path>`). An empty `path` is refused.
///
/// Works with or without a HEAD commit (unborn branch). Does not touch
/// the worktree — staged changes return to worktree-modified status.
pub fn unstage_path(root: &Path, path: &Path) -> Result<(), String> {
    run_git_path_cmd(root, &["reset", "-q", "--"], path)
}

/// Discard worktree changes to `path`
/// (`git -C <root> checkout -- :(literal)<path>`). An empty `path` is refused.
///
/// Restores the file(s) from the index (or HEAD when the index matches HEAD).
/// Untracked files are never touched by this operation. For directories the
/// checkout is recursive over all tracked descendants.
pub fn discard_path(root: &Path, path: &Path) -> Result<(), String> {
    run_git_path_cmd(root, &["checkout", "--"], path)
}

// ---------------------------------------------------------------------------
// Stash picker.
// ---------------------------------------------------------------------------

/// Apply the stash whose commit is `commit`, and leave it in the list
/// (`git -C <root> stash apply <commit>`).
///
/// # Errors
///
/// What git wrote to stderr when it did not apply the whole stash, which is
/// empty for a plain conflict, or why git could not be run. The working tree
/// may have been written to even then.
pub fn stash_apply(root: &Path, commit: git2::Oid) -> Result<(), String> {
    let id = commit.to_string();
    run_git_cmd(git_command(), root, &["stash", "apply"], OsStr::new(&id))
}

/// Drop the stash at `index` in the list (`git -C <root> stash drop
/// refs/stash@{<index>}`). git takes no commit id here, so the caller looks the
/// index up right before.
///
/// # Errors
///
/// What git wrote to stderr, or why git could not be run.
pub fn stash_drop(root: &Path, index: usize) -> Result<(), String> {
    // Spelled out: beside a branch named `stash`, git refuses `stash@{n}`.
    let entry = format!("refs/stash@{{{index}}}");
    run_git_cmd(git_command(), root, &["stash", "drop"], OsStr::new(&entry))
}

// ---------------------------------------------------------------------------
// Commit flow (Phase 2b) — gc keybinding.
// ---------------------------------------------------------------------------

/// Run `git -C <root> commit --cleanup=strip -F <msg_file>`.
///
/// On success returns `Ok(stdout trimmed)` (e.g. `"[main 1a2b3c4] feat: x"`).
/// On non-zero exit returns `Err(stderr trimmed)`, falling back to stdout when
/// stderr is empty (git sometimes writes the abort message to stdout).
pub fn commit_with_file(root: &Path, msg_file: &Path) -> Result<String, String> {
    use std::process::Stdio;

    let out = git_command()
        .arg("-C")
        .arg(root)
        .arg("commit")
        .arg("--cleanup=strip")
        .arg("-F")
        .arg(msg_file)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("could not run git: {e}"))?;

    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        Err(if !stderr.is_empty() { stderr } else { stdout })
    }
}

/// Resolve the absolute path to `COMMIT_EDITMSG` inside the git dir for `root`.
///
/// A `.git` file (linked worktree, separate git dir) is followed. Returns
/// `None` when not in a repo.
///
/// libgit2 answers rather than `git rev-parse`, whose output would have to be
/// parsed back into a path.
pub fn commit_edit_path(root: &Path) -> Option<std::path::PathBuf> {
    let repo = git2::Repository::discover(root).ok()?;
    Some(repo.path().join("COMMIT_EDITMSG"))
}

/// Build the initial commit message template written to `COMMIT_EDITMSG`.
///
/// First line is empty (cursor lands here for the commit subject), followed by
/// a standard comment block, then the output of `git status --short --branch`
/// with each line prefixed by `# `. If the status command fails the section is
/// omitted. Trailing newline included.
pub fn commit_template(root: &Path) -> String {
    use std::process::Stdio;

    let mut out = String::new();
    out.push('\n');
    out.push_str("# Please enter the commit message for your changes. Lines starting\n");
    out.push_str("# with '#' will be ignored, and an empty message aborts the commit.\n");
    out.push_str("#\n");

    if let Ok(status_out) = git_command()
        .arg("-C")
        .arg(root)
        .arg("status")
        .arg("--short")
        .arg("--branch")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        && status_out.status.success()
    {
        let text = String::from_utf8_lossy(&status_out.stdout);
        for line in text.lines() {
            out.push_str("# ");
            out.push_str(line);
            out.push('\n');
        }
    }

    out
}
