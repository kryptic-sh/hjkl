//! Behavioural walk of the command tables: every command that spawns a
//! process or reads the active buffer's file by name must declare the matching
//! need.
//!
//! The declarative rows in `command_table.rs` pin the need values; this file
//! drives each entry and observes the behaviour, so a handler that starts
//! spawning or reads the buffer's file without a declaration fails here.
//!
//! This walk covers `Needs::shell` and `Needs::file` only. `modifiable`,
//! `unsaved`, `special` and `window` are verified declaratively in
//! `tests/ex/command_table.rs` and partly through dispatch in
//! `tests/ex/needs.rs`.
//!
//! # How a spawn is observed
//!
//! On Unix the walk puts a stub directory on `PATH` holding one executable per
//! program the commands spawn by bare name (`sh`, the grep backends, `git`,
//! `cargo`, `make`). Each stub appends its argv to a marker file and exits 0,
//! and `PATH` is replaced by the stub directory alone so no real tool can run.
//! A command that spawns a program by bare name leaves a marker line; one that
//! does not leaves none. No walked site spawns by absolute path today; such a
//! spawn would bypass the stubs. The working directory is a temp dir entered
//! through [`Layout`].
//!
//! `PATH` and the working directory are process-global: under `cargo nextest`
//! (the project's runner) each test is its own process and sees only its own
//! values. Under `cargo test` the tests of this binary share the process, so
//! the spawn walk needs `--test-threads=1` (or nextest) to be deterministic;
//! `Layout` serializes the walk against the other cwd-mutating tests through
//! `CwdGuard` and both guards restore what they replaced on drop.
//!
//! Windows is not covered by the spawn walk: `std::process::Command::new("rg")`
//! resolves a bare name as only `rg.exe`, so a `.cmd` stub is never found, and
//! the shell-out path there spawns `%COMSPEC%` by absolute path. macOS is Unix
//! and runs the spawn walk; CI's Windows run keeps the portable classification
//! test and the declarative table tests.
//!
//! # How a file read is observed
//!
//! `needs.file` means a command resolves the active buffer's file name through
//! `App::resolve_read_path`, the seam `Needs::refuse` checks with
//! `App::refuse_unreadable_name`. The walk opens a file outside the working
//! directory, confines the filesystem policy for the thread
//! (`policy::with_fs_restricted_for_test`) and drives every entry: a command
//! that reports the `resolve_read_path` refusal is reading that file by name
//! and must declare `file`. The reverse is checked too: every entry that
//! declares `file` must actually produce the refusal on a driven row.
//!
//! What this cannot see: a handler that takes `slot_read_path` and treats the
//! refusal as "no file" silently still goes through `resolve_read_path` but
//! reports nothing, so it is not flagged; and the gate's refusal and a
//! handler's own `refuse_unreadable_name` guard print the same error. The
//! walk covers the seam's observable refusal, not every path a handler may
//! build. `:GitBlame` is a documented exception (its guard fires only when
//! blame is turned on; see `docs/backlog/gitblame-needs-guard.md`).

use std::collections::HashMap;
use std::path::Path;

use super::super::*;
use crate::app::command_table as table;

/// The refusal `App::resolve_read_path` composes for a name outside the working
/// directory under the confined fs policy (`policy::check_fs_path`).
const FILE_REFUSAL: &str = "is outside the working directory (blocked in RPC mode)";

/// The `:map`-family entries: each only parses key notation and edits the
/// in-memory keymap, so it neither reads a file nor spawns a process.
const MAP_VERBS: &[&str] = &[
    "map",
    "noremap",
    "nm",
    "nmap",
    "nnoremap",
    "nunmap",
    "nmapclear",
    "vmap",
    "vnoremap",
    "vunmap",
    "vmapclear",
    "xmap",
    "xnoremap",
    "xunmap",
    "xmapclear",
    "imap",
    "inoremap",
    "iunmap",
    "imapclear",
    "omap",
    "onoremap",
    "ounmap",
    "omapclear",
    "cmap",
    "cnoremap",
    "cunmap",
    "cmapclear",
    "tmap",
    "tnoremap",
    "tunmap",
    "tmapclear",
    "unmap",
    "mapclear",
];

const MAP_VERB_SKIP: &str =
    "keymap verbs only parse key notation and edit the in-memory keymap: no file read, no spawn";

/// The buffer a driven row opens.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
enum Fixture {
    /// An unnamed buffer seeded with `a\nb`.
    Plain,
    /// `a.txt` inside the workdir, with `other.txt` beside it.
    Named,
    /// `unstaged.txt` in a git repo: index matches HEAD, buffer and disk carry
    /// an unstaged change on row 1.
    RepoUnstaged,
    /// `staged.txt` in the same repo: index differs from HEAD on row 1, disk
    /// matches the index.
    RepoStaged,
}

/// How the walk drives one entry.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
enum Drive {
    /// Dispatch `cmd` on a fresh app built from `fixture`.
    Run { cmd: &'static str, fixture: Fixture },
    /// With the shell policy on, dispatch `cmd` only to prove the gate refuses
    /// it before its handler runs; the allowed path is not driven (`reason`).
    RefusalOnly {
        cmd: &'static str,
        reason: &'static str,
    },
}

struct Row {
    name: &'static str,
    drive: Drive,
    /// A conditional handler guard that stays out of `needs.file`; the walk
    /// still requires the refusal to appear, and the reason says why.
    file_exception: Option<&'static str>,
    /// The spawn happens on the picker's background scan, so the walk must
    /// advance the picker past its debounce before checking the marker.
    await_picker: bool,
}

const fn run(name: &'static str, cmd: &'static str, fixture: Fixture) -> Row {
    Row {
        name,
        drive: Drive::Run { cmd, fixture },
        file_exception: None,
        await_picker: false,
    }
}

/// A drive row whose command spawns from the picker's background thread.
const fn run_picker(name: &'static str, cmd: &'static str, fixture: Fixture) -> Row {
    Row {
        name,
        drive: Drive::Run { cmd, fixture },
        file_exception: None,
        await_picker: true,
    }
}

/// One row per table entry, in table order.
const ROWS: &[Row] = &[
    // App entries.
    run("write", "write", Fixture::Named),
    run("write!", "write!", Fixture::Named),
    run("wall", "wall", Fixture::Named),
    run("wall!", "wall!", Fixture::Named),
    run("qall", "qall", Fixture::Named),
    run("qall!", "qall!", Fixture::Named),
    run("wqall", "wqall", Fixture::Named),
    run("wqall!", "wqall!", Fixture::Named),
    run("xall", "xall", Fixture::Named),
    run("xall!", "xall!", Fixture::Named),
    run("x", "x", Fixture::Named),
    run("x!", "x!", Fixture::Named),
    run("set", "set nu", Fixture::Plain),
    run("b#", "b#", Fixture::Plain),
    run("debug", "debug", Fixture::Plain),
    run("LspDiagnostics", "LspDiagnostics", Fixture::Plain),
    // Host entries.
    run("tabnext", "tabnext", Fixture::Plain),
    run("split", "split", Fixture::Named),
    run("vsplit", "vsplit", Fixture::Named),
    run("close", "close", Fixture::Plain),
    run("tabnew", "tabnew", Fixture::Plain),
    run("tabprevious", "tabprevious", Fixture::Plain),
    run("tabclose", "tabclose", Fixture::Plain),
    run("tabmove", "tabmove 1", Fixture::Plain),
    run("only", "only", Fixture::Plain),
    run("bnext", "bnext", Fixture::Plain),
    run("bprevious", "bprevious", Fixture::Plain),
    run("bfirst", "bfirst", Fixture::Plain),
    run("blast", "blast", Fixture::Plain),
    run("buffers", "buffers", Fixture::Plain),
    run("clipboard", "clipboard", Fixture::Plain),
    run("picker", "picker", Fixture::Plain),
    run_picker("rg", "rg needle", Fixture::Plain),
    run("b", "b 1", Fixture::Plain),
    run("bpicker", "bpicker", Fixture::Plain),
    run("checktime", "checktime", Fixture::Named),
    run("DiffOrig", "DiffOrig", Fixture::Named),
    run("diffthis", "diffthis", Fixture::Plain),
    run("diffsplit", "diffsplit other.txt", Fixture::Named),
    run("diffoff", "diffoff", Fixture::Plain),
    run("vnew", "vnew", Fixture::Plain),
    run("new", "new", Fixture::Plain),
    run("tabfirst", "tabfirst", Fixture::Plain),
    run("tablast", "tablast", Fixture::Plain),
    run("tabonly", "tabonly", Fixture::Plain),
    run("tabs", "tabs", Fixture::Plain),
    run("resize", "resize +1", Fixture::Plain),
    run("vertical", "vertical resize +1", Fixture::Plain),
    run("Rename", "Rename Hello", Fixture::Plain),
    run("LspFormat", "LspFormat", Fixture::Named),
    run("GitDiff", "GitDiff", Fixture::RepoUnstaged),
    run("GitStage", "GitStage", Fixture::RepoUnstaged),
    run("GitRevert", "GitRevert", Fixture::RepoUnstaged),
    run("GitUnstage", "GitUnstage", Fixture::RepoStaged),
    Row {
        name: "GitBlame",
        drive: Drive::Run {
            cmd: "GitBlame",
            fixture: Fixture::RepoUnstaged,
        },
        file_exception: Some(
            "turns blame on conditionally: the guard stays in toggle_blame_column",
        ),
        await_picker: false,
    },
    run("LspCodeAction", "LspCodeAction", Fixture::Plain),
    run("LspInfo", "LspInfo", Fixture::Plain),
    Row {
        name: "Anvil",
        drive: Drive::RefusalOnly {
            cmd: "Anvil install taplo",
            reason: "an install runs in the background job pool and writes the XDG anvil store, \
                     so the allowed path is not driven here",
        },
        file_exception: None,
        await_picker: false,
    },
    run("notifications", "notifications", Fixture::Plain),
    run("syntax", "syntax", Fixture::Plain),
    run("colorscheme", "colorscheme dark", Fixture::Plain),
];

/// `hjkl-ex` builtins whose handler returns a quickfix effect that the app
/// spawns a search/build for. Driven by the `hjkl-ex` shell walk through
/// `App::dispatch_ex`.
const EX_APP_SPAWN_BUILTINS: &[&str] = &["grep", "lgrep", "make", "lmake"];

/// `hjkl-ex` builtins whose own handler spawns (`:r !cmd` runs the shell).
const EX_HANDLER_SPAWN_BUILTINS: &[&str] = &["read"];

/// `hjkl-ex` builtins left out of the no-arg walk, with the reason.
const EX_SKIPPED_BUILTINS: &[(&str, &str)] = &[("cd", "changes the process working directory")];

/// Programs the stubs cover: every tool the walked commands spawn by bare
/// name (the shell-out path, the grep backends, git hunk apply, and `:make`'s
/// default `makeprg`).
#[cfg(unix)]
const STUB_PROGRAMS: &[&str] = &["sh", "rg", "grep", "findstr", "git", "cargo", "make"];

/// Temp workdir with the fixture files and a git repo, entered as the process
/// working directory for the walk's lifetime.
struct Layout {
    root: tempfile::TempDir,
    outside: tempfile::TempDir,
    cwd: Option<crate::test_cwd::CwdGuard>,
}

impl Layout {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("a.txt"), "a\nb\n").unwrap();
        std::fs::write(root.path().join("other.txt"), "other\n").unwrap();
        std::fs::write(outside.path().join("escape.txt"), "one\ntwo\n").unwrap();
        init_repo(root.path());
        let cwd = crate::test_cwd::CwdGuard::enter(root.path());
        Self {
            root,
            outside,
            cwd: Some(cwd),
        }
    }
}

impl Drop for Layout {
    fn drop(&mut self) {
        // Restore the cwd (and release the serial lock) before the temp dirs
        // drop: Windows cannot remove a directory that is the process cwd.
        self.cwd.take();
    }
}

/// Build the repo the `:Git*` fixtures need: an initial commit of both files,
/// a staged change to `staged.txt` in the index, and an unstaged change to
/// `unstaged.txt` on disk.
fn init_repo(root: &Path) {
    std::fs::write(root.join("unstaged.txt"), "one\ntwo\n").unwrap();
    std::fs::write(root.join("staged.txt"), "one\ntwo\n").unwrap();
    let repo = git2::Repository::init(root).unwrap();
    {
        let mut index = repo.index().unwrap();
        index.add_path(Path::new("unstaged.txt")).unwrap();
        index.add_path(Path::new("staged.txt")).unwrap();
        index.write().unwrap();
        let tree_id = index.write_tree().unwrap();
        let tree = repo.find_tree(tree_id).unwrap();
        let sig = git2::Signature::now("hjkl test", "test@example.com").unwrap();
        repo.commit(Some("HEAD"), &sig, &sig, "init", &tree, &[])
            .unwrap();
    }
    std::fs::write(root.join("staged.txt"), "one\nTWELVE\n").unwrap();
    {
        let mut index = repo.index().unwrap();
        index.add_path(Path::new("staged.txt")).unwrap();
        index.write().unwrap();
    }
    std::fs::write(root.join("unstaged.txt"), "one\nTWO\n").unwrap();
}

/// Keep swap, undo and cursor stores off the user's XDG directories, as
/// `write_edit.rs` does.
fn quiet(mut app: App) -> App {
    app.disable_swapfiles();
    app.config.editor.undofile = false;
    app.config.editor.restore_cursor = false;
    app
}

#[cfg(unix)]
fn open_plain() -> App {
    let mut app = quiet(App::new(None, false, None, None).unwrap());
    seed_buffer(&mut app, "a\nb");
    app
}

#[cfg(unix)]
fn open_app(layout: &Layout, fixture: Fixture) -> App {
    match fixture {
        Fixture::Plain => open_plain(),
        Fixture::Named => {
            quiet(App::new(Some(layout.root.path().join("a.txt")), false, None, None).unwrap())
        }
        Fixture::RepoUnstaged => open_repo_app(layout, "unstaged.txt"),
        Fixture::RepoStaged => open_repo_app(layout, "staged.txt"),
    }
}

#[cfg(unix)]
fn open_repo_app(layout: &Layout, name: &str) -> App {
    let mut app = quiet(App::new(Some(layout.root.path().join(name)), false, None, None).unwrap());
    // The single-line change is on row 1; the hunk commands act on the row
    // under the cursor.
    app.active_editor_mut().jump_cursor(1, 0);
    app.sync_viewport_from_editor();
    app
}

/// An app whose active buffer names a file outside the working directory.
fn open_escaping_app(layout: &Layout) -> App {
    let path = layout.outside.path().join("escape.txt");
    let mut app = quiet(App::new(Some(path), false, None, None).unwrap());
    app.active_editor_mut().jump_cursor(1, 0);
    app.sync_viewport_from_editor();
    app
}

/// The stub directory on `PATH` and the marker file the stubs write.
///
/// `PATH` is process-global; under `cargo nextest` (the project's runner) each
/// test is its own process, but under `cargo test` the override is visible to
/// every test thread in this binary until the guard drops.
#[cfg(unix)]
pub(super) struct StubPath {
    stubs: tempfile::TempDir,
    marker: std::path::PathBuf,
    prev_path: Option<std::ffi::OsString>,
}

#[cfg(unix)]
impl StubPath {
    pub(super) fn new() -> Self {
        let stubs = tempfile::tempdir().unwrap();
        let marker = stubs.path().join("spawn.log");
        for name in STUB_PROGRAMS {
            write_stub(stubs.path(), name, &marker);
        }
        let prev_path = std::env::var_os("PATH");
        // SAFETY: test-only environment override. `cargo nextest` runs this
        // test in a process of its own; under `cargo test` the override is
        // process-global, held only for this sandbox's life with the serial
        // lock `Layout` took, and restored in `Drop`.
        unsafe { std::env::set_var("PATH", stubs.path()) };
        Self {
            stubs,
            marker,
            prev_path,
        }
    }

    fn clear(&self) {
        std::fs::write(&self.marker, b"").unwrap();
    }

    pub(super) fn lines(&self) -> Vec<String> {
        std::fs::read_to_string(&self.marker)
            .unwrap_or_default()
            .lines()
            .filter(|l| !l.is_empty())
            .map(String::from)
            .collect()
    }
}

#[cfg(unix)]
impl Drop for StubPath {
    fn drop(&mut self) {
        match self.prev_path.take() {
            // SAFETY: undo of the override in `new`; see the comment there.
            Some(path) => unsafe { std::env::set_var("PATH", path) },
            // SAFETY: undo of the override in `new`; see the comment there.
            None => unsafe { std::env::remove_var("PATH") },
        }
        let _ = &self.stubs;
    }
}

/// Write one stub: append its program and argv to `marker`, drain stdin with a
/// shell builtin (so a piped `git apply` patch never sees EPIPE before the
/// marker is written), exit 0.
#[cfg(unix)]
fn write_stub(dir: &Path, name: &str, marker: &Path) {
    use std::os::unix::fs::PermissionsExt as _;
    let marker = marker.to_string_lossy().replace('\'', r"'\''");
    let body = format!(
        "#!/bin/sh\n\
         {{ printf '%s' '{name}'; for a in \"$@\"; do printf ' %s' \"$a\"; done; printf '\\n'; }} >> '{marker}'\n\
         while IFS= read -r _; do :; done\n\
         exit 0\n"
    );
    let path = dir.join(name);
    std::fs::write(&path, body).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// Advance an open picker past its query debounce so `:rg`'s background scan
/// runs (the spawn happens on its own thread, so wave until the marker lands).
#[cfg(unix)]
fn await_picker_spawn(app: &mut App, path: &StubPath) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let Some(picker) = app.picker.as_mut() else {
            return;
        };
        let _ = picker.refresh();
        picker.tick(std::time::Instant::now() + std::time::Duration::from_secs(1));
        let _ = picker.refresh();
        if !path.lines().is_empty() || std::time::Instant::now() >= deadline {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// Every table entry has exactly one row: a drive row or a skip reason. A new
/// entry cannot compile into the table without a classification here.
#[test]
fn every_entry_is_classified_by_a_drive_or_a_skip() {
    let mut rows: HashMap<&str, &Row> = HashMap::new();
    for row in ROWS {
        assert!(
            rows.insert(row.name, row).is_none(),
            "duplicate walk row for `{}`",
            row.name
        );
    }
    for name in MAP_VERBS {
        assert!(
            !rows.contains_key(name),
            "`{name}` is a map verb and must not also have a row"
        );
    }
    for spec in table::entries() {
        if let Some(row) = rows.remove(spec.name) {
            match row.drive {
                Drive::Run { cmd, .. } | Drive::RefusalOnly { cmd, .. } => {
                    let word = table::word_of(cmd);
                    assert_eq!(
                        table::lookup(word).map(|s| s.name),
                        Some(spec.name),
                        "`{cmd}` must dispatch the `{}` entry",
                        spec.name
                    );
                }
            }
        } else {
            assert!(
                MAP_VERBS.contains(&spec.name),
                "`{}` has no walk row and is not a skipped map verb ({MAP_VERB_SKIP})",
                spec.name
            );
        }
    }
    let mut stale: Vec<&&str> = rows.keys().collect();
    stale.sort_unstable();
    assert!(stale.is_empty(), "walk rows name no table entry: {stale:?}");
    for name in MAP_VERBS {
        let spec = table::lookup(name)
            .unwrap_or_else(|| panic!("MAP_VERBS lists `{name}`, which is not a table entry"));
        assert_eq!(
            spec.needs,
            table::Needs::NONE,
            "map verb `{name}` must not declare any need"
        );
    }
    for row in ROWS {
        if let Drive::RefusalOnly { reason, .. } = row.drive {
            assert!(!reason.is_empty(), "`{}` has an empty reason", row.name);
        }
        if row.await_picker {
            assert!(
                matches!(row.drive, Drive::Run { .. }),
                "`{}` awaits a picker spawn on a row that is not driven",
                row.name
            );
        }
    }
}

/// Every `hjkl-ex` builtin is classified: one with a shell need has a spawn
/// drive row, and everything else is driven with no arguments and must spawn
/// nothing.
#[test]
fn every_ex_builtin_is_classified_for_shell_spawns() {
    let reg = hjkl_ex::default_registry::<crate::host::TuiHost>();
    let mut names: Vec<&str> = reg.iter().map(|c| c.name).collect();
    names.sort_unstable();

    for name in EX_APP_SPAWN_BUILTINS {
        assert!(
            names.binary_search(name).is_ok(),
            "EX_APP_SPAWN_BUILTINS lists `{name}`, which is not a registered builtin"
        );
        assert!(
            hjkl_ex::needs_of(name).shell,
            "`{name}` is driven as an app-side spawner but declares no shell need"
        );
    }
    for name in EX_HANDLER_SPAWN_BUILTINS {
        assert!(
            names.binary_search(name).is_ok(),
            "EX_HANDLER_SPAWN_BUILTINS lists `{name}`, which is not a registered builtin"
        );
    }
    assert!(
        hjkl_ex::read_needs("!printf x").shell,
        "`:r !cmd` must declare the shell need it is driven for"
    );
    for (name, reason) in EX_SKIPPED_BUILTINS {
        assert!(
            names.binary_search(name).is_ok(),
            "EX_SKIPPED_BUILTINS lists `{name}`, which is not a registered builtin"
        );
        assert!(!reason.is_empty(), "`{name}` has an empty skip reason");
    }
    for name in &names {
        let driven_with_args = EX_APP_SPAWN_BUILTINS.contains(name)
            || EX_HANDLER_SPAWN_BUILTINS.contains(name)
            || EX_SKIPPED_BUILTINS.iter().any(|(n, _)| n == name);
        if !driven_with_args {
            assert!(
                !hjkl_ex::needs_of(name).shell,
                "`{name}` declares a shell need but has no spawn drive row"
            );
        }
    }
}

/// A stub spawn must belong to an entry that declares `needs.shell`, and an
/// entry that declares `needs.shell` must actually spawn with its drive row.
#[cfg(unix)]
#[test]
fn every_command_that_spawns_declares_a_shell_need() {
    let layout = Layout::new();
    let path = StubPath::new();
    let mut failures: Vec<String> = Vec::new();

    for row in ROWS {
        let Drive::Run { cmd, fixture } = row.drive else {
            let spec = table::lookup(row.name).expect("row names a table entry");
            if spec.needs.shell == table::ShellRule::None {
                failures.push(format!(
                    "`{}` is refusal-only for its shell need but declares none ({:?})",
                    row.name, spec.needs
                ));
            }
            continue;
        };
        let spec = table::lookup(row.name).expect("row names a table entry");
        let declares_shell = spec.needs.shell != table::ShellRule::None;
        path.clear();
        let mut app = open_app(&layout, fixture);
        app.dispatch_ex(cmd);
        if row.await_picker && path.lines().is_empty() {
            await_picker_spawn(&mut app, &path);
        }
        let spawned = path.lines();
        if !spawned.is_empty() && !declares_shell {
            failures.push(format!(
                "`:{cmd}` spawned {spawned:?} but `{}` declares no shell need ({:?})",
                row.name, spec.needs
            ));
        }
        if spawned.is_empty() && declares_shell {
            failures.push(format!(
                "`:{cmd}` declares {:?} but spawned nothing",
                spec.needs.shell
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "spawn walk failures:\n{}",
        failures.join("\n")
    );
}

/// With shell-out disabled the app-table command that declares a shell need is
/// refused before its handler runs, and nothing spawns. `:Anvil` is driven here
/// only: the refusal must also leave the install pool untouched.
#[cfg(unix)]
#[test]
fn declared_shell_commands_refuse_before_spawning_when_shell_is_disabled() {
    let layout = Layout::new();
    let path = StubPath::new();
    let mut failures: Vec<String> = Vec::new();

    for row in ROWS {
        let (cmd, fixture) = match row.drive {
            Drive::Run { cmd, fixture } => (cmd, fixture),
            Drive::RefusalOnly { cmd, .. } => (cmd, Fixture::Plain),
        };
        let spec = table::lookup(row.name).expect("row names a table entry");
        let expected: String = match spec.needs.shell {
            table::ShellRule::None => continue,
            table::ShellRule::ShellOut => crate::app::command_table::SHELL_OUT_DISABLED.to_string(),
            table::ShellRule::ShellCommands => {
                format!("E: {}", hjkl_ex::SHELL_COMMANDS_DISABLED)
            }
        };
        path.clear();
        let mut app = open_app(&layout, fixture);
        hjkl_engine::policy::with_shell_disabled_for_test(|| app.dispatch_ex(cmd));
        if !path.lines().is_empty() {
            failures.push(format!(
                "`:{cmd}` spawned {:?} while shell-out was disabled",
                path.lines()
            ));
        }
        let msg = app.bus.last_body_or_empty();
        if msg != expected.as_str() {
            failures.push(format!(
                "`:{cmd}` refused with {msg:?}, expected {expected:?}"
            ));
        }
        if row.name == "Anvil" && !app.anvil_handles.is_empty() {
            failures.push("a refused `:Anvil` queued an install job".to_string());
        }
    }
    assert!(
        failures.is_empty(),
        "shell-disabled refusal failures:\n{}",
        failures.join("\n")
    );
}

/// The `hjkl-ex` shell builtins: each spawns when the policy allows it, and
/// none spawns when shell-out is disabled — the refusal comes from the
/// declared need, not from the handler.
#[cfg(unix)]
#[test]
fn ex_shell_builtins_spawn_only_where_declared_and_refuse_when_disabled() {
    let _layout = Layout::new();
    let path = StubPath::new();
    let drives: &[(&str, &str, hjkl_ex::Needs)] = &[
        ("!printf x", "!", hjkl_ex::shell_filter_needs(false)),
        ("%!printf x", "%!", hjkl_ex::shell_filter_needs(true)),
        ("r !printf x", "read", hjkl_ex::read_needs("!printf x")),
        ("grep needle", "grep", hjkl_ex::needs_of("grep")),
        ("lgrep needle", "lgrep", hjkl_ex::needs_of("lgrep")),
        ("make", "make", hjkl_ex::needs_of("make")),
        ("lmake", "lmake", hjkl_ex::needs_of("lmake")),
    ];
    let mut failures: Vec<String> = Vec::new();

    for &(cmd, label, needs) in drives {
        if !needs.shell {
            failures.push(format!(
                "`:{cmd}` is driven as a spawner but `{label}` declares no shell need"
            ));
        }
        path.clear();
        let mut app = open_plain();
        app.dispatch_ex(cmd);
        let spawned = path.lines();
        if spawned.is_empty() {
            failures.push(format!(
                "`:{cmd}` spawned nothing though `{label}` declares a shell need"
            ));
        }

        path.clear();
        let mut app = open_plain();
        hjkl_engine::policy::with_shell_disabled_for_test(|| app.dispatch_ex(cmd));
        if !path.lines().is_empty() {
            failures.push(format!(
                "`:{cmd}` spawned {:?} while shell-out was disabled",
                path.lines()
            ));
        }
        let expected = format!("E: {}", hjkl_ex::SHELL_COMMANDS_DISABLED);
        let msg = app.bus.last_body_or_empty();
        if msg != expected.as_str() {
            failures.push(format!(
                "`:{cmd}` refused with {msg:?}, expected {expected:?}"
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "hjkl-ex shell walk failures:\n{}",
        failures.join("\n")
    );
}

/// `hjkl-ex` builtins that neither spawn in their handler nor declare a shell
/// need spawn nothing when driven with no arguments.
#[cfg(unix)]
#[test]
fn ex_builtins_without_a_shell_need_never_spawn() {
    let _layout = Layout::new();
    let path = StubPath::new();
    let reg = hjkl_ex::default_registry::<crate::host::TuiHost>();
    let mut failures: Vec<String> = Vec::new();

    for cmd in reg.iter() {
        let name = cmd.name;
        if EX_APP_SPAWN_BUILTINS.contains(&name)
            || EX_HANDLER_SPAWN_BUILTINS.contains(&name)
            || EX_SKIPPED_BUILTINS.iter().any(|(n, _)| *n == name)
        {
            continue;
        }
        path.clear();
        let mut app = open_plain();
        let _ = hjkl_ex::try_dispatch(&reg, app.active_editor_mut(), name);
        let spawned = path.lines();
        if !spawned.is_empty() {
            failures.push(format!(
                "`:{name}` spawned {spawned:?} but declares no shell need"
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "no-arg builtin walk failures:\n{}",
        failures.join("\n")
    );
}

/// A command that reads the active buffer's file by name must declare
/// `needs.file`; every entry that declares it must actually refuse an escaping
/// name on its drive row.
#[test]
fn a_command_that_reads_the_active_buffer_file_declares_a_file_need() {
    let layout = Layout::new();
    let mut failures: Vec<String> = Vec::new();

    for row in ROWS {
        let Drive::Run { cmd, .. } = row.drive else {
            continue;
        };
        let spec = table::lookup(row.name).expect("row names a table entry");
        let mut app = open_escaping_app(&layout);
        let refused = hjkl_engine::policy::with_fs_restricted_for_test(|| {
            app.dispatch_ex(cmd);
            app.bus
                .history()
                .any(|h| h.display_body().contains(FILE_REFUSAL))
        });
        match (refused, spec.needs.file, row.file_exception) {
            (true, true, _) | (false, false, None) | (true, false, Some(_)) => {}
            (false, false, Some(_)) => failures.push(format!(
                "`:{cmd}` is marked a file exception but no longer refuses an escaping name"
            )),
            (true, false, None) => failures.push(format!(
                "`:{cmd}` refuses an escaping buffer name (reads the active buffer's file) \
                 but `{}` declares no file need ({:?})",
                row.name, spec.needs
            )),
            (false, true, _) => failures.push(format!(
                "`:{cmd}` declares a file need but did not refuse an escaping buffer name"
            )),
        }
    }
    for row in ROWS {
        if row.file_exception.is_some() {
            let spec = table::lookup(row.name).expect("row names a table entry");
            if spec.needs.file {
                failures.push(format!(
                    "`{}` is marked a file exception but now declares the file need",
                    row.name
                ));
            }
        }
    }
    // A declared file need must be exercised by a driven row, not only carried
    // by a skip or refusal-only row.
    for spec in table::entries() {
        if spec.needs.file
            && !ROWS
                .iter()
                .any(|r| r.name == spec.name && matches!(r.drive, Drive::Run { .. }))
        {
            failures.push(format!(
                "`{}` declares a file need but no driven row exercises it",
                spec.name
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "file-need walk failures:\n{}",
        failures.join("\n")
    );
}

/// The other side of the file walk: under the same confined policy a buffer
/// whose name is inside the working directory is not refused, so the refusal
/// tracks the escaping name rather than the policy alone.
#[test]
fn a_buffer_inside_the_working_directory_is_not_refused() {
    let layout = Layout::new();
    let mut failures: Vec<String> = Vec::new();
    let mut diff_orig_opened = false;

    for row in ROWS {
        let Drive::Run { cmd, .. } = row.drive else {
            continue;
        };
        let mut app =
            quiet(App::new(Some(layout.root.path().join("a.txt")), false, None, None).unwrap());
        let refused = hjkl_engine::policy::with_fs_restricted_for_test(|| {
            app.dispatch_ex(cmd);
            app.bus
                .history()
                .any(|h| h.display_body().contains(FILE_REFUSAL))
        });
        if refused {
            failures.push(format!(
                "`:{cmd}` refused a buffer inside the working directory"
            ));
        }
        if row.name == "DiffOrig" {
            // Positive control: the command actually ran past the policy gate.
            diff_orig_opened = app.layout().leaves().len() > 1;
        }
    }
    if !diff_orig_opened {
        failures.push(
            "`:DiffOrig` did not open its diff split on a buffer inside the working directory"
                .to_string(),
        );
    }
    assert!(
        failures.is_empty(),
        "safe-name walk failures:\n{}",
        failures.join("\n")
    );
}
