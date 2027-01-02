//! Stub `PATH` tools for tests that observe a spawned process.
//!
//! On Unix the helper puts a stub directory on `PATH` holding one executable
//! per program the commands spawn by bare name (`sh`, the grep backends, `git`,
//! `cargo`, `make`). Each stub appends its argv to a marker file and exits 0,
//! and `PATH` is replaced by the stub directory alone so no real tool can run.
//!
//! `PATH` is process-global: under `cargo nextest` (the project's runner) each
//! test is its own process and sees only its own values. Under `cargo test` the
//! tests of this binary share the process, so the spawn-observing tests need
//! `--test-threads=1` (or nextest) to be deterministic; `StubPath` restores
//! what it replaced on drop.

#![cfg(unix)]

/// Programs the stubs cover: every tool the walked commands spawn by bare
/// name (the shell-out path, the grep backends, git hunk apply, and `:make`'s
/// default `makeprg`).
const STUB_PROGRAMS: &[&str] = &["sh", "rg", "grep", "findstr", "git", "cargo", "make"];

/// The stubs that leave stdin alone: nothing pipes input to a search tool, and
/// the grep picker spawns them with the test's own stdin, which on a terminal
/// never reaches EOF.
const STDIN_UNREAD: &[&str] = &["rg", "grep", "findstr"];

/// The stub directory on `PATH` and the marker file the stubs write.
///
/// `PATH` is process-global; under `cargo nextest` (the project's runner) each
/// test is its own process, but under `cargo test` the override is visible to
/// every test thread in this binary until the guard drops.
pub(super) struct StubPath {
    stubs: tempfile::TempDir,
    marker: std::path::PathBuf,
    prev_path: Option<std::ffi::OsString>,
}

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

    pub(super) fn clear(&self) {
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

/// Write one stub: append its program and argv to `marker`, then exit 0. Unless
/// `name` is in [`STDIN_UNREAD`], it first drains stdin with a shell builtin, so
/// a writer piping to it (a `git apply` patch, an `sh` filter's input) never
/// sees EPIPE.
fn write_stub(dir: &std::path::Path, name: &str, marker: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt as _;
    let marker = marker.to_string_lossy().replace('\'', r"'\''");
    let drain = if STDIN_UNREAD.contains(&name) {
        ""
    } else {
        "while IFS= read -r _; do :; done\n"
    };
    let body = format!(
        "#!/bin/sh\n\
         {{ printf '%s' '{name}'; for a in \"$@\"; do printf ' %s' \"$a\"; done; printf '\\n'; }} >> '{marker}'\n\
         {drain}\
         exit 0\n"
    );
    let path = dir.join(name);
    std::fs::write(&path, body).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
}
