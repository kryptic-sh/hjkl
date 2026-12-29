//! Executable resolution and availability probing for external formatters.

use std::path::PathBuf;
use std::process::Command;
use std::process::Stdio;
use std::time::Duration;
use std::time::Instant;

/// Poll interval inside the wait loop.
pub const POLL_INTERVAL: Duration = Duration::from_millis(5);

/// Deadline for the `<tool> --version` availability probe so a hung binary
/// can't block the calling (often UI) thread forever.
const PROBE_TIMEOUT: Duration = Duration::from_secs(2);

/// Resolve `tool` to the executable path to spawn, searching `PATH`.
///
/// `Command::new` with a bare name only tries `.exe` on Windows, so tools npm
/// installs there — `.cmd` shims such as `prettier.cmd` — could never be
/// spawned and read as not installed. `which` applies `PATHEXT`. A tool that
/// does not resolve is `NotFound`, the same error a failed spawn gives.
pub fn resolve_tool(tool: &str) -> std::io::Result<PathBuf> {
    which::which(tool)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::NotFound, format!("{tool}: {e}")))
}

/// Run `<tool> --version` and wait up to [`PROBE_TIMEOUT`], killing (and
/// reaping) the child on timeout. `Ok(Some(status))` = it exited; `Ok(None)` =
/// it launched but timed out; `Err` = it could not be spawned.
fn probe_status(tool: &str) -> std::io::Result<Option<std::process::ExitStatus>> {
    let mut child = Command::new(resolve_tool(tool)?)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let deadline = Instant::now() + PROBE_TIMEOUT;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(None);
        }
        std::thread::sleep(POLL_INTERVAL);
    }
}

/// Return `true` when `tool` resolves on `PATH`. Implemented as a
/// `Command::new(tool).arg("--version")` probe so it works uniformly
/// across rustfmt / prettier / gofmt / ruff / shfmt / stylua / taplo.
///
/// Cheap (~few ms when the binary exists, errors instantly when not).
/// Call from the UI thread before submitting a [`crate::FormatJob`] so the
/// caller can fall back to a dumb local algorithm without burning the
/// worker.
pub fn is_tool_installed(tool: &str) -> bool {
    // Treat "spawn succeeded" as installed, regardless of exit status.
    // `probe_tool` runs `tool --version` and requires exit 0, which is
    // fine for rustfmt/prettier/stylua/ruff but breaks for shells like
    // dash that don't recognise `--version` (Ubuntu CI's `/bin/sh` is
    // dash → `is_tool_installed("sh")` was returning false despite sh
    // being present). The format dispatcher's only real question is
    // "can we launch this binary?" — the worker reports real errors
    // separately. Use `probe_tool` when you also need exit-code
    // diagnostics.
    // Spawn succeeded ⇒ launchable. Uses a timeout so a binary that hangs on
    // `--version` can't block this (often UI-thread) call forever.
    probe_status(tool).is_ok()
}

/// Detailed availability probe. Returns `Ok(())` when the tool runs and
/// exits 0 on `--version`, otherwise an error string describing what
/// went wrong (spawn failure with kind, or non-zero exit code). Use this
/// when the caller wants to surface diagnostics; [`is_tool_installed`]
/// is the convenience wrapper.
pub fn probe_tool(tool: &str) -> Result<(), String> {
    match probe_status(tool) {
        Ok(Some(status)) if status.success() => Ok(()),
        Ok(Some(status)) => Err(format!(
            "spawned but exited {}",
            status.code().map_or_else(|| "?".into(), |c| c.to_string())
        )),
        Ok(None) => Err(format!("timed out after {}s", PROBE_TIMEOUT.as_secs())),
        Err(e) => Err(format!("spawn failed: {} ({:?})", e, e.kind())),
    }
}

/// Write an executable script into a fresh temp dir that echoes its stdin
/// — a `.cmd` shim on Windows, the way npm installs tools there — and
/// return its path WITHOUT an extension, the way a formatter names it.
#[cfg(test)]
pub fn write_script_shim(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hjkl-mangler-shim-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    #[cfg(windows)]
    std::fs::write(dir.join(format!("{name}.cmd")), "@findstr \"^\"\r\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let script = dir.join(name);
        // Written by a child `sh`, never by this process: under
        // `cargo test` another test thread can fork while our write
        // handle is open, its child keeps that fd until its own `exec`,
        // and exec'ing the shim then fails with ETXTBSY.
        let status = std::process::Command::new("sh")
            .args(["-c", r#"printf '#!/bin/sh\ncat\n' > "$1""#, "sh"])
            .arg(&script)
            .status()
            .unwrap();
        assert!(status.success(), "writing the shim failed: {status}");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    dir.join(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_tool_installed_returns_true_for_sh() {
        // `sh` is on every POSIX system; can't run mangler tests where it's
        // absent so this is a safe positive assertion.
        assert!(
            is_tool_installed("sh"),
            "sh must resolve on PATH for the probe to function"
        );
    }

    #[test]
    fn is_tool_installed_returns_false_for_missing_tool() {
        assert!(
            !is_tool_installed("hjkl-mangler-definitely-not-a-real-tool-xyz"),
            "probe must return false for a tool not on PATH"
        );
    }

    #[test]
    fn is_tool_installed_finds_script_shims() {
        let shim = write_script_shim("probe");
        assert!(is_tool_installed(shim.to_str().unwrap()));
        let _ = std::fs::remove_dir_all(shim.parent().unwrap());
    }
}
