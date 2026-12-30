//! Formatter trait, built-in formatter implementations, and subprocess runner.

use std::io::Write as _;
use std::path::Path;
use std::path::PathBuf;
use std::process::Child;
use std::process::Command;
use std::process::ExitStatus;
use std::process::Stdio;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;
use std::time::Instant;

use crate::probe::POLL_INTERVAL;
use crate::probe::resolve_tool;
use crate::range::RangeSpec;
use crate::range::byte_to_utf16;
use crate::range::row_range_to_byte_range;

/// Maximum time we wait for a formatter subprocess before giving up.
/// 30 s is generous enough for rustfmt on very large files (10k+ LOC)
/// without making a hung formatter feel permanent.
const FORMAT_TIMEOUT: Duration = Duration::from_secs(30);

/// Cap on a formatter's stdout/stderr. A runaway formatter that streams more
/// than this is treated as an error rather than buffered into unbounded memory.
const MAX_FORMATTER_OUTPUT: usize = 64 * 1024 * 1024;

/// Read a child pipe to EOF, capping the buffer at `max` bytes. A formatter
/// that streams more than `max` errors out instead of allocating without
/// bound; the pipe is still drained afterward so the child can't deadlock on a
/// full stdout buffer before the caller's timeout fires.
fn read_capped(mut r: impl std::io::Read, max: usize) -> std::io::Result<Vec<u8>> {
    use std::io::Read as _;
    let mut buf = Vec::new();
    (&mut r).take(max as u64 + 1).read_to_end(&mut buf)?;
    if buf.len() > max {
        let mut sink = [0u8; 8192];
        while r.read(&mut sink)? > 0 {}
        return Err(std::io::Error::other("formatter output exceeds size limit"));
    }
    Ok(buf)
}

// ── Error type ────────────────────────────────────────────────────────────────

/// Errors returned by [`Formatter::format`].
#[derive(Debug)]
pub enum FormatError {
    /// Tool is not installed / not on `PATH`. Carries the tool name.
    NotInstalled(String),
    /// Formatter exceeded the [`FORMAT_TIMEOUT`].
    Timeout,
    /// Formatter exited with non-zero status. Carries captured stderr text.
    SyntaxError(String),
    /// I/O error while spawning or communicating with the subprocess.
    Io(std::io::Error),
}

impl std::fmt::Display for FormatError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotInstalled(name) => write!(f, "{name}: not installed"),
            Self::Timeout => write!(f, "formatter timed out (>30 s)"),
            Self::SyntaxError(msg) => write!(f, "formatter error: {msg}"),
            Self::Io(e) => write!(f, "I/O error: {e}"),
        }
    }
}

impl std::error::Error for FormatError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            _ => None,
        }
    }
}

// ── Formatter trait ───────────────────────────────────────────────────────────

/// Formats source by invoking an external subprocess.
///
/// Implementations are expected to:
/// - Spawn the tool as a child process with `cwd = project_root`.
/// - Pipe `source` to the child's stdin.
/// - Read the formatted result from stdout.
/// - Return [`FormatError::Timeout`] if the child does not complete within 30 s.
/// - Return [`FormatError::SyntaxError`] on non-zero exit status.
/// - Return [`FormatError::NotInstalled`] when `spawn` returns `NotFound`.
///
/// When `range` is `Some`, implementations that have native range support
/// (`prettier`, `stylua`, `ruff`) will emit the appropriate range flags.
/// All of these tools return the **whole file** with only in-range lines
/// reformatted — the output is safe to install directly via
/// `set_content_undoable`.
///
/// Implementations without native range support ignore `range` and always
/// reformat the whole file (same as `range = None`).
///
/// **This call blocks the calling thread.** Do not invoke on a UI thread
/// without wrapping in a background task. Async dispatch is tracked in #118.
pub trait Formatter: Send + Sync {
    /// Format `source`. Returns the formatted whole-file content or an error.
    ///
    /// `project_root` is used as the working directory so formatters that
    /// walk up looking for config files (e.g. `prettier`, `rustfmt`) find
    /// the project's config.
    ///
    /// `range` is an optional hint to restrict formatting to a row range.
    /// Formatters with native range support (`prettier`, `stylua`, `ruff`)
    /// honour it; others ignore it and always reformat the whole file.
    fn format(
        &self,
        source: &str,
        project_root: &Path,
        range: Option<RangeSpec>,
    ) -> Result<String, FormatError>;

    /// Human-readable name of the underlying tool (e.g. `"rustfmt"`,
    /// `"prettier"`). Used by callers to probe availability via
    /// [`crate::is_tool_installed`] before spending a worker slot on a job
    /// that would fail with [`FormatError::NotInstalled`].
    fn tool_name(&self) -> &str;
}

// ── Shared subprocess helper ──────────────────────────────────────────────────

/// A formatter that pipes stdin → stdout with no range support.
///
/// `args[0]` is the program name; `args[1..]` are its arguments.
/// The caller supplies `args` as a `&'static [&'static str]` so no allocation
/// is needed per call. Range is always ignored — the whole file is reformatted.
///
/// For prettier-style `--stdin-filepath`, the path must be supplied at
/// format-call time. Use [`PrettierFormatter`] instead which accepts the
/// buffer path dynamically.
pub struct StdinFormatter {
    /// Program + static args (e.g. `["rustfmt", "--emit", "stdout"]`).
    pub args: &'static [&'static str],
    /// Human-readable tool name for error messages.
    pub tool_name: &'static str,
}

impl Formatter for StdinFormatter {
    fn format(
        &self,
        source: &str,
        project_root: &Path,
        _range: Option<RangeSpec>,
    ) -> Result<String, FormatError> {
        run_formatter(self.tool_name, self.args, &[], source, project_root)
    }
    fn tool_name(&self) -> &str {
        self.tool_name
    }
}

/// A prettier formatter that injects the buffer file path and optional byte-range flags.
///
/// Used for `prettier --stdin-filepath <path> [--range-start <s> --range-end <e>]`.
/// When `range` is `Some`, emits `--range-start` and `--range-end` as byte offsets
/// derived from the row range. Prettier returns the **whole file** with only
/// in-range content reformatted, so the output is safe to install directly.
pub struct PrettierFormatter {
    /// The file path to pass as `--stdin-filepath`.
    pub file_path: PathBuf,
}

impl Formatter for PrettierFormatter {
    fn format(
        &self,
        source: &str,
        project_root: &Path,
        range: Option<RangeSpec>,
    ) -> Result<String, FormatError> {
        let path_str = self.file_path.to_string_lossy().into_owned();
        let base_args: &[&str] = &["prettier", "--stdin-filepath"];

        if let Some(range) = range {
            let (start_byte, end_byte) = row_range_to_byte_range(source, range);
            // Prettier's --range-start/--range-end are JS string offsets
            // (UTF-16 code units), not byte offsets; any non-ASCII before the
            // range would otherwise reformat the wrong region. (Stylua below
            // genuinely takes bytes, so it is left as-is.)
            let start_str = byte_to_utf16(source, start_byte).to_string();
            let end_str = byte_to_utf16(source, end_byte).to_string();
            run_formatter(
                "prettier",
                base_args,
                &[
                    path_str.as_str(),
                    "--range-start",
                    start_str.as_str(),
                    "--range-end",
                    end_str.as_str(),
                ],
                source,
                project_root,
            )
        } else {
            run_formatter(
                "prettier",
                base_args,
                &[path_str.as_str()],
                source,
                project_root,
            )
        }
    }
    fn tool_name(&self) -> &str {
        "prettier"
    }
}

/// A stylua formatter with native byte-range support.
///
/// When `range` is `Some`, emits `--range-start <s> --range-end <e>` as byte
/// offsets. Stylua returns the **whole file** with only in-range content
/// reformatted. When `range` is `None`, reformats the whole file.
pub struct StyluaFormatter;

impl Formatter for StyluaFormatter {
    fn format(
        &self,
        source: &str,
        project_root: &Path,
        range: Option<RangeSpec>,
    ) -> Result<String, FormatError> {
        let base_args: &[&str] = &["stylua", "-"];

        if let Some(range) = range {
            let (start_byte, end_byte) = row_range_to_byte_range(source, range);
            let start_str = start_byte.to_string();
            let end_str = end_byte.to_string();
            run_formatter(
                "stylua",
                base_args,
                &[
                    "--range-start",
                    start_str.as_str(),
                    "--range-end",
                    end_str.as_str(),
                ],
                source,
                project_root,
            )
        } else {
            run_formatter("stylua", base_args, &[], source, project_root)
        }
    }
    fn tool_name(&self) -> &str {
        "stylua"
    }
}

/// A ruff formatter with native line:col range support.
///
/// When `range` is `Some`, emits `--range <start_line>:<start_col>-<end_line>:<end_col>`
/// using 1-based line numbers. The end line is `end_row + 2` (exclusive) so that the
/// inclusive 0-based `end_row` is fully covered. Ruff returns the **whole file** with
/// only in-range content reformatted. When `range` is `None`, reformats the whole file.
pub struct RuffFormatter;

impl Formatter for RuffFormatter {
    fn format(
        &self,
        source: &str,
        project_root: &Path,
        range: Option<RangeSpec>,
    ) -> Result<String, FormatError> {
        let base_args: &[&str] = &["ruff", "format", "-"];

        if let Some(range) = range {
            // Ruff uses 1-based line numbers. start_row is 0-based, so start
            // line is start_row + 1. The end is exclusive in ruff's semantics,
            // so to cover the inclusive end_row (0-based), end line is end_row + 2.
            let start_line = range.start_row + 1;
            let end_line = range.end_row + 2;
            let range_str = format!("{start_line}:1-{end_line}:1");
            run_formatter(
                "ruff",
                base_args,
                &["--range", range_str.as_str()],
                source,
                project_root,
            )
        } else {
            run_formatter("ruff", base_args, &[], source, project_root)
        }
    }
    fn tool_name(&self) -> &str {
        "ruff"
    }
}

/// Rust-specific formatter — invokes `rustfmt` with `--edition` set from the
/// project's `Cargo.toml`. Necessary because `rustfmt` reading from stdin
/// can't auto-discover `rustfmt.toml` (no file path → no config search root)
/// and defaults to edition 2015, which rejects modern syntax (let chains,
/// async closures, etc).
///
/// Resolution order for the edition:
/// 1. `[package].edition` in the nearest `Cargo.toml` (walks up `project_root`).
/// 2. `[workspace.package].edition` if no package edition.
/// 3. Defaults to `2024` — the current stable edition.
///
/// Range is always ignored — rustfmt has no stable range flag.
pub struct RustFormatter;

impl Formatter for RustFormatter {
    fn format(
        &self,
        source: &str,
        project_root: &Path,
        _range: Option<RangeSpec>,
    ) -> Result<String, FormatError> {
        let edition = detect_rust_edition(project_root).unwrap_or_else(|| "2024".to_string());
        let edition_arg = format!("--edition={edition}");
        run_formatter(
            "rustfmt",
            &["rustfmt", "--emit", "stdout"],
            &[edition_arg.as_str()],
            source,
            project_root,
        )
    }
    fn tool_name(&self) -> &str {
        "rustfmt"
    }
}

/// Walk up from `start` looking for `Cargo.toml` and parse `[package].edition`
/// (or `[workspace.package].edition`). Returns `None` when no `Cargo.toml` is
/// found or the file has no edition field.
///
/// Tiny TOML parser — only looks for `edition = "20XX"` under the right table
/// header. Avoids pulling in the `toml` crate just for this one field.
fn detect_rust_edition(start: &Path) -> Option<String> {
    let mut cur = start.to_owned();
    loop {
        let manifest = cur.join("Cargo.toml");
        if manifest.is_file()
            && let Ok(text) = std::fs::read_to_string(&manifest)
            && let Some(ed) = parse_edition_from_cargo_toml(&text)
        {
            return Some(ed);
        }
        if !cur.pop() {
            return None;
        }
    }
}

fn parse_edition_from_cargo_toml(text: &str) -> Option<String> {
    let mut current_table = String::new();
    let mut package_edition: Option<String> = None;
    let mut workspace_package_edition: Option<String> = None;

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            current_table = rest.trim().to_string();
            continue;
        }
        // Match `edition = "..."` ONLY. Reject `edition.workspace = true`
        // (the workspace-inheritance shorthand) — that would parse as
        // edition=true and rustfmt rejects "Invalid value for --edition".
        if let Some(rest) = line.strip_prefix("edition")
            && rest.starts_with(|c: char| c.is_whitespace() || c == '=')
            && let Some(eq_idx) = rest.find('=')
        {
            let val = rest[eq_idx + 1..]
                .trim()
                .trim_matches(|c| c == '"' || c == '\'');
            match current_table.as_str() {
                "package" => package_edition = Some(val.to_string()),
                "workspace.package" => workspace_package_edition = Some(val.to_string()),
                _ => {}
            }
        }
    }

    package_edition.or(workspace_package_edition)
}

#[cfg(test)]
mod edition_tests {
    use super::*;

    #[test]
    fn parse_edition_finds_package_edition() {
        let toml = r#"
[package]
name = "x"
edition = "2024"
"#;
        assert_eq!(parse_edition_from_cargo_toml(toml).as_deref(), Some("2024"));
    }

    #[test]
    fn parse_edition_finds_workspace_package_edition() {
        let toml = r#"
[workspace.package]
edition = "2021"
"#;
        assert_eq!(parse_edition_from_cargo_toml(toml).as_deref(), Some("2021"));
    }

    #[test]
    fn parse_edition_returns_none_when_missing() {
        let toml = r#"
[package]
name = "x"
"#;
        assert_eq!(parse_edition_from_cargo_toml(toml), None);
    }

    #[test]
    fn parse_edition_handles_single_quotes() {
        let toml = r#"
[package]
edition = '2024'
"#;
        assert_eq!(parse_edition_from_cargo_toml(toml).as_deref(), Some("2024"));
    }

    #[test]
    fn parse_edition_skips_edition_in_other_tables() {
        // `edition` under `[dependencies.foo]` etc must NOT be picked up.
        let toml = r#"
[dependencies.foo]
edition = "2021"

[package]
name = "x"
edition = "2024"
"#;
        assert_eq!(parse_edition_from_cargo_toml(toml).as_deref(), Some("2024"));
    }

    /// Regression: `edition.workspace = true` is the workspace-inheritance
    /// shorthand (used by every member crate in a workspace) and must NOT be
    /// matched as `edition = true` — rustfmt rejects "Invalid value for --edition".
    #[test]
    fn parse_edition_ignores_dot_workspace_shorthand() {
        let toml = r#"
[package]
name = "x"
edition.workspace = true
"#;
        assert_eq!(
            parse_edition_from_cargo_toml(toml),
            None,
            "edition.workspace shorthand must NOT match the bare `edition = ...` rule"
        );
    }

    /// And when both a member crate's Cargo.toml has the shorthand AND a
    /// workspace root has a real `[workspace.package].edition`, the walk-up
    /// must skip the shorthand-only file and find the real value above.
    #[test]
    fn parse_edition_workspace_inheritance_resolves_to_workspace_edition() {
        let member = r#"
[package]
name = "member"
edition.workspace = true
"#;
        let root = r#"
[workspace.package]
edition = "2024"
"#;
        assert_eq!(parse_edition_from_cargo_toml(member), None);
        assert_eq!(parse_edition_from_cargo_toml(root).as_deref(), Some("2024"));
    }
}

// ── Core subprocess runner ────────────────────────────────────────────────────

/// Spawn the formatter, pipe `source` to stdin, wait up to 30 s, return stdout.
///
/// `static_args` are the compile-time arg list (including argv[0] = program).
/// `extra_args` are appended after `static_args` (e.g. the file path for
/// prettier). Both slices may be empty.
///
/// # Errors
///
/// - [`FormatError::NotInstalled`] — `spawn` returns `ErrorKind::NotFound`.
/// - [`FormatError::Io`] — any other I/O error.
/// - [`FormatError::Timeout`] — child still running after [`FORMAT_TIMEOUT`].
/// - [`FormatError::SyntaxError`] — child exits with non-zero status; stderr
///   is captured and included in the error.
fn run_formatter(
    tool_name: &str,
    static_args: &[&str],
    extra_args: &[&str],
    source: &str,
    project_root: &Path,
) -> Result<String, FormatError> {
    run_formatter_with_timeout(
        tool_name,
        static_args,
        extra_args,
        source,
        project_root,
        FORMAT_TIMEOUT,
    )
}

/// [`run_formatter`] with an explicit timeout — split out so tests can
/// exercise the timeout path without waiting the full [`FORMAT_TIMEOUT`].
fn run_formatter_with_timeout(
    tool_name: &str,
    static_args: &[&str],
    extra_args: &[&str],
    source: &str,
    project_root: &Path,
    timeout: Duration,
) -> Result<String, FormatError> {
    let mut child = spawn_formatter(tool_name, static_args, extra_args, project_root)?;
    let mut pipes = feed_and_read(&mut child, source, tool_name);
    let status = wait_for_child(&mut child, timeout, pipes.stdin.take())?;
    formatter_result(tool_name, status, pipes)
}

/// Spawn the formatter subprocess with its stdio piped.
fn spawn_formatter(
    tool_name: &str,
    static_args: &[&str],
    extra_args: &[&str],
    project_root: &Path,
) -> Result<Child, FormatError> {
    let (program, rest) = match static_args {
        [] => {
            return Err(FormatError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "formatter args must not be empty",
            )));
        }
        [prog, rest @ ..] => (*prog, rest),
    };

    tracing::debug!(tool = tool_name, ?project_root, "spawning formatter");

    // An empty path as the working directory makes `spawn()` fail with
    // `ErrorKind::NotFound` — which we'd misreport as `NotInstalled`. A bare
    // relative filename (`foo.toml`) yields `Path::parent() == Some("")`, so
    // callers can hand us an empty root; fall back to `.` (the process cwd).
    let cwd: &Path = if project_root.as_os_str().is_empty() {
        Path::new(".")
    } else {
        project_root
    };

    let Ok(program) = resolve_tool(program) else {
        return Err(FormatError::NotInstalled(tool_name.to_owned()));
    };
    match Command::new(program)
        .args(rest)
        .args(extra_args)
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(c) => Ok(c),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            Err(FormatError::NotInstalled(tool_name.to_owned()))
        }
        Err(e) => Err(FormatError::Io(e)),
    }
}

/// Pipes attached to a running formatter: the stdout/stderr reader threads and
/// the stdin writer thread.
struct FormatterPipes {
    stdout: JoinHandle<std::io::Result<Vec<u8>>>,
    stderr: JoinHandle<std::io::Result<Vec<u8>>>,
    stdin: Option<JoinHandle<()>>,
}

/// Start the stdout/stderr reader threads and the stdin writer thread.
fn feed_and_read(child: &mut Child, source: &str, tool_name: &str) -> FormatterPipes {
    // Drain stdout / stderr concurrently in background threads.
    //
    // CRITICAL: without this, a formatter whose output (or the partial
    // output before it errors) exceeds the OS pipe buffer (typically
    // 64 KiB on Linux) deadlocks — the child blocks writing stdout, we
    // block in `try_wait` waiting for the child to exit, neither side
    // moves. Read pipes in dedicated threads so they always drain.
    let stdout = child.stdout.take().expect("stdout was piped");
    let stderr = child.stderr.take().expect("stderr was piped");
    let stdout_handle = std::thread::spawn(move || read_capped(stdout, MAX_FORMATTER_OUTPUT));
    let stderr_handle = std::thread::spawn(move || read_capped(stderr, MAX_FORMATTER_OUTPUT));

    // Write source to stdin in a background thread, then close it so the
    // formatter sees EOF.
    //
    // CRITICAL: the write must not happen on this thread. A hung formatter
    // that never reads stdin leaves `write_all` blocked forever once `source`
    // exceeds the OS pipe buffer (typically 64 KiB on Linux) — and that block
    // would happen *before* the timeout loop in `wait_for_child` starts,
    // wedging the caller permanently.
    //
    // Tolerate `BrokenPipe` — the child may have already errored and closed
    // its end before we finished writing (e.g. rustfmt rejecting a bad flag,
    // shfmt parser hitting an error mid-stream). The real error is in stderr;
    // the reader threads will surface it. Other write errors are logged and
    // the child's exit status decides the outcome.
    let stdin_handle = child.stdin.take().map(|mut stdin| {
        let source = source.as_bytes().to_vec();
        let tool = tool_name.to_owned();
        std::thread::spawn(move || {
            match stdin.write_all(&source) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => {
                    tracing::debug!(
                        tool = %tool,
                        "stdin closed early; child likely errored — reading stderr"
                    );
                }
                Err(e) => {
                    tracing::debug!(tool = %tool, error = %e, "stdin write failed");
                }
            }
            // Drop closes the handle — formatter sees EOF.
        })
    });

    FormatterPipes {
        stdout: stdout_handle,
        stderr: stderr_handle,
        stdin: stdin_handle,
    }
}

/// Poll for child exit until `timeout`, killing and reaping it on timeout.
fn wait_for_child(
    child: &mut Child,
    timeout: Duration,
    stdin_handle: Option<JoinHandle<()>>,
) -> Result<Option<ExitStatus>, FormatError> {
    // Poll for child exit with deadline. Reader threads drain pipes the
    // whole time so the child can never block on a full stdout buffer.
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait().map_err(FormatError::Io)? {
            Some(s) => break Some(s),
            None => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    // Reap the killed child — `kill()` alone leaves a zombie
                    // process until the editor exits.
                    let _ = child.wait();
                    break None;
                }
                std::thread::sleep(POLL_INTERVAL);
            }
        }
    };

    // The child is dead (exited or killed + reaped), so its stdin read end is
    // closed and the writer thread unblocks promptly (EPIPE at worst).
    if let Some(h) = stdin_handle {
        let _ = h.join();
    }

    Ok(status)
}

/// Map the child's exit status and captured pipes to the formatter result.
fn formatter_result(
    tool_name: &str,
    status: Option<ExitStatus>,
    pipes: FormatterPipes,
) -> Result<String, FormatError> {
    let Some(status) = status else {
        tracing::warn!(tool = tool_name, "formatter timed out");
        return Err(FormatError::Timeout);
    };

    // Child exited — join reader threads to get the bytes.
    let stdout_bytes = pipes
        .stdout
        .join()
        .expect("stdout reader thread panicked")
        .map_err(FormatError::Io)?;
    let stderr_bytes = pipes
        .stderr
        .join()
        .expect("stderr reader thread panicked")
        .map_err(FormatError::Io)?;

    if status.success() {
        let formatted = String::from_utf8(stdout_bytes).map_err(|e| {
            FormatError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                e.to_string(),
            ))
        })?;
        tracing::debug!(tool = tool_name, "formatter succeeded");
        Ok(formatted)
    } else {
        let stderr = String::from_utf8_lossy(&stderr_bytes).into_owned();
        tracing::debug!(tool = tool_name, %stderr, "formatter failed");
        Err(FormatError::SyntaxError(stderr))
    }
}

// ── Built-in formatter registry ───────────────────────────────────────────────

/// Look up a formatter for `path` based on its file extension.
///
/// Returns `None` when no built-in formatter is registered for the extension.
/// The returned [`Formatter`] spawns the external tool on each call to
/// [`Formatter::format`]; it does **not** verify the tool is installed until
/// format time.
///
/// | Extension | Tool | Native range |
/// |---|---|---|
/// | `.rs` | `rustfmt --emit stdout` | none (whole-file always) |
/// | `.ts .tsx .js .jsx .mjs .cjs .json .md .yaml .yml` | `prettier --stdin-filepath <path>` | `--range-start/--range-end` (bytes) |
/// | `.py` | `ruff format -` | `--range <L:C>-<L:C>` (1-based line:col) |
/// | `.go` | `gofmt` | none |
/// | `.lua` | `stylua -` | `--range-start/--range-end` (bytes) |
/// | `.sh .bash` | `shfmt` | none |
/// | `.toml` | `taplo fmt -` | none |
pub fn formatter_for_path(path: &Path) -> Option<Arc<dyn Formatter>> {
    let ext = path.extension()?.to_str()?;
    match ext {
        "rs" => Some(Arc::new(RustFormatter)),

        // Prettier handles many types; pass the real path so it reads the
        // correct prettier config rules. Supports native byte-range flags.
        "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "json" | "md" | "yaml" | "yml" => {
            Some(Arc::new(PrettierFormatter {
                file_path: path.to_owned(),
            }))
        }

        // Ruff supports native line:col range formatting.
        "py" => Some(Arc::new(RuffFormatter)),

        "go" => Some(Arc::new(StdinFormatter {
            args: &["gofmt"],
            tool_name: "gofmt",
        })),

        // Stylua supports native byte-range formatting.
        "lua" => Some(Arc::new(StyluaFormatter)),

        "sh" | "bash" => Some(Arc::new(StdinFormatter {
            args: &["shfmt"],
            tool_name: "shfmt",
        })),

        "toml" => Some(Arc::new(StdinFormatter {
            args: &["taplo", "fmt", "-"],
            tool_name: "taplo",
        })),

        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::probe::write_script_shim;
    use std::path::PathBuf;

    #[test]
    fn read_capped_accepts_within_limit_and_rejects_over() {
        // Exactly at the cap is fine.
        let ok = read_capped(std::io::Cursor::new(vec![b'x'; 100]), 100).unwrap();
        assert_eq!(ok.len(), 100);
        // One byte over errors instead of buffering unbounded.
        let err = read_capped(std::io::Cursor::new(vec![b'x'; 101]), 100);
        assert!(err.is_err(), "output over the cap must error");
    }

    // ── formatter_for_path dispatch ──────────────────────────────────────

    #[test]
    fn formatter_for_path_picks_rustfmt_for_rs() {
        let path = PathBuf::from("foo.rs");
        assert!(
            formatter_for_path(&path).is_some(),
            "expected Some(formatter) for .rs"
        );
    }

    #[test]
    fn run_formatter_spawns_script_shims() {
        let shim = write_script_shim("format");
        let out = run_formatter_with_timeout(
            "shim",
            &[shim.to_str().unwrap()],
            &[],
            "hello\n",
            shim.parent().unwrap(),
            Duration::from_secs(10),
        );
        let _ = std::fs::remove_dir_all(shim.parent().unwrap());
        assert_eq!(out.expect("shim must spawn").trim_end(), "hello");
    }

    #[test]
    fn formatter_for_path_returns_none_for_unknown_ext() {
        let path = PathBuf::from("foo.xyz");
        assert!(
            formatter_for_path(&path).is_none(),
            "expected None for unknown extension .xyz"
        );
    }

    #[test]
    fn formatter_for_path_picks_formatter_for_ts() {
        let path = PathBuf::from("index.ts");
        assert!(formatter_for_path(&path).is_some());
    }

    #[test]
    fn formatter_for_path_picks_formatter_for_py() {
        let path = PathBuf::from("script.py");
        assert!(formatter_for_path(&path).is_some());
    }

    #[test]
    fn formatter_for_path_picks_formatter_for_go() {
        let path = PathBuf::from("main.go");
        assert!(formatter_for_path(&path).is_some());
    }

    #[test]
    fn formatter_for_path_picks_formatter_for_lua() {
        let path = PathBuf::from("init.lua");
        assert!(formatter_for_path(&path).is_some());
    }

    #[test]
    fn formatter_for_path_picks_formatter_for_sh() {
        let path = PathBuf::from("run.sh");
        assert!(formatter_for_path(&path).is_some());
    }

    #[test]
    fn formatter_for_path_picks_formatter_for_toml() {
        let path = PathBuf::from("config.toml");
        assert!(formatter_for_path(&path).is_some());
    }

    #[test]
    fn formatter_for_path_picks_formatter_for_json() {
        let path = PathBuf::from("package.json");
        assert!(formatter_for_path(&path).is_some());
    }

    /// Regression: an empty `project_root` (what `Path::parent()` of a bare
    /// relative filename like `foo.toml` yields — `Some("")`) must NOT make the
    /// spawn fail with `NotFound` and get misreported as `NotInstalled`. The
    /// formatter must run against the process cwd instead. Uses `cat` (present
    /// on every POSIX box) as a stdin→stdout echo "formatter".
    #[test]
    #[cfg(unix)]
    fn empty_project_root_does_not_report_not_installed() {
        let fmt = StdinFormatter {
            args: &["cat"],
            tool_name: "cat",
        };
        let out = fmt.format("hello\n", std::path::Path::new(""), None);
        assert!(
            !matches!(out, Err(FormatError::NotInstalled(_))),
            "empty project_root must not be misreported as NotInstalled: {out:?}"
        );
        assert_eq!(out.unwrap(), "hello\n", "cat echoes stdin → stdout");
    }

    /// Regression: a hung formatter that never reads stdin must not defeat
    /// the timeout. `sleep` reads nothing from stdin; with a source larger
    /// than the OS pipe buffer (64 KiB on Linux) the old code blocked in
    /// `write_all` on the calling thread *before* the timeout loop started,
    /// hanging the format worker until the child happened to exit.
    #[test]
    #[cfg(unix)]
    fn hung_formatter_that_ignores_stdin_times_out() {
        let big = "x".repeat(1 << 20); // 1 MiB ≫ pipe buffer
        let start = Instant::now();
        let out = run_formatter_with_timeout(
            "sleep",
            &["sleep", "5"],
            &[],
            &big,
            Path::new("."),
            Duration::from_millis(300),
        );
        assert!(
            matches!(out, Err(FormatError::Timeout)),
            "expected Timeout, got {out:?}"
        );
        assert!(
            start.elapsed() < Duration::from_secs(3),
            "timeout did not fire promptly (took {:?})",
            start.elapsed()
        );
    }

    #[test]
    fn formatter_for_path_picks_formatter_for_yaml() {
        let path = PathBuf::from("ci.yaml");
        assert!(formatter_for_path(&path).is_some());
    }

    // ── Subprocess tests (require tools installed) ────────────────────────
    //
    // Run these with:
    //   cargo test --package hjkl-mangler -- --ignored
    //
    // Each test requires the corresponding tool on PATH.

    #[test]
    #[ignore = "requires rustfmt on PATH"]
    fn rustfmt_formats_simple_function() {
        let src = "fn main(){let x=1;}";
        let formatter = formatter_for_path(Path::new("foo.rs")).unwrap();
        let result = formatter.format(src, Path::new("/tmp"), None).unwrap();
        // rustfmt adds proper spacing and newlines.
        assert!(result.contains("fn main()"), "expected fn main in output");
        assert!(result.contains("let x = 1;"), "expected spaced assignment");
    }

    #[test]
    #[ignore = "requires prettier on PATH"]
    fn prettier_formats_json() {
        let src = r#"{"a":1,"b":2}"#;
        let formatter = formatter_for_path(Path::new("test.json")).unwrap();
        let result = formatter.format(src, Path::new("/tmp"), None).unwrap();
        // prettier pretty-prints with newlines.
        assert!(
            result.contains('\n'),
            "expected newlines in prettier output"
        );
        assert!(result.contains("\"a\""), "expected key a in output");
    }

    #[test]
    #[ignore = "requires prettier on PATH"]
    fn prettier_range_formats_only_specified_rows() {
        // A two-key JSON object. Format only row 1 ("b":2) — row 0 is already
        // well-formed ("a": 1). Prettier must return the whole file with only
        // the in-range bytes reformatted.
        let src = "{\n  \"a\": 1,\n\"b\":2\n}\n";
        let formatter = formatter_for_path(Path::new("test.json")).unwrap();
        // Row 2 (0-based) is the `"b":2` line.
        let range = RangeSpec {
            start_row: 2,
            end_row: 2,
        };
        let result = formatter
            .format(src, Path::new("/tmp"), Some(range))
            .unwrap();
        // Must still contain "a": 1 (untouched row).
        assert!(result.contains("\"a\""), "row 0 must be preserved");
        // The whole file is returned, not just the range.
        assert!(result.contains('{'), "whole-file output expected");
    }

    #[test]
    #[ignore = "requires gofmt on PATH"]
    fn gofmt_formats_go_source() {
        let src = "package main\nfunc main(){x:=1;_ = x}";
        let formatter = formatter_for_path(Path::new("main.go")).unwrap();
        let result = formatter.format(src, Path::new("/tmp"), None).unwrap();
        assert!(
            result.contains("func main()"),
            "expected func main in output"
        );
    }

    #[test]
    #[ignore = "requires shfmt on PATH"]
    fn shfmt_formats_shell_script() {
        let src = "#!/bin/sh\nif [ 1 -eq 1 ];then echo hi;fi";
        let formatter = formatter_for_path(Path::new("run.sh")).unwrap();
        let result = formatter.format(src, Path::new("/tmp"), None).unwrap();
        assert!(result.contains("echo"), "expected echo in output");
    }

    #[test]
    #[ignore = "requires stylua on PATH"]
    fn stylua_formats_lua() {
        let src = "local x=1;print(x)";
        let formatter = formatter_for_path(Path::new("init.lua")).unwrap();
        let result = formatter.format(src, Path::new("/tmp"), None).unwrap();
        assert!(result.contains("local"), "expected local in output");
    }

    #[test]
    #[ignore = "requires taplo on PATH"]
    fn taplo_formats_toml() {
        let src = "[package]\nname=\"test\"\nversion=\"0.1.0\"";
        let formatter = formatter_for_path(Path::new("Cargo.toml")).unwrap();
        let result = formatter.format(src, Path::new("/tmp"), None).unwrap();
        assert!(result.contains("[package]"), "expected [package] in output");
    }

    #[test]
    #[ignore = "requires ruff on PATH"]
    fn ruff_formats_python() {
        let src = "x=1+2\nprint(x)";
        let formatter = formatter_for_path(Path::new("script.py")).unwrap();
        let result = formatter.format(src, Path::new("/tmp"), None).unwrap();
        assert!(result.contains("x"), "expected x in output");
    }
}
