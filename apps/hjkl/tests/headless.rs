//! Integration tests for `hjkl --headless` script mode.
//!
//! Spawns the compiled binary; scratch files come from `tempfile`. Every run
//! points all four XDG directories at a temp dir, so no test reads or writes
//! the real user's state.

use std::io::Write as _;
use std::path::{
    Path,
    PathBuf,
};
use std::process::{
    Command,
    Output,
    Stdio,
};

mod common;

use common::hjkl;

/// A `hjkl` command with `--headless` and all four XDG directories under
/// `home`, so the run cannot read or write the real user's state.
fn headless(home: &Path) -> Command {
    let mut cmd = hjkl();
    cmd.env("XDG_CACHE_HOME", home.join("cache"))
        .env("XDG_STATE_HOME", home.join("state"))
        .env("XDG_DATA_HOME", home.join("data"))
        .env("XDG_CONFIG_HOME", home.join("config"))
        .arg("--headless");
    cmd
}

/// Run `--headless` with `-c` `commands` against `path`, with the XDG
/// directories under `home` and `cwd` as the working directory.
fn headless_in(home: &Path, cwd: &Path, path: &Path, commands: &[&str]) -> Output {
    let mut cmd = headless(home);
    cmd.current_dir(cwd);
    for c in commands {
        cmd.args(["-c", c]);
    }
    cmd.arg(path).output().expect("hjkl binary")
}

/// Every path below `dir`, files and directories alike.
fn all_entries(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let Ok(read) = std::fs::read_dir(dir) else {
        return found;
    };
    for entry in read.flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.push(path.clone());
            found.extend(all_entries(&path));
        } else {
            found.push(path);
        }
    }
    found
}

/// Every file below `dir` whose name ends with `suffix`.
fn files_ending_with(dir: &Path, suffix: &str) -> Vec<PathBuf> {
    all_entries(dir)
        .into_iter()
        .filter(|p| {
            p.is_file()
                && p.file_name()
                    .is_some_and(|n| n.to_string_lossy().ends_with(suffix))
        })
        .collect()
}

/// Write a valid swap for `target` under `home`'s XDG cache whose recorded
/// writer PID is this test process (alive for the child run), so an App that
/// reads it on open takes the E325 live-lock path and marks the buffer
/// read-only.
fn write_live_swap(home: &Path, target: &Path) {
    let root = hjkl_app::swap::SwapRoot::At(home.join("cache").join("hjkl").join("swap"));
    let canonical = std::fs::canonicalize(target).unwrap();
    let swap_path = hjkl_app::swap::swap_path_in(&root, &canonical).unwrap();
    let header = hjkl_app::swap::SwapHeader {
        magic: hjkl_app::swap::SwapHeader::MAGIC,
        version: hjkl_app::swap::SwapHeader::VERSION,
        canonical_path: canonical.to_string_lossy().into_owned(),
        file_mtime_unix_ms: 0,
        write_time_unix_ms: hjkl_app::swap::now_unix_ms(),
        cursor: (0, 0),
        writer_pid: std::process::id(),
    };
    let rope = ropey::Rope::from_str("unsaved swap body\n");
    hjkl_app::swap::write_swap(&swap_path, &header, &rope).unwrap();
}

/// Substitute all occurrences and write-quit. File must be updated.
#[test]
fn headless_substitute_writes_back() {
    let home = tempfile::tempdir().unwrap();
    let mut f = tempfile::NamedTempFile::new().unwrap();
    f.write_all(b"foo bar foo\n").unwrap();
    let path = f.path().to_path_buf();

    let status = headless(home.path())
        .args(["+:%s/foo/baz/g", "+:wq"])
        .arg(&path)
        .stdout(Stdio::null())
        .status()
        .expect("hjkl binary");

    assert!(status.success(), "exit code: {status}");
    let contents = std::fs::read_to_string(&path).unwrap();
    assert_eq!(contents, "baz bar baz\n", "file not updated: {contents:?}");
}

/// Substitute without an explicit write — file must remain unchanged.
#[test]
fn headless_no_write_without_explicit_save() {
    let home = tempfile::tempdir().unwrap();
    let mut f = tempfile::NamedTempFile::new().unwrap();
    f.write_all(b"foo bar foo\n").unwrap();
    let path = f.path().to_path_buf();

    let status = headless(home.path())
        .args(["+:%s/foo/baz/g"])
        .arg(&path)
        .stdout(Stdio::null())
        .status()
        .expect("hjkl binary");

    assert!(status.success(), "exit code: {status}");
    let contents = std::fs::read_to_string(&path).unwrap();
    assert_eq!(
        contents, "foo bar foo\n",
        "file was unexpectedly modified: {contents:?}"
    );
}

/// An unknown ex command must set exit code 1 and print to stderr.
#[test]
fn headless_unknown_command_sets_exit_1() {
    let home = tempfile::tempdir().unwrap();
    let mut f = tempfile::NamedTempFile::new().unwrap();
    f.write_all(b"hello\n").unwrap();
    let path = f.path().to_path_buf();

    let output = headless(home.path())
        .args(["+:doesnotexist", "+:q"])
        .arg(&path)
        .output()
        .expect("hjkl binary");

    assert_eq!(output.status.code(), Some(1), "expected exit 1");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("doesnotexist"),
        "stderr should mention the bad command; got: {stderr:?}"
    );
}

/// -c and + tokens: all -c commands run first, then all + tokens.
/// With the implemented ordering, `:%s/a/b/g` (via -c) runs before
/// `:%s/b/c/g` (via +), so the final content should be "c\n".
#[test]
fn headless_dash_c_and_plus_interleave() {
    let home = tempfile::tempdir().unwrap();
    let mut f = tempfile::NamedTempFile::new().unwrap();
    f.write_all(b"a\n").unwrap();
    let path = f.path().to_path_buf();

    let status = headless(home.path())
        .args(["-c", ":%s/a/b/g", "+:%s/b/c/g", "+:wq"])
        .arg(&path)
        .stdout(Stdio::null())
        .status()
        .expect("hjkl binary");

    assert!(status.success(), "exit code: {status}");
    let contents = std::fs::read_to_string(&path).unwrap();
    // -c runs first (a→b), then +:%s/b/c/g (b→c).
    assert_eq!(contents, "c\n", "unexpected contents: {contents:?}");
}

// ── vim `'endofline'` / `'fixendofline'` parity ──────────────────────────────
//
// Ground truth measured against nvim 0.12 (`nvim --clean --headless -c wq
// FILE`, and the same with `-c 'set nofixeol'`). Same rows as
// `save::eol_state_tests` and the app-layer `:w` tests, driven here through
// the real `--headless` binary.

/// Write `input` to a temp file, run it through `--headless` with `commands`,
/// and return the exact bytes left on disk.
fn headless_eol_round_trip(input: &[u8], commands: &[&str]) -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let path = dir.path().join("eol_case.txt");
    std::fs::write(&path, input).unwrap();

    let mut cmd = headless(home.path());
    for c in commands {
        cmd.args(["-c", c]);
    }
    let status = cmd
        .arg(&path)
        .stdout(Stdio::null())
        .status()
        .expect("hjkl binary");
    assert!(status.success(), "exit code: {status}");
    std::fs::read(&path).unwrap()
}

#[test]
fn headless_write_matches_nvim_with_fixendofline_on() {
    for (input, want) in [
        ("", ""),
        ("\n", "\n"),
        ("abc", "abc\n"),
        ("abc\n", "abc\n"),
        ("a\n\n", "a\n\n"),
    ] {
        let got = headless_eol_round_trip(input.as_bytes(), &[":wq"]);
        assert_eq!(
            got,
            want.as_bytes(),
            "fixeol: {input:?} must save as {want:?}, got {:?}",
            String::from_utf8_lossy(&got)
        );
    }
}

#[test]
fn headless_write_matches_nvim_with_nofixendofline() {
    for (input, want) in [
        ("", ""),
        ("\n", "\n"),
        ("abc", "abc"),
        ("abc\n", "abc\n"),
        ("a\n\n", "a\n\n"),
    ] {
        let got = headless_eol_round_trip(input.as_bytes(), &[":set nofixeol", ":wq"]);
        assert_eq!(
            got,
            want.as_bytes(),
            "nofixeol: {input:?} must save as {want:?}, got {:?}",
            String::from_utf8_lossy(&got)
        );
    }
}

/// `:set noeol` is honoured in headless mode too (the token is intercepted
/// before hjkl-ex, exactly like in the TUI).
#[test]
fn headless_set_noeol_strips_the_trailing_newline() {
    assert_eq!(
        headless_eol_round_trip(b"abc\n", &[":set noeol nofixeol", ":wq"]),
        b"abc"
    );
}

/// --headless with no files and no commands: warn to stderr, exit 0.
#[test]
fn headless_no_files_exits_clean() {
    let home = tempfile::tempdir().unwrap();
    let output = headless(home.path()).output().expect("hjkl binary");

    assert!(output.status.success(), "exit code: {}", output.status);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("no commands or files"),
        "expected warning on stderr; got: {stderr:?}"
    );
}

// ── the command seam: bar splitting, `%` expansion, the app table ────────────

/// `|` splits a `-c` line into two commands (vim's `:help :bar`): the
/// substitution runs and `wq` writes and quits. The second segment must not
/// become part of the first command's argument or a file name.
#[test]
fn headless_bar_split_runs_every_command_in_the_line() {
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bar.txt");
    std::fs::write(&path, "a\n").unwrap();

    let output = headless(home.path())
        .current_dir(dir.path())
        .args(["-c", "s/a/b/ | wq"])
        .arg(&path)
        .output()
        .expect("hjkl binary");

    assert!(output.status.success(), "exit code: {}", output.status);
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "b\n",
        "`s/a/b/ | wq` must substitute and write"
    );
    let names: Vec<String> = std::fs::read_dir(dir.path())
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, vec!["bar.txt".to_string()], "stray files: {names:?}");
}

/// `%` in a file argument expands to the current file's name: `:w %` rewrites
/// the buffer's own file and creates no file called `%`.
#[test]
fn headless_percent_argument_expands_to_current_file() {
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("percent.txt");
    std::fs::write(&path, "a\n").unwrap();

    let output = headless(home.path())
        .current_dir(dir.path())
        .args(["-c", "s/a/b/", "-c", "w %"])
        .arg(&path)
        .output()
        .expect("hjkl binary");

    assert!(output.status.success(), "exit code: {}", output.status);
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "b\n",
        "`:w %` must write the current file"
    );
    let names: Vec<String> = std::fs::read_dir(dir.path())
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        names,
        vec!["percent.txt".to_string()],
        "no literal `%` file: {names:?}"
    );
}

/// An app-table command (`:tabnext` is not in the `hjkl-ex` registry) runs in
/// headless mode instead of reporting an unknown command.
#[test]
fn headless_runs_an_app_table_command() {
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("appcmd.txt");
    std::fs::write(&path, "a\n").unwrap();

    let output = headless_in(home.path(), dir.path(), &path, &["tabnext", "wq"]);

    assert!(
        output.status.success(),
        "`:tabnext` must run; exit {} stderr {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "a\n");
}

/// `:Anvil` is an app-table command gated on the shell policy: headless
/// without `--allow-shell` refuses it with the shared needs-gate text.
#[test]
fn headless_anvil_is_refused_while_shell_is_disabled() {
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("anvil.txt");
    std::fs::write(&path, "a\n").unwrap();

    let output = headless_in(home.path(), dir.path(), &path, &["Anvil install"]);

    assert_eq!(output.status.code(), Some(1), "expected exit 1");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("shell commands are disabled"),
        "stderr must carry the shell-policy refusal; got: {stderr:?}"
    );
}

// ── save guards and command outcomes ─────────────────────────────────────────

/// `:set readonly` then `:w` refuses with E45 through the App's save path;
/// the file on disk stays as it was.
#[test]
fn headless_refuses_write_to_a_readonly_buffer() {
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("readonly.txt");
    std::fs::write(&path, "a\n").unwrap();

    let output = headless_in(
        home.path(),
        dir.path(),
        &path,
        &["set readonly", "s/a/b/", "w"],
    );

    assert_eq!(output.status.code(), Some(1), "expected exit 1");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("E45"),
        "stderr must carry the E45 refusal; got: {stderr:?}"
    );
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "a\n",
        "a refused :w must leave the file unchanged"
    );
}

/// A failing `:wq` save sets exit 1 and leaves the file alone.
#[test]
fn headless_failed_wq_save_exits_1() {
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("failwq.txt");
    std::fs::write(&path, "a\n").unwrap();

    let output = headless_in(
        home.path(),
        dir.path(),
        &path,
        &["set readonly", "s/a/b/", "wq"],
    );

    assert_eq!(output.status.code(), Some(1), "expected exit 1");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("E45"),
        "stderr must carry the E45 refusal; got: {stderr:?}"
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "a\n");
}

/// `:x` writes only when the buffer is dirty.
#[test]
fn headless_x_writes_only_when_dirty() {
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("xit.txt");
    std::fs::write(&path, "a\n").unwrap();

    let clean = headless_in(home.path(), dir.path(), &path, &["x"]);
    assert!(
        clean.status.success(),
        "clean :x must exit 0; stderr {}",
        String::from_utf8_lossy(&clean.stderr)
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "a\n");

    let dirty = headless_in(home.path(), dir.path(), &path, &["s/a/b/", "x"]);
    assert!(
        dirty.status.success(),
        "dirty :x must exit 0; stderr {}",
        String::from_utf8_lossy(&dirty.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "b\n",
        "dirty :x must write"
    );
}

/// `:s///c` needs a prompt, which a script origin cannot show: the command
/// errors, the buffer is unchanged, and the write that follows writes the
/// original text.
#[test]
fn headless_refuses_substitute_confirm() {
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("confirm.txt");
    std::fs::write(&path, "a\n").unwrap();

    let output = headless_in(home.path(), dir.path(), &path, &["s/a/b/c", "w"]);

    assert_eq!(output.status.code(), Some(1), "expected exit 1");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("needs a prompt"),
        "stderr must explain the prompt refusal; got: {stderr:?}"
    );
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "a\n",
        "the refused confirm-substitute must leave the buffer unchanged"
    );
}

/// A dirty `:q` refuses with E37 and exits 1; `:q!` discards the change and
/// exits 0.
#[test]
fn headless_dirty_quit_refuses_and_force_quit_discards() {
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("quit.txt");
    std::fs::write(&path, "a\n").unwrap();

    let refused = headless_in(home.path(), dir.path(), &path, &["s/a/b/", "q"]);
    assert_eq!(refused.status.code(), Some(1), "expected exit 1");
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(
        stderr.contains("E37"),
        "stderr must carry the E37 refusal; got: {stderr:?}"
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "a\n");

    let forced = headless_in(home.path(), dir.path(), &path, &["s/a/b/", "q!"]);
    assert!(
        forced.status.success(),
        ":q! must exit 0; stderr {}",
        String::from_utf8_lossy(&forced.stderr)
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "a\n");
}

/// `:bd` on the last buffer replaces it with `[No Name]` and continues the
/// command stream: the following `:w` reports E32.
#[test]
fn headless_bd_on_last_buffer_continues() {
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("deleted.txt");
    std::fs::write(&path, "a\n").unwrap();

    let output = headless_in(home.path(), dir.path(), &path, &["bd", "w"]);

    assert_eq!(output.status.code(), Some(1), "expected exit 1");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("E32"),
        "`:w` after `:bd` must report E32 (the stream continued); got: {stderr:?}"
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "a\n");
}

/// `:e other` opens the other file as a second buffer and switches to it:
/// the substitution and write land on the second file, and `:bprevious`
/// switches back to the first for the final write.
#[test]
fn headless_edit_opens_a_second_buffer() {
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("first.txt");
    let second = dir.path().join("second.txt");
    std::fs::write(&first, "a\n").unwrap();
    std::fs::write(&second, "x\n").unwrap();

    let output = headless_in(
        home.path(),
        dir.path(),
        &first,
        &["e second.txt", "s/x/y/", "w", "bprevious", "s/a/b/", "wq"],
    );

    assert!(
        output.status.success(),
        ":e + :bprevious + :wq must exit 0; stderr {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(&second).unwrap(),
        "y\n",
        "commands after :e must edit the second buffer"
    );
    assert_eq!(
        std::fs::read_to_string(&first).unwrap(),
        "b\n",
        ":bprevious must switch back to the first buffer"
    );
}

/// An error in one command sets exit code 1 but does not stop the remaining
/// commands, as vim does with several `-c` flags.
#[test]
fn headless_continues_after_an_error() {
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("continue.txt");
    std::fs::write(&path, "a\n").unwrap();

    let output = headless_in(
        home.path(),
        dir.path(),
        &path,
        &["doesnotexist", "s/a/b/", "wq"],
    );

    assert_eq!(output.status.code(), Some(1), "expected exit 1");
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "b\n",
        "commands after an error must still run"
    );
}

/// A file that cannot be read (a directory) is reported once — the E484
/// message already names it — and the next file still gets the commands.
#[test]
fn headless_reports_an_unreadable_file_once_and_continues() {
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let bad = dir.path().join("a_directory");
    std::fs::create_dir(&bad).unwrap();
    let good = dir.path().join("good.txt");
    std::fs::write(&good, "a\n").unwrap();

    let output = headless(home.path())
        .current_dir(dir.path())
        .args(["-c", "s/a/b/", "-c", "wq"])
        .arg(&bad)
        .arg(&good)
        .output()
        .expect("hjkl binary");

    assert_eq!(output.status.code(), Some(1), "expected exit 1");
    let stderr = String::from_utf8_lossy(&output.stderr);
    let bad_str = bad.display().to_string();
    assert_eq!(
        stderr.matches(&bad_str).count(),
        1,
        "the unreadable path must be named once; got: {stderr:?}"
    );
    assert!(
        stderr.contains("E484"),
        "stderr must carry the E484 open error; got: {stderr:?}"
    );
    assert_eq!(
        std::fs::read_to_string(&good).unwrap(),
        "b\n",
        "the second file must still be processed"
    );
}

/// Each file argument gets the command stream, in order.
#[test]
fn headless_runs_the_commands_for_every_file() {
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("first.txt");
    let second = dir.path().join("second.txt");
    std::fs::write(&first, "a\n").unwrap();
    std::fs::write(&second, "a\n").unwrap();

    let output = headless(home.path())
        .args(["-c", "s/a/b/", "-c", "w"])
        .arg(&first)
        .arg(&second)
        .current_dir(dir.path())
        .output()
        .expect("hjkl binary");

    assert!(output.status.success(), "exit code: {}", output.status);
    assert_eq!(std::fs::read_to_string(&first).unwrap(), "b\n");
    assert_eq!(std::fs::read_to_string(&second).unwrap(), "b\n");
}

// ── no swap files, no XDG state ──────────────────────────────────────────────

/// Headless creates no swap file and does not even resolve the swap
/// directory. The run ends with the buffer still dirty, so a swap-enabled App
/// would leave its `.swp` behind (`cleanup_swaps_on_exit` skips dirty slots)
/// and the assertion would fail.
#[test]
fn headless_writes_no_swap_files() {
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("noswap.txt");
    std::fs::write(&path, "a\n").unwrap();

    let output = headless_in(home.path(), dir.path(), &path, &["s/a/b/"]);

    assert!(
        output.status.success(),
        "dirty exit must still be 0; stderr {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "a\n",
        "no write was asked for"
    );
    let swaps = files_ending_with(&home.path().join("cache"), ".swp");
    assert!(swaps.is_empty(), "swap files were created: {swaps:?}");
    let swap_dirs: Vec<PathBuf> = all_entries(&home.path().join("cache"))
        .into_iter()
        .filter(|p| p.file_name().is_some_and(|n| n == "swap"))
        .collect();
    assert!(
        swap_dirs.is_empty(),
        "the swap directory must not be created: {swap_dirs:?}"
    );
}

/// A headless save leaves no cursor-store or undo file under XDG_STATE_HOME.
#[test]
fn headless_writes_no_cursor_or_undo_state() {
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nostate.txt");
    std::fs::write(&path, "a\n").unwrap();

    let output = headless_in(home.path(), dir.path(), &path, &["s/a/b/", "wq"]);

    assert!(output.status.success(), "exit code: {}", output.status);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "b\n");
    let state = all_entries(&home.path().join("state"));
    assert!(
        state.is_empty(),
        "headless wrote cross-session state: {state:?}"
    );
}

/// A headless run never reads a swap file (no E325 live-lock read-only), for
/// the first file or a second one opened with `:e`.
#[test]
fn headless_ignores_a_swap_file() {
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("first.txt");
    let second = dir.path().join("second.txt");
    std::fs::write(&first, "a\n").unwrap();
    std::fs::write(&second, "a\n").unwrap();
    write_live_swap(home.path(), &first);
    write_live_swap(home.path(), &second);

    let initial = headless_in(home.path(), dir.path(), &first, &["s/a/b/", "wq"]);
    assert!(
        initial.status.success(),
        "the first file must save despite its swap; stderr {}",
        String::from_utf8_lossy(&initial.stderr)
    );
    assert_eq!(std::fs::read_to_string(&first).unwrap(), "b\n");

    let edited = headless_in(
        home.path(),
        dir.path(),
        &first,
        &["e second.txt", "s/a/b/", "wq"],
    );
    assert!(
        edited.status.success(),
        ":e must not read the second file's swap; stderr {}",
        String::from_utf8_lossy(&edited.stderr)
    );
    assert_eq!(std::fs::read_to_string(&second).unwrap(), "b\n");
}

/// A failed `:e` (here a directory, which fails the read) reports E484 as an
/// error: exit 1, the buffer stays on the first file and the following `:wq`
/// still writes the first file.
#[test]
fn headless_failed_edit_sets_exit_1() {
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("first.txt");
    std::fs::write(&path, "a\n").unwrap();
    std::fs::create_dir(dir.path().join("a_dir")).unwrap();

    let output = headless_in(home.path(), dir.path(), &path, &["e a_dir", "s/a/b/", "wq"]);

    assert_eq!(output.status.code(), Some(1), "expected exit 1");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("E484"),
        "stderr must carry the E484 open error; got: {stderr:?}"
    );
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "b\n",
        "the buffer must stay on the first file after the failed :e"
    );
}

/// An error that quotes a command shows its control characters as symbols.
#[test]
fn headless_errors_are_printed_without_control_characters() {
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    // Windows allows no control character in a file name.
    let name = if cfg!(unix) { "a\u{7}b.txt" } else { "ab.txt" };
    let path = dir.path().join(name);

    let output = headless_in(home.path(), dir.path(), &path, &["zz\u{7}q", "q!"]);

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("E492"), "got: {stderr:?}");
    assert!(stderr.contains("zz\u{2407}q"), "got: {stderr:?}");
    assert!(!stderr.contains('\u{7}'), "got: {stderr:?}");
}

/// A refused command line is quoted with control characters as symbols.
#[test]
fn a_usage_error_is_printed_without_control_characters() {
    let home = tempfile::tempdir().unwrap();
    let output = headless(home.path())
        .arg("--no\u{7}such")
        .output()
        .expect("hjkl binary");

    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("--no\u{2407}such"), "got: {stderr:?}");
    assert!(!stderr.contains('\u{7}'), "got: {stderr:?}");
}
