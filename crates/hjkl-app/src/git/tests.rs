//! Unit and integration tests for git operations.

use std::ffi::OsString;
use std::process::Command;

use git2::{
    DiffOptions,
    Patch,
};
use tempfile::TempDir;

use super::commands::path_command;
use super::hunks::{
    build_patch,
    hunks_from_patch,
};
use super::process::git_command;
use super::*;

#[test]
fn hunks_preserve_no_trailing_newline() {
    let mut opts = DiffOptions::new();
    opts.context_lines(3);
    // Old "a\nb" (no trailing newline) → new "a\nc" (no trailing newline):
    // the last line changed without gaining a newline.
    let patch = Patch::from_buffers(b"a\nb", None, b"a\nc", None, Some(&mut opts)).unwrap();
    let hunks = hunks_from_patch(&patch);
    assert_eq!(hunks.len(), 1);
    assert_eq!(
        hunks[0].body,
        " a\n-b\n\\ No newline at end of file\n+c\n\\ No newline at end of file\n"
    );
}

// ── ExplorerGit / path_in_repo ──────────────────────────────────────────

#[test]
fn explorer_key_for_non_repo_returns_none() {
    // A plain temp directory (no git repo) must yield None.
    let tmp = TempDir::new_in(std::env::temp_dir()).unwrap();
    let f = tmp.path().join("loose.txt");
    std::fs::write(&f, "hello\n").unwrap();
    assert!(
        explorer_key_for(&f, tmp.path()).is_none(),
        "expected None for file outside any repo; got {:?}",
        explorer_key_for(&f, tmp.path())
    );
}

#[test]
fn explorer_key_for_matches_status_map_key() {
    // In a real git repo, explorer_key_for of a modified file returns
    // the same key that explorer_status_map uses for that file.
    let tmp = TempDir::new_in(std::env::temp_dir()).unwrap();
    init_repo(tmp.path());

    let f = tmp.path().join("tracked.txt");
    std::fs::write(&f, "original\n").unwrap();
    git(tmp.path(), &["add", "tracked.txt"]);
    git(tmp.path(), &["commit", "-q", "-m", "init"]);

    // Modify on disk so it appears in explorer_status_map.
    std::fs::write(&f, "modified\n").unwrap();

    let status_map = explorer_status_map(tmp.path());
    // The status map must contain the file's key.
    assert!(
        !status_map.is_empty(),
        "status map must be non-empty after edit"
    );

    let key = explorer_key_for(&f, tmp.path());
    assert!(
        key.is_some(),
        "explorer_key_for must return Some inside a repo"
    );
    let key = key.unwrap();
    assert!(
        status_map.contains_key(&key),
        "explorer_key_for key {key:?} must appear in explorer_status_map; map keys: {:?}",
        status_map.keys().collect::<Vec<_>>()
    );
}

/// A root spelled differently from git2's workdir — here through a
/// symlink; on Windows, an 8.3 short name — still gets keys in its own
/// spelling, the one the explorer builds node paths from.
#[cfg(unix)]
#[test]
fn status_map_keys_follow_the_roots_spelling() {
    let tmp = TempDir::new_in(std::env::temp_dir()).unwrap();
    let repo = tmp.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    init_repo(&repo);
    std::fs::write(repo.join("tracked.txt"), "original\n").unwrap();
    git(&repo, &["add", "tracked.txt"]);
    git(&repo, &["commit", "-q", "-m", "init"]);
    std::fs::write(repo.join("tracked.txt"), "modified\n").unwrap();
    let link = tmp.path().join("link");
    std::os::unix::fs::symlink(&repo, &link).unwrap();

    let key = link.join("tracked.txt");
    let map = explorer_status_map(&link);
    assert_eq!(map.get(&key), Some(&ExplorerGit::Modified), "{map:?}");
    assert_eq!(explorer_key_for(&key, &link), Some(key));
}

#[test]
fn explorer_status_map_non_repo_returns_empty() {
    // A plain temp directory (no git repo) must return an empty map —
    // this is the no-repo gate.
    let tmp = TempDir::new_in(std::env::temp_dir()).unwrap();
    let map = explorer_status_map(tmp.path());
    assert!(
        map.is_empty(),
        "expected empty map for non-repo dir; got {map:?}"
    );
}

#[test]
fn path_in_repo_non_repo_returns_false() {
    let tmp = TempDir::new_in(std::env::temp_dir()).unwrap();
    let f = tmp.path().join("loose.txt");
    std::fs::write(&f, "hello\n").unwrap();
    assert!(!path_in_repo(&f), "path outside any repo must return false");
}

#[test]
fn explorer_status_map_classifies_files() {
    let tmp = TempDir::new_in(std::env::temp_dir()).unwrap();
    init_repo(tmp.path());

    // committed file — will be modified
    let committed = tmp.path().join("committed.txt");
    std::fs::write(&committed, "original\n").unwrap();
    git(tmp.path(), &["add", "committed.txt"]);
    git(tmp.path(), &["commit", "-q", "-m", "init"]);

    // modify the committed file (worktree change)
    std::fs::write(&committed, "changed\n").unwrap();

    // untracked file
    let untracked = tmp.path().join("untracked.txt");
    std::fs::write(&untracked, "new\n").unwrap();

    // staged new file
    let staged = tmp.path().join("staged.txt");
    std::fs::write(&staged, "staged\n").unwrap();
    git(tmp.path(), &["add", "staged.txt"]);

    let map = explorer_status_map(tmp.path());

    // Look up by file name, not absolute path: `explorer_status_map` keys on
    // git2's `workdir` form, which is canonicalized (macOS `/var`→`/private`,
    // Windows separators/UNC) and so won't equal a raw `tmp.path().join(...)`.
    let _ = (&committed, &untracked, &staged);
    let by_name = |name: &str| -> Option<ExplorerGit> {
        map.iter()
            .find_map(|(p, s)| (p.file_name().and_then(|n| n.to_str()) == Some(name)).then_some(*s))
    };
    assert_eq!(
        by_name("committed.txt"),
        Some(ExplorerGit::Modified),
        "worktree-modified file must be Modified; map: {map:?}"
    );
    assert_eq!(
        by_name("untracked.txt"),
        Some(ExplorerGit::Untracked),
        "new untracked file must be Untracked; map: {map:?}"
    );
    assert_eq!(
        by_name("staged.txt"),
        Some(ExplorerGit::Staged),
        "index-added file must be Staged; map: {map:?}"
    );
}

#[test]
fn path_in_repo_returns_true_inside_repo() {
    let tmp = TempDir::new_in(std::env::temp_dir()).unwrap();
    init_repo(tmp.path());
    let f = tmp.path().join("file.txt");
    std::fs::write(&f, "hello\n").unwrap();
    assert!(path_in_repo(&f), "file inside a repo must return true");
}

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "test")
        .env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "test")
        .env("GIT_COMMITTER_EMAIL", "test@example.com")
        .output()
        .expect("git command");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// `git init` a throwaway repo whose line-ending behaviour does not depend
/// on whoever's git config the run inherits.
///
/// This is what the "#115 flake" actually was, and it is not a race: the
/// `windows-latest` image ships Git for Windows with `core.autocrlf=true`,
/// and `git apply` honours it when it writes the worktree, so
/// `revert_hunk_restores_worktree` read back `a\r\nb\r\nc\r\n` against a
/// byte-exact `a\nb\nc\n` and failed every time. It reproduces on Linux
/// with `GIT_CONFIG_GLOBAL` pointing at a config containing
/// `[core] autocrlf = true`; without that, 65 consecutive runs of the
/// then-ignored tests (2026-09-16, 40 under `cargo nextest -j 8` and 25
/// under `cargo test --test-threads=16`) never failed once. Deterministic
/// environment dependence, not nondeterminism.
///
/// Repo-local config outranks the user's global and system config, and
/// `$GIT_DIR/info/attributes` outranks every config file, so both the `git`
/// this module spawns and the one [`run_git_apply`] spawns see neutral
/// settings — without this test binary mutating process-global environment,
/// which would reach every other test thread.
fn init_repo(dir: &Path) {
    git(dir, &["init", "-q", "-b", "main"]);
    git(dir, &["config", "core.autocrlf", "false"]);
    git(dir, &["config", "core.eol", "lf"]);
    // A developer's global `core.hooksPath` (husky, pre-commit, gitleaks)
    // otherwise runs on these commits and can refuse them, and a global
    // `commit.gpgsign` asks for a key that CI does not have.
    let no_hooks = dir.join(".git").join("empty-hooks");
    std::fs::create_dir_all(&no_hooks).expect("create empty hooks dir");
    git(dir, &["config", "core.hooksPath", ".git/empty-hooks"]);
    git(dir, &["config", "commit.gpgsign", "false"]);
    // `-text` disables end-of-line conversion outright, so a global
    // `core.attributesFile` marking `* text=auto` cannot reintroduce it.
    std::fs::write(
        dir.join(".git").join("info").join("attributes"),
        "* -text\n",
    )
    .expect("write .git/info/attributes");
}

#[test]
fn no_repo_returns_empty() {
    let tmp = TempDir::new().unwrap();
    let f = tmp.path().join("a.txt");
    std::fs::write(&f, "hello\n").unwrap();
    assert!(changes_for_bytes(&f, b"hello\n").is_empty());
}

#[test]
fn untracked_file_emits_no_changes() {
    // Untracked files no longer flood the gutter with `+`; the
    // `[Untracked]` status-line tag carries the signal instead.
    let tmp = TempDir::new().unwrap();
    init_repo(tmp.path());
    let f = tmp.path().join("u.txt");
    std::fs::write(&f, "a\nb\nc\n").unwrap();
    let bytes = std::fs::read(&f).unwrap();
    let changes = changes_for_bytes(&f, &bytes);
    assert!(changes.is_empty(), "expected no changes; got {changes:?}");
    assert!(is_untracked(&f), "expected is_untracked=true");
}

#[test]
fn modified_line_emits_modify() {
    let tmp = TempDir::new().unwrap();
    init_repo(tmp.path());
    let f = tmp.path().join("m.txt");
    std::fs::write(&f, "alpha\nbravo\ncharlie\n").unwrap();
    git(tmp.path(), &["add", "m.txt"]);
    git(tmp.path(), &["commit", "-q", "-m", "init"]);
    // Modify row 1.
    std::fs::write(&f, "alpha\nBRAVO\ncharlie\n").unwrap();
    let bytes = std::fs::read(&f).unwrap();
    let changes = changes_for_bytes(&f, &bytes);
    assert!(
        changes
            .iter()
            .any(|c| c.row == 1 && c.kind == GitChangeKind::Modify)
    );
}

#[test]
fn added_line_emits_add() {
    let tmp = TempDir::new().unwrap();
    init_repo(tmp.path());
    let f = tmp.path().join("a.txt");
    std::fs::write(&f, "alpha\nbravo\n").unwrap();
    git(tmp.path(), &["add", "a.txt"]);
    git(tmp.path(), &["commit", "-q", "-m", "init"]);
    std::fs::write(&f, "alpha\nbravo\nNEW\n").unwrap();
    let bytes = std::fs::read(&f).unwrap();
    let changes = changes_for_bytes(&f, &bytes);
    assert!(
        changes
            .iter()
            .any(|c| c.row == 2 && c.kind == GitChangeKind::Add)
    );
}

#[test]
fn modified_buffer_against_unchanged_disk_emits_changes() {
    // Tracked file unchanged on disk, but the editor's in-memory
    // buffer has unsaved edits. changes_for_bytes must compare
    // HEAD blob against the *provided bytes*, not disk.
    let tmp = TempDir::new().unwrap();
    init_repo(tmp.path());
    let f = tmp.path().join("app.rs");
    std::fs::write(&f, "alpha\nbravo\ncharlie\n").unwrap();
    git(tmp.path(), &["add", "app.rs"]);
    git(tmp.path(), &["commit", "-q", "-m", "init"]);
    // Disk content unchanged; pretend the editor has an unsaved edit.
    let in_memory = b"alpha\nBRAVO\ncharlie\n";
    let changes = changes_for_bytes(&f, in_memory);
    assert!(
        changes
            .iter()
            .any(|c| c.row == 1 && c.kind == GitChangeKind::Modify),
        "expected Modify on row 1 from in-memory diff; got {changes:?}"
    );
}

#[test]
fn deleted_line_emits_delete() {
    let tmp = TempDir::new().unwrap();
    init_repo(tmp.path());
    let f = tmp.path().join("d.txt");
    std::fs::write(&f, "alpha\nbravo\ncharlie\n").unwrap();
    git(tmp.path(), &["add", "d.txt"]);
    git(tmp.path(), &["commit", "-q", "-m", "init"]);
    // Delete row 1 ("bravo").
    std::fs::write(&f, "alpha\ncharlie\n").unwrap();
    let bytes = std::fs::read(&f).unwrap();
    let changes = changes_for_bytes(&f, &bytes);
    assert!(changes.iter().any(|c| c.kind == GitChangeKind::Delete));
}

// ── Hunk model (#115) ────────────────────────────────────────────────────

fn commit_file(tmp: &Path, name: &str, content: &str) -> std::path::PathBuf {
    let f = tmp.join(name);
    std::fs::write(&f, content).unwrap();
    git(tmp, &["add", name]);
    git(tmp, &["commit", "-q", "-m", "init"]);
    f
}

#[test]
fn no_change_yields_no_hunks() {
    let tmp = TempDir::new().unwrap();
    init_repo(tmp.path());
    let f = commit_file(tmp.path(), "h.txt", "a\nb\nc\n");
    assert!(hunks_for_bytes(&f, b"a\nb\nc\n").is_empty());
}

#[test]
fn modified_line_one_hunk_with_patch_body() {
    let tmp = TempDir::new().unwrap();
    init_repo(tmp.path());
    let f = commit_file(tmp.path(), "h.txt", "a\nb\nc\n");
    let hunks = hunks_for_bytes(&f, b"a\nB\nc\n");
    assert_eq!(hunks.len(), 1, "got {hunks:?}");
    let h = &hunks[0];
    // The change is on row 1 (0-based).
    assert!(h.new_row_range().contains(&1));
    assert!(hunk_at(&hunks, 1).is_some());
    // Patch body carries both sides + context, header well-formed.
    assert!(h.body.contains("-b\n"), "body: {:?}", h.body);
    assert!(h.body.contains("+B\n"), "body: {:?}", h.body);
    assert!(h.body.contains(" a\n"), "context expected: {:?}", h.body);
    assert!(h.header.starts_with("@@ -"), "header: {}", h.header);
}

#[test]
fn added_lines_hunk_covers_new_rows() {
    let tmp = TempDir::new().unwrap();
    init_repo(tmp.path());
    let f = commit_file(tmp.path(), "h.txt", "a\nb\n");
    let hunks = hunks_for_bytes(&f, b"a\nNEW1\nNEW2\nb\n");
    assert_eq!(hunks.len(), 1);
    let h = &hunks[0];
    assert!(h.body.contains("+NEW1\n") && h.body.contains("+NEW2\n"));
}

#[test]
fn two_separate_changes_two_hunks() {
    let tmp = TempDir::new().unwrap();
    init_repo(tmp.path());
    let f = commit_file(
        tmp.path(),
        "h.txt",
        "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n12\n",
    );
    let hunks = hunks_for_bytes(&f, b"X\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\nY\n");
    assert_eq!(hunks.len(), 2, "got {hunks:?}");
    assert!(hunk_at(&hunks, 0).is_some(), "first change at row 0");
    assert!(hunk_at(&hunks, 11).is_some(), "second change at row 11");
}

#[test]
fn hunk_at_off_change_is_none() {
    let tmp = TempDir::new().unwrap();
    init_repo(tmp.path());
    let f = commit_file(tmp.path(), "h.txt", "1\n2\n3\n4\n5\n6\n7\n8\n");
    let hunks = hunks_for_bytes(&f, b"1\n2\n3\n4\nFIVE\n6\n7\n8\n");
    // Row 0 is beyond the context window of the row-4 change.
    assert!(hunk_at(&hunks, 0).is_none());
    assert!(hunk_at(&hunks, 4).is_some());
}

#[test]
fn no_repo_yields_no_hunks() {
    let tmp = TempDir::new().unwrap();
    let f = tmp.path().join("x.txt");
    std::fs::write(&f, "hello\n").unwrap();
    assert!(hunks_for_bytes(&f, b"changed\n").is_empty());
}

// ── Stage / revert (#115 Phase 2) ─────────────────────────────────────────

/// Capture `git diff --cached` for `name` (what's staged in the index).
fn staged_diff(tmp: &Path, name: &str) -> String {
    let out = Command::new("git")
        .args(["diff", "--cached", "--", name])
        .current_dir(tmp)
        .output()
        .expect("git diff --cached");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// The patch header names the file with `/` on every platform — a native
/// Windows path (`src\main.rs`) is taken literally by `git apply`.
#[test]
fn build_patch_uses_forward_slashes() {
    let hunk = Hunk {
        old_start: 1,
        old_lines: 1,
        new_start: 1,
        new_lines: 1,
        header: "@@ -1 +1 @@".to_string(),
        body: "-a\n+b".to_string(),
    };
    let rel = Path::new("src").join("deep").join("main.rs");
    assert_eq!(
        build_patch(&rel, &hunk),
        "diff --git \"a/src/deep/main.rs\" \"b/src/deep/main.rs\"\n\
         --- \"a/src/deep/main.rs\"\n+++ \"b/src/deep/main.rs\"\n@@ -1 +1 @@\n-a\n+b"
    );
}

#[test]
fn stage_hunk_applies_to_index() {
    let tmp = TempDir::new().unwrap();
    init_repo(tmp.path());
    let f = commit_file(tmp.path(), "s.txt", "a\nb\nc\n");
    // Edit on disk + save (stage works against the on-disk file vs HEAD).
    std::fs::write(&f, "a\nB\nc\n").unwrap();

    let bytes = std::fs::read(&f).unwrap();
    let hunks = hunks_for_bytes(&f, &bytes);
    assert_eq!(hunks.len(), 1, "expected one hunk, got {hunks:?}");

    stage_hunk(&f, &hunks[0]).expect("stage_hunk");

    // The index now carries the b→B change.
    let staged = staged_diff(tmp.path(), "s.txt");
    assert!(
        staged.contains("-b") && staged.contains("+B"),
        "staged: {staged}"
    );
}

/// The patch is applied to a file in a SUBDIRECTORY, which is the shape the
/// Windows path bug had: [`build_patch`] joins the relative path's
/// components with `/` because `git apply` takes a native `src\deep\s.txt`
/// literally and finds no such file. Note what this can and cannot prove:
/// on Unix `MAIN_SEPARATOR` is already `/`, so here it pins that the path
/// written into the patch is the one `git apply` resolves for a nested
/// file — the separator itself only goes red on the Windows leg.
#[test]
fn stage_hunk_in_subdirectory_applies_to_index() {
    let tmp = TempDir::new().unwrap();
    init_repo(tmp.path());
    let sub = tmp.path().join("src").join("deep");
    std::fs::create_dir_all(&sub).unwrap();
    let f = sub.join("s.txt");
    std::fs::write(&f, "a\nb\nc\n").unwrap();
    git(tmp.path(), &["add", "src/deep/s.txt"]);
    git(tmp.path(), &["commit", "-q", "-m", "init"]);

    std::fs::write(&f, "a\nB\nc\n").unwrap();
    let bytes = std::fs::read(&f).unwrap();
    let hunks = hunks_for_bytes(&f, &bytes);
    assert_eq!(hunks.len(), 1, "expected one hunk, got {hunks:?}");

    stage_hunk(&f, &hunks[0]).expect("stage_hunk for a file in a subdirectory");

    let staged = staged_diff(tmp.path(), "src/deep/s.txt");
    assert!(
        staged.contains("-b") && staged.contains("+B"),
        "staged: {staged}"
    );
}

#[test]
fn revert_hunk_restores_worktree() {
    let tmp = TempDir::new().unwrap();
    init_repo(tmp.path());
    let f = commit_file(tmp.path(), "r.txt", "a\nb\nc\n");
    std::fs::write(&f, "a\nB\nc\n").unwrap();

    let bytes = std::fs::read(&f).unwrap();
    let hunks = hunks_for_bytes(&f, &bytes);
    assert_eq!(hunks.len(), 1);

    revert_hunk(&f, &hunks[0]).expect("revert_hunk");

    // The worktree file is back to the committed content.
    let after = std::fs::read_to_string(&f).unwrap();
    assert_eq!(after, "a\nb\nc\n", "revert must restore HEAD content");
}

#[test]
fn stage_hunk_outside_repo_errs() {
    let tmp = TempDir::new().unwrap();
    let f = tmp.path().join("loose.txt");
    std::fs::write(&f, "x\n").unwrap();
    let dummy = Hunk {
        old_start: 1,
        old_lines: 1,
        new_start: 1,
        new_lines: 1,
        header: "@@ -1,1 +1,1 @@".into(),
        body: "-x\n+y\n".into(),
    };
    assert!(
        matches!(stage_hunk(&f, &dummy), Err(HunkApplyError::NotInRepo)),
        "staging outside a repo must be NotInRepo"
    );
}

// ── Blame (#202) ─────────────────────────────────────────────────────────

#[test]
fn blame_line_committed_line_attributes_commit() {
    let tmp = TempDir::new().unwrap();
    init_repo(tmp.path());
    let f = commit_file(tmp.path(), "b.txt", "a\nb\nc\n");
    let info = blame_line(&f, 1, b"a\nb\nc\n");
    let info = info.expect("blame_line must return Some for a tracked committed file");
    assert!(!info.is_uncommitted, "line 1 is committed");
    assert!(!info.author.is_empty(), "author must be non-empty");
    assert_eq!(info.commit.len(), 7, "commit hash must be 7 chars");
}

#[test]
fn blame_line_uncommitted_edit_is_not_committed() {
    let tmp = TempDir::new().unwrap();
    init_repo(tmp.path());
    let f = commit_file(tmp.path(), "b.txt", "a\nb\nc\n");
    let info = blame_line(&f, 1, b"a\nMODIFIED\nc\n");
    let info = info.expect("blame_line must return Some for in-memory modified line");
    assert!(
        info.is_uncommitted,
        "modified line must be is_uncommitted=true"
    );
    assert_eq!(info.summary, "Not Committed Yet");
}

#[test]
fn blame_line_out_of_repo_is_none() {
    let tmp = TempDir::new().unwrap();
    let f = tmp.path().join("loose.txt");
    std::fs::write(&f, "hello\n").unwrap();
    assert!(
        blame_line(&f, 0, b"hello\n").is_none(),
        "file outside repo must yield None"
    );
}

// ── stage_path / unstage_path / discard_path / repo_root ──────────────────

#[test]
fn stage_path_stages_modification() {
    let tmp = TempDir::new_in(std::env::temp_dir()).unwrap();
    init_repo(tmp.path());
    let f = tmp.path().join("tracked.txt");
    std::fs::write(&f, "original\n").unwrap();
    git(tmp.path(), &["add", "tracked.txt"]);
    git(tmp.path(), &["commit", "-q", "-m", "init"]);

    // Worktree modification.
    std::fs::write(&f, "modified\n").unwrap();

    let root = repo_root(&f).expect("must be in repo");
    stage_path(&root, &f).expect("stage_path must succeed");

    // After staging, explorer_status_map must classify it as Staged.
    // Look up by file name (keys are git2's canonicalized workdir form).
    let map = explorer_status_map(tmp.path());
    let st = map.iter().find_map(|(p, s)| {
        (p.file_name().and_then(|n| n.to_str()) == Some("tracked.txt")).then_some(*s)
    });
    assert_eq!(
        st,
        Some(ExplorerGit::Staged),
        "file must be Staged after stage_path; map: {map:?}"
    );
}

#[test]
fn unstage_path_unstages() {
    let tmp = TempDir::new_in(std::env::temp_dir()).unwrap();
    init_repo(tmp.path());
    let f = tmp.path().join("tracked.txt");
    std::fs::write(&f, "original\n").unwrap();
    git(tmp.path(), &["add", "tracked.txt"]);
    git(tmp.path(), &["commit", "-q", "-m", "init"]);

    // Modify then stage.
    std::fs::write(&f, "modified\n").unwrap();
    git(tmp.path(), &["add", "tracked.txt"]);

    let root = repo_root(&f).expect("must be in repo");
    unstage_path(&root, &f).expect("unstage_path must succeed");

    // After unstaging, file must be worktree-Modified (not Staged).
    // Look up by file name (keys are git2's canonicalized workdir form).
    let map = explorer_status_map(tmp.path());
    let st = map.iter().find_map(|(p, s)| {
        (p.file_name().and_then(|n| n.to_str()) == Some("tracked.txt")).then_some(*s)
    });
    assert_eq!(
        st,
        Some(ExplorerGit::Modified),
        "file must be Modified after unstage_path; map: {map:?}"
    );
}

#[test]
fn discard_path_restores_worktree() {
    let tmp = TempDir::new_in(std::env::temp_dir()).unwrap();
    init_repo(tmp.path());
    // Disable autocrlf so Windows checkout doesn't rewrite `\n` → `\r\n`.
    git(tmp.path(), &["config", "core.autocrlf", "false"]);
    let f = tmp.path().join("tracked.txt");
    std::fs::write(&f, "original\n").unwrap();
    git(tmp.path(), &["add", "tracked.txt"]);
    git(tmp.path(), &["commit", "-q", "-m", "init"]);

    // Dirty the worktree.
    std::fs::write(&f, "dirty\n").unwrap();
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "dirty\n");

    let root = repo_root(&f).expect("must be in repo");
    discard_path(&root, &f).expect("discard_path must succeed");

    // File content must be restored to the committed version.
    let content = std::fs::read_to_string(&f).unwrap();
    assert_eq!(
        content, "original\n",
        "discard_path must restore committed content; got {content:?}"
    );
}

#[test]
fn stage_path_outside_repo_errs() {
    let tmp = TempDir::new_in(std::env::temp_dir()).unwrap();
    // Not a git repo — repo_root returns None, but we can still call
    // stage_path with the tmp dir as a fake root and confirm Err.
    let fake_root = tmp.path().to_path_buf();
    let fake_file = tmp.path().join("nope.txt");
    std::fs::write(&fake_file, "x\n").unwrap();
    let result = stage_path(&fake_root, &fake_file);
    assert!(
        result.is_err(),
        "stage_path outside a repo must return Err; got Ok(())"
    );
}

/// Regression: a non-UTF-8 path must reach git as a real pathspec.
///
/// The old implementation went through `path.to_str().unwrap_or("")`, which
/// silently degraded any non-UTF-8 path to an *empty* pathspec. Old git
/// reads that as "match everything", so discarding one file would have
/// discarded the entire worktree; new git rejects it outright. Both are
/// wrong, so this asserts the two halves of correct behaviour: the target
/// file is restored, and an unrelated dirty file is left alone.
#[test]
#[cfg(unix)]
fn discard_path_handles_non_utf8_path() {
    use std::os::unix::ffi::OsStrExt;

    let tmp = TempDir::new_in(std::env::temp_dir()).unwrap();
    init_repo(tmp.path());
    // Disable autocrlf so checkout doesn't rewrite `\n` → `\r\n`.
    git(tmp.path(), &["config", "core.autocrlf", "false"]);

    // Latin-1 "café.txt" — a valid filename on Linux, but not valid UTF-8,
    // so `Path::to_str` returns None for it.
    //
    // Not every unix filesystem will store it: APFS enforces UTF-8 and
    // fails the create with EILSEQ, so macOS cannot host this case at all.
    // Skip there rather than gating on `target_os`, so any filesystem that
    // *does* allow it still gets the coverage. Mirrors the `sh_available()`
    // guard the hjkl-ex shell tests use.
    let weird = tmp.path().join(std::ffi::OsStr::from_bytes(b"caf\xe9.txt"));
    if let Err(e) = std::fs::write(&weird, "original\n") {
        // Only EILSEQ means "this filesystem will not store that name".
        // Anything else (ENOSPC, EACCES, …) is a real failure and must not
        // be swallowed into a green test.
        assert_eq!(
            e.raw_os_error(),
            Some(libc::EILSEQ),
            "unexpected error creating the non-UTF-8 fixture: {e}"
        );
        return;
    }
    let bystander = tmp.path().join("bystander.txt");
    std::fs::write(&bystander, "bystander-original\n").unwrap();

    // `git add` via the &str helper can't name the non-UTF-8 file, so stage
    // everything instead.
    git(tmp.path(), &["add", "-A"]);
    git(tmp.path(), &["commit", "-q", "-m", "init"]);

    // Dirty both files.
    std::fs::write(&weird, "dirty\n").unwrap();
    std::fs::write(&bystander, "bystander-dirty\n").unwrap();

    let root = repo_root(&weird).expect("must be in repo");
    discard_path(&root, &weird).expect("discard_path must accept a non-UTF-8 path");

    assert_eq!(
        std::fs::read_to_string(&weird).unwrap(),
        "original\n",
        "the non-UTF-8 path must be checked out, so it reached git as a pathspec"
    );
    assert_eq!(
        std::fs::read_to_string(&bystander).unwrap(),
        "bystander-dirty\n",
        "an empty pathspec would have matched everything and reverted this file too"
    );
}

// ── commit_with_file / commit_edit_path / commit_template ────────────────

#[test]
fn commit_with_file_real_message_commits() {
    let tmp = TempDir::new_in(std::env::temp_dir()).unwrap();
    init_repo(tmp.path());
    // Repo-local identity so commit_with_file's plain `git commit` succeeds
    // on CI runners that have no global git config.
    git(tmp.path(), &["config", "user.email", "t@t.com"]);
    git(tmp.path(), &["config", "user.name", "T"]);
    // Need at least one commit so HEAD exists.
    let f = tmp.path().join("a.txt");
    std::fs::write(&f, "original\n").unwrap();
    git(tmp.path(), &["add", "a.txt"]);
    git(tmp.path(), &["commit", "-q", "-m", "init"]);

    // Stage a change.
    std::fs::write(&f, "modified\n").unwrap();
    git(tmp.path(), &["add", "a.txt"]);

    // Write a real commit message to a temp file.
    let msg_file = tmp.path().join("COMMIT_EDITMSG");
    std::fs::write(&msg_file, "feat: x\n").unwrap();

    let root = repo_root(&f).expect("must be in repo");
    let result = commit_with_file(&root, &msg_file);
    assert!(result.is_ok(), "commit_with_file must succeed: {result:?}");

    // Verify the commit subject.
    let log_out = Command::new("git")
        .args(["log", "-1", "--format=%s"])
        .current_dir(tmp.path())
        .output()
        .expect("git log");
    let subject = String::from_utf8_lossy(&log_out.stdout).trim().to_string();
    assert_eq!(
        subject, "feat: x",
        "commit subject must match; got {subject:?}"
    );
}

#[test]
fn commit_with_file_empty_message_aborts() {
    let tmp = TempDir::new_in(std::env::temp_dir()).unwrap();
    init_repo(tmp.path());
    let f = tmp.path().join("a.txt");
    std::fs::write(&f, "original\n").unwrap();
    git(tmp.path(), &["add", "a.txt"]);
    git(
        tmp.path(),
        &[
            "-c",
            "user.email=t@t.com",
            "-c",
            "user.name=T",
            "commit",
            "-q",
            "-m",
            "init",
        ],
    );

    // Stage a change.
    std::fs::write(&f, "changed\n").unwrap();
    git(tmp.path(), &["add", "a.txt"]);

    // Write only comment / blank lines — git strips these → empty message → abort.
    let msg_file = tmp.path().join("COMMIT_EDITMSG");
    std::fs::write(&msg_file, "# this is a comment\n\n# another comment\n").unwrap();

    let root = repo_root(&f).expect("must be in repo");
    let result = commit_with_file(&root, &msg_file);
    assert!(
        result.is_err(),
        "commit_with_file with blank message must return Err; got Ok({:?})",
        result.ok()
    );
}

#[test]
fn commit_edit_path_in_repo_returns_some() {
    let tmp = TempDir::new_in(std::env::temp_dir()).unwrap();
    init_repo(tmp.path());
    let root = tmp.path().to_path_buf();
    let path = commit_edit_path(&root);
    assert!(
        path.is_some(),
        "commit_edit_path must return Some inside a repo"
    );
    let p = path.unwrap();
    assert!(
        p.file_name().is_some_and(|n| n == "COMMIT_EDITMSG"),
        "path must end with COMMIT_EDITMSG; got {p:?}"
    );
}

#[test]
fn commit_edit_path_outside_repo_returns_none() {
    let tmp = TempDir::new_in(std::env::temp_dir()).unwrap();
    // Not a git repo.
    let path = commit_edit_path(tmp.path());
    assert!(
        path.is_none(),
        "commit_edit_path must return None outside a repo; got {path:?}"
    );
}

#[test]
fn blame_file_all_len_matches_lines() {
    let tmp = TempDir::new().unwrap();
    init_repo(tmp.path());
    let f = commit_file(tmp.path(), "b.txt", "a\nb\nc\n");
    let all = blame_file_all(&f, b"a\nb\nc\n");
    assert!(
        all.len() >= 3,
        "expected at least 3 entries, got {}",
        all.len()
    );
    for (i, entry) in all.iter().enumerate().take(3) {
        let info = entry.as_ref().expect("entry must be Some");
        assert!(!info.is_uncommitted, "line {i} is committed");
    }
}

// ── unified_diff (#208) ─────────────────────────────────────────────────

#[test]
fn unified_diff_emits_hunk_for_changed_line() {
    let old = b"alpha\nbeta\ngamma\n";
    let new = b"alpha\nBETA\ngamma\n";
    let d = unified_diff(old, new, "a/f.txt", "b/f.txt").expect("diff");
    assert!(d.contains("@@"), "expected hunk header: {d}");
    assert!(d.contains("-beta"), "expected removed line: {d}");
    assert!(d.contains("+BETA"), "expected added line: {d}");
}

#[test]
fn unified_diff_empty_for_identical_buffers() {
    let buf = b"same\ncontent\n";
    let d = unified_diff(buf, buf, "a/f.txt", "b/f.txt").expect("diff");
    assert!(
        d.trim().is_empty(),
        "identical buffers must produce an empty diff, got: {d:?}"
    );
}

#[test]
fn unified_diff_handles_creation_from_empty() {
    let d = unified_diff(b"", b"new\nfile\n", "a/f.txt", "b/f.txt").expect("diff");
    assert!(d.contains("+new"), "expected added content: {d}");
    assert!(d.contains("+file"), "expected added content: {d}");
}

// ── git_command ───────────────────────────────────────────────────────────

// Read off the `Command`: setting these in the test process would reach every
// other test thread.
#[test]
fn the_git_command_drops_the_repository_the_environment_names() {
    let command = git_command();
    let removed: Vec<_> = command
        .get_envs()
        .filter(|(_, value)| value.is_none())
        .map(|(name, _)| name)
        .collect();

    assert_eq!(command.get_program(), "git");
    for name in [
        "GIT_DIR",
        "GIT_COMMON_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_REF_STORAGE_FORMAT",
        "GIT_REFERENCE_BACKEND",
        "GIT_DEFAULT_REF_STORAGE_FORMAT",
        "GIT_DEFAULT_REF_FORMAT",
        "GIT_OBJECT_STORAGE_FORMAT",
        "GIT_DEFAULT_OBJECT_STORAGE_FORMAT",
        "GIT_ATTR_SOURCE",
    ] {
        assert!(removed.contains(&std::ffi::OsStr::new(name)), "{name}");
    }
    for name in ["GIT_CONFIG_PARAMETERS", "GIT_CONFIG_COUNT"] {
        assert!(!removed.contains(&std::ffi::OsStr::new(name)), "{name}");
    }
}

// Read off the `Command`, as above.
#[test]
fn the_command_on_a_path_drops_the_pathspec_variables() {
    let command = path_command();
    let removed: Vec<_> = command
        .get_envs()
        .filter(|(_, value)| value.is_none())
        .map(|(name, _)| name)
        .collect();

    for name in [
        "GIT_LITERAL_PATHSPECS",
        "GIT_GLOB_PATHSPECS",
        "GIT_NOGLOB_PATHSPECS",
        "GIT_ICASE_PATHSPECS",
        "GIT_DIR",
    ] {
        assert!(removed.contains(&std::ffi::OsStr::new(name)), "{name}");
    }
}

// ── File names that git could read as something else ─────────────────────

/// The staged content of `name`, which is relative to the root of `repo`.
fn staged_content(repo: &Path, name: &str) -> String {
    let repo = git2::Repository::open(repo).unwrap();
    let blob = super::index_blob(&repo, Path::new(name)).unwrap();
    let bytes = blob.expect("an index entry").content().to_vec();
    String::from_utf8(bytes).unwrap()
}

fn content(repo: &Path, name: &str) -> String {
    std::fs::read_to_string(repo.join(name)).unwrap()
}

fn commit_all(repo: &Path, names: &[&str]) {
    for name in names {
        std::fs::write(repo.join(name), "one\n").unwrap();
    }
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-q", "-m", "init"]);
}

#[test]
fn an_action_on_a_pattern_name_leaves_its_neighbours_alone() {
    let mut cases = vec![("[ab].txt", "a.txt")];
    // Windows refuses `*` and `?` in a file name.
    if cfg!(unix) {
        cases.extend([("*.txt", "a.txt"), ("a?c", "abc")]);
    }
    for (name, neighbour) in cases {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        init_repo(root);
        commit_all(root, &[name, neighbour]);
        for file in [name, neighbour] {
            std::fs::write(root.join(file), "two\n").unwrap();
        }

        stage_path(root, &root.join(name)).unwrap();
        assert_eq!(staged_content(root, name), "two\n", "stage {name}");
        assert_eq!(staged_content(root, neighbour), "one\n", "stage {name}");

        git(root, &["add", "-A"]);
        unstage_path(root, &root.join(name)).unwrap();
        assert_eq!(staged_content(root, name), "one\n", "unstage {name}");
        assert_eq!(staged_content(root, neighbour), "two\n", "unstage {name}");

        git(root, &["reset", "-q"]);
        discard_path(root, &root.join(name)).unwrap();
        assert_eq!(content(root, name), "one\n", "discard {name}");
        assert_eq!(content(root, neighbour), "two\n", "discard {name}");
    }
}

// Windows refuses `:` in a file name.
#[cfg(unix)]
#[test]
fn a_relative_name_that_starts_like_pathspec_magic_is_that_file() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path();
    init_repo(root);
    commit_all(root, &[":(top)x", "x"]);
    for file in [":(top)x", "x"] {
        std::fs::write(root.join(file), "two\n").unwrap();
    }

    discard_path(root, Path::new(":(top)x")).unwrap();

    assert_eq!(content(root, ":(top)x"), "one\n");
    assert_eq!(content(root, "x"), "two\n");
}

#[test]
fn an_empty_path_is_refused() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path();
    init_repo(root);
    commit_all(root, &["a"]);
    std::fs::write(root.join("a"), "two\n").unwrap();

    assert!(discard_path(root, Path::new("")).is_err());

    assert_eq!(content(root, "a"), "two\n");
}

#[test]
fn a_directory_is_staged_unstaged_and_discarded_as_a_whole() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path();
    init_repo(root);
    for dir in ["[d]", "d"] {
        std::fs::create_dir(root.join(dir)).unwrap();
    }
    commit_all(root, &["[d]/kept", "[d]/gone", "d/kept"]);
    std::fs::write(root.join("[d]/kept"), "two\n").unwrap();
    std::fs::write(root.join("d/kept"), "two\n").unwrap();
    std::fs::remove_file(root.join("[d]/gone")).unwrap();
    let dir = root.join("[d]");
    let in_index = |name: &str| {
        let repo = git2::Repository::open(root).unwrap();
        let index = repo.index().unwrap();
        index.get_path(Path::new(name), 0).is_some()
    };

    stage_path(root, &dir).unwrap();
    assert_eq!(staged_content(root, "[d]/kept"), "two\n");
    assert!(!in_index("[d]/gone"), "the deletion is staged");
    assert_eq!(staged_content(root, "d/kept"), "one\n");

    unstage_path(root, &dir).unwrap();
    assert_eq!(staged_content(root, "[d]/kept"), "one\n");
    assert!(in_index("[d]/gone"), "the deletion is unstaged");

    discard_path(root, &dir).unwrap();
    assert_eq!(content(root, "[d]/kept"), "one\n");
    assert_eq!(content(root, "[d]/gone"), "one\n");
    assert_eq!(content(root, "d/kept"), "two\n");
}

#[test]
fn a_deleted_file_is_staged_unstaged_and_restored_by_name() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path();
    init_repo(root);
    std::fs::create_dir(root.join("d")).unwrap();
    commit_all(root, &["d/gone", "d/kept"]);
    std::fs::write(root.join("d/kept"), "two\n").unwrap();
    std::fs::remove_file(root.join("d/gone")).unwrap();
    let gone = root.join("d").join("gone");

    stage_path(root, &gone).unwrap();
    unstage_path(root, &gone).unwrap();
    discard_path(root, &gone).unwrap();

    assert_eq!(content(root, "d/gone"), "one\n");
    assert_eq!(content(root, "d/kept"), "two\n");
}

/// Names with characters that a patch header has to quote, or that only Unix
/// file systems take.
#[cfg(unix)]
fn names_only_unix_takes() -> Vec<OsString> {
    use std::os::unix::ffi::OsStringExt;

    let mut names: Vec<OsString> = [
        "na\nme",
        "q\"uote",
        "back\\slash",
        "ta\tb",
        "c\rr",
        "ctl\u{1}\u{7f}",
        "trail ",
    ]
    .map(OsString::from)
    .to_vec();
    names.push(OsString::from_vec(b"bad\xff".to_vec()));
    names
}

#[cfg(not(unix))]
fn names_only_unix_takes() -> Vec<OsString> {
    Vec::new()
}

#[test]
fn a_hunk_of_a_file_with_an_unusual_name_is_applied_to_that_file() {
    let mut names = ["a b", "caf\u{e9}", "[ab]"].map(OsString::from).to_vec();
    names.extend(names_only_unix_takes());
    for name in names {
        let tmp = TempDir::new().unwrap();
        init_repo(tmp.path());
        let file = tmp.path().join(&name);
        if let Err(e) = std::fs::write(&file, "one\n") {
            // APFS stores UTF-8 names only.
            #[cfg(unix)]
            if e.raw_os_error() == Some(libc::EILSEQ) {
                continue;
            }
            panic!("could not create {name:?}: {e}");
        }
        git(tmp.path(), &["add", "-A"]);
        git(tmp.path(), &["commit", "-q", "-m", "init"]);
        std::fs::write(&file, "two\n").unwrap();

        let unstaged = unstaged_hunks_for_bytes(&file, b"two\n");
        assert_eq!(unstaged.len(), 1, "{name:?}");
        stage_hunk(&file, &unstaged[0]).unwrap_or_else(|e| panic!("stage {name:?}: {e}"));
        let staged = staged_hunks_for_path(&file);
        assert_eq!(staged.len(), 1, "{name:?}");

        unstage_hunk(&file, &staged[0]).unwrap_or_else(|e| panic!("unstage {name:?}: {e}"));
        assert!(staged_hunks_for_path(&file).is_empty(), "{name:?}");

        revert_hunk(&file, &unstaged[0]).unwrap_or_else(|e| panic!("revert {name:?}: {e}"));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "one\n", "{name:?}");
    }
}

#[cfg(unix)]
#[test]
fn commit_edit_path_keeps_a_directory_name_that_is_not_utf8() {
    use std::os::unix::ffi::OsStrExt;

    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join(std::ffi::OsStr::from_bytes(b"bad\xff"));
    if let Err(e) = std::fs::create_dir(&root) {
        // APFS stores UTF-8 names only.
        assert_eq!(e.raw_os_error(), Some(libc::EILSEQ), "{e}");
        return;
    }
    init_repo(&root);

    let path = commit_edit_path(&root).expect("in a repo");

    assert_eq!(
        path.parent().unwrap().canonicalize().unwrap(),
        root.join(".git").canonicalize().unwrap()
    );
}

// ── Hunks of content that is not UTF-8 ───────────────────────────────────

const LATIN1: &[u8] = b"caf\xe9\n";
const UTF8: &[u8] = "caf\u{e9}\n".as_bytes();

/// The HEAD commit, the staged bytes and the bytes on disk of `name`.
fn snapshot(repo: &Path, name: &str) -> (git2::Oid, Vec<u8>, Vec<u8>) {
    let disk = std::fs::read(repo.join(name)).unwrap();
    let repo = git2::Repository::open(repo).unwrap();
    let head = repo.head().unwrap().target().unwrap();
    let blob = super::index_blob(&repo, Path::new(name)).unwrap();
    let staged = blob.expect("an index entry").content().to_vec();
    (head, staged, disk)
}

/// A repository whose one file, `f`, is committed as `bytes`.
fn repo_committing(bytes: &[u8]) -> TempDir {
    let tmp = TempDir::new().unwrap();
    init_repo(tmp.path());
    std::fs::write(tmp.path().join("f"), bytes).unwrap();
    git(tmp.path(), &["add", "f"]);
    git(tmp.path(), &["commit", "-q", "-m", "init"]);
    tmp
}

#[test]
fn staging_a_hunk_that_is_not_utf8_is_refused() {
    let tmp = repo_committing(b"a\n");
    let file = tmp.path().join("f");
    std::fs::write(&file, LATIN1).unwrap();
    let hunks = unstaged_hunks_for_bytes(&file, LATIN1);
    let before = snapshot(tmp.path(), "f");

    let result = stage_hunk(&file, &hunks[0]);

    assert!(matches!(result, Err(HunkApplyError::NotUtf8)), "{result:?}");
    assert_eq!(snapshot(tmp.path(), "f"), before);
}

#[test]
fn reverting_to_content_that_is_not_utf8_is_refused() {
    let tmp = repo_committing(LATIN1);
    let file = tmp.path().join("f");
    std::fs::write(&file, UTF8).unwrap();
    let hunks = unstaged_hunks_for_bytes(&file, UTF8);
    let before = snapshot(tmp.path(), "f");

    let result = revert_hunk(&file, &hunks[0]);

    assert!(matches!(result, Err(HunkApplyError::NotUtf8)), "{result:?}");
    assert_eq!(snapshot(tmp.path(), "f"), before);
}

#[test]
fn unstaging_to_content_that_is_not_utf8_is_refused() {
    let tmp = repo_committing(LATIN1);
    let file = tmp.path().join("f");
    std::fs::write(&file, UTF8).unwrap();
    git(tmp.path(), &["add", "f"]);
    let hunks = staged_hunks_for_path(&file);
    let before = snapshot(tmp.path(), "f");

    let result = unstage_hunk(&file, &hunks[0]);

    assert!(matches!(result, Err(HunkApplyError::NotUtf8)), "{result:?}");
    assert_eq!(snapshot(tmp.path(), "f"), before);
}

#[test]
fn a_hunk_of_utf8_beyond_ascii_is_applied() {
    let old = "caf\u{e9} \u{65e5}\n";
    let new = "caf\u{e9} \u{1f600}\n";
    let tmp = repo_committing(old.as_bytes());
    let file = tmp.path().join("f");
    std::fs::write(&file, new).unwrap();
    let unstaged = unstaged_hunks_for_bytes(&file, new.as_bytes());

    stage_hunk(&file, &unstaged[0]).unwrap();
    assert_eq!(staged_content(tmp.path(), "f"), new);
    unstage_hunk(&file, &staged_hunks_for_path(&file)[0]).unwrap();
    assert_eq!(staged_content(tmp.path(), "f"), old);
    revert_hunk(&file, &unstaged[0]).unwrap();
    assert_eq!(content(tmp.path(), "f"), old);
}
