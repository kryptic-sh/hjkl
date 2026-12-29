//! `:[range]!cmd` shell filter — Phase 8a.
//!
//! Without a range: runs the command and shows stdout as an Info toast.
//! With a range: pipes the rows through the command and replaces them with
//! stdout. Ported verbatim from `hjkl_editor::ex::apply_shell_filter`.
//!
//! # Security: `:!` is intentional unrestricted shell access
//!
//! This module passes user-typed text directly to the platform shell
//! ([`hjkl_engine::policy::shell_command`]: `sh -c`, or cmd.exe on Windows)
//! with no sanitization.
//! That is **by design** — full vim parity — and is not a vulnerability:
//!
//! * In interactive TUI mode the user is the local operator typing their own
//!   commands; `:!` is no more dangerous than the terminal they are already in.
//! * In `--embed` / `--nvim-api` / `--headless` modes, shell-out is **disabled
//!   by default** via `policy::disable_shell()` at startup. The
//!   `shell_disabled()` gate below returns an error before `Command` is ever
//!   built. Hosts must pass an explicit `--allow-shell` flag to opt back in.
//! * No amount of metacharacter filtering would make a shell "safe" — a
//!   user-restricted shell is a lower-privilege shell, not a sandbox — so the
//!   defense is architectural (off-by-default in non-interactive modes) rather
//!   than input-validation-based.
//!
//! Auditors: see also `policy.rs`, the `:make` / `:grep` guards in
//! `quickfix.rs`, and the `:r !cmd` gate in `builtins/read.rs`.
//!
//! # Limitation: bare `:!cmd` gives the child no terminal
//!
//! The bare form runs the command under `Command::output()`, which captures
//! stdout and hands the child a null stdin with no controlling tty. Interactive
//! children cannot work: `:!git commit` (opens an editor), `:!less`, `:!vi`
//! fail or hang. Vim suspends the TUI and passes the terminal through; hjkl
//! does not (yet), so prefer the range-filter form or a dedicated command for
//! interactive work.

use crate::{
    effect::ExEffect,
    range::LineRange,
};
use hjkl_engine::Host;

/// `:[range]!cmd` — pipe range through shell command, or run bare.
///
/// Called from `try_dispatch` via the special-case `!` prefix check
/// (before `split_name_args`).
pub fn shell_filter_handler<H: Host>(
    editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    cmd: &str,
    range: Option<LineRange>,
) -> ExEffect {
    if cmd.is_empty() {
        return ExEffect::Error(":! needs a shell command".into());
    }
    if hjkl_engine::policy::shell_disabled() {
        return ExEffect::Error(
            "shell commands are disabled in this mode (pass --allow-shell to enable)".into(),
        );
    }
    use std::io::Write as IoWrite;
    use std::process::Stdio;

    if range.is_none() {
        // Bare `:!cmd` — run, no buffer change, surface stdout via Info.
        let output = hjkl_engine::policy::shell_command(cmd).output();
        return match output {
            Ok(out) if out.status.success() => {
                let stdout = String::from_utf8_lossy(&out.stdout).trim_end().to_string();
                if stdout.is_empty() {
                    ExEffect::Info(format!("`{cmd}` exited 0"))
                } else {
                    ExEffect::Info(stdout)
                }
            }
            Ok(out) => {
                let stderr = String::from_utf8_lossy(&out.stderr);
                let trimmed = stderr.trim();
                let label = if trimmed.is_empty() {
                    "no stderr".to_string()
                } else {
                    trimmed.to_string()
                };
                ExEffect::Error(format!(
                    "command exited {} ({label})",
                    out.status
                        .code()
                        .map_or_else(|| "?".into(), |c| c.to_string())
                ))
            }
            Err(e) => ExEffect::Error(format!("cannot run `{cmd}`: {e}")),
        };
    }

    // Range supplied — pipe the rows through the command.
    let r = range.unwrap();
    let rope = editor.buffer().rope();
    let mut all_lines: Vec<String> = (0..rope.len_lines())
        .map(|i| hjkl_buffer::rope_line_str(&rope, i))
        .collect();
    drop(rope);
    let total = all_lines.len();
    if total == 0 {
        return ExEffect::Ok;
    }
    // Convert 1-based inclusive range to 0-based inclusive.
    let start = r.start_one_based().saturating_sub(1);
    let bot = (r.end_one_based().saturating_sub(1)).min(total - 1);
    if start > bot {
        return ExEffect::Ok;
    }
    let input = all_lines[start..=bot].join("\n");
    // A copy for the writer thread: `input` is still needed to shape the
    // output rows.
    let payload = input.clone();
    let mut child = match hjkl_engine::policy::shell_command(cmd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => return ExEffect::Error(format!("cannot spawn `{cmd}`: {e}")),
    };
    // Feed stdin from a separate thread: writing the whole payload here while
    // also not draining the child's stdout deadlocks once both pipe buffers
    // fill (e.g. `:%!cat` on a buffer larger than the pipe capacity).
    let writer = child
        .stdin
        .take()
        .map(|mut stdin| std::thread::spawn(move || stdin.write_all(payload.as_bytes())));
    let output = match child.wait_with_output() {
        Ok(o) => o,
        Err(e) => return ExEffect::Error(format!("`{cmd}` failed: {e}")),
    };
    if let Some(handle) = writer {
        match handle.join() {
            Ok(Ok(())) => {}
            Ok(Err(e)) if e.kind() == std::io::ErrorKind::BrokenPipe => {}
            Ok(Err(e)) => return ExEffect::Error(format!("cannot write to `{cmd}`: {e}")),
            Err(_) => return ExEffect::Error(format!("stdin writer for `{cmd}` panicked")),
        }
    }
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let trimmed = stderr.trim();
        let label = if trimmed.is_empty() {
            "no stderr".to_string()
        } else {
            trimmed.to_string()
        };
        return ExEffect::Error(format!(
            "command exited {} ({label})",
            output
                .status
                .code()
                .map_or_else(|| "?".into(), |c| c.to_string())
        ));
    }
    let Ok(stdout) = String::from_utf8(output.stdout) else {
        return ExEffect::Error("filter output was not UTF-8".into());
    };
    let new_rows = hjkl_engine::policy::filter_output_rows(&input, &stdout);

    editor.push_undo();
    let after: Vec<String> = all_lines.split_off(bot + 1);
    all_lines.truncate(start);
    all_lines.extend(new_rows);
    all_lines.extend(after);
    editor.restore(&all_lines, (start, 0));
    editor.mark_content_dirty();
    ExEffect::Ok
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{
        buf_lines,
        make_editor_with_lines,
    };

    /// Prints rows `a` and `b` with CRLF endings, in each platform's shell
    /// (cmd.exe's `echo` always ends its line in CRLF).
    fn crlf_rows_command() -> &'static str {
        if cfg!(windows) {
            "echo a& echo b"
        } else {
            r"printf 'a\r\nb\r\n'"
        }
    }

    #[test]
    fn shell_range_filter_crlf_output_into_lf_rows_stays_lf() {
        let mut editor = make_editor_with_lines(&["x", "y", "z"]);
        let range = LineRange::new(1, 2);
        let result = shell_filter_handler(&mut editor, crlf_rows_command(), Some(range));
        assert_eq!(result, ExEffect::Ok, "got: {result:?}");
        assert_eq!(buf_lines(&editor), ["a", "b", "z"]);
    }

    #[test]
    fn shell_range_filter_crlf_rows_stay_crlf() {
        let mut editor = make_editor_with_lines(&["x\r", "y\r", "z"]);
        let range = LineRange::new(1, 2);
        let result = shell_filter_handler(&mut editor, crlf_rows_command(), Some(range));
        assert_eq!(result, ExEffect::Ok, "got: {result:?}");
        assert_eq!(buf_lines(&editor), ["a\r", "b\r", "z"]);
    }

    /// vim: a filter that prints nothing deletes the range (`:2!true`).
    #[test]
    fn shell_range_filter_empty_output_deletes_range() {
        let mut editor = make_editor_with_lines(&["a", "b", "c"]);
        let range = LineRange::new(2, 2);
        let result = shell_filter_handler(&mut editor, "exit 0", Some(range));
        assert_eq!(result, ExEffect::Ok, "got: {result:?}");
        assert_eq!(buf_lines(&editor), ["a", "c"]);
    }

    #[test]
    fn shell_no_range_returns_info() {
        let mut editor = make_editor_with_lines(&["hello"]);
        let result = shell_filter_handler(&mut editor, "echo hello", None);
        match result {
            ExEffect::Info(msg) => assert!(msg.contains("hello"), "got: {msg}"),
            other => panic!("expected Info(_), got {other:?}"),
        }
    }

    #[test]
    fn shell_empty_cmd_returns_error() {
        let mut editor = make_editor_with_lines(&["hello"]);
        let result = shell_filter_handler(&mut editor, "", None);
        assert!(matches!(result, ExEffect::Error(_)), "got: {result:?}");
    }

    /// Copies stdin to stdout line for line, in each platform's shell.
    /// cmd.exe has no `cat`; `findstr "^"` is the stand-in — the regex matches
    /// at the start of every line, so every line is printed (the same trick
    /// `hjkl-mangler`'s tests use for their Windows formatter shim).
    fn echo_stdin_command() -> &'static str {
        if cfg!(windows) {
            r#"findstr "^""#
        } else {
            "cat"
        }
    }

    #[test]
    fn shell_filter_large_payload_does_not_deadlock() {
        // Regression: stdin was written on this thread before draining stdout;
        // once the in-flight payload exceeded everything that can buffer
        // between the two processes, writer and child blocked on each other
        // forever. The filter here streams 1:1, so the payload only has to be
        // big enough to fill that path — but that is well above one pipe
        // capacity: with the guard removed, `sh -c cat` swallowed 640KiB on
        // this project's Linux box before it stopped draining. Hence 4MiB of
        // payload, in rows wide enough to keep the rope cheap and still far
        // under findstr's per-line limit. Windows pipes are smaller than
        // Linux's, so the same payload covers cmd.exe — which is why this
        // test is no longer Unix-only.
        let line = "x".repeat(1023);
        let lines: Vec<&str> = std::iter::repeat_n(line.as_str(), 4096).collect();
        let mut editor = make_editor_with_lines(&lines);
        let range = LineRange::new(1, lines.len());
        let result = shell_filter_handler(&mut editor, echo_stdin_command(), Some(range));
        assert_eq!(result, ExEffect::Ok, "got: {result:?}");
        assert_eq!(editor.buffer().row_count(), lines.len());
    }

    /// Still Unix-only: cmd.exe's `sort.exe` is a collation-and-codepage
    /// dependent tool whose ordering we cannot check from here, and the
    /// deadlock guard above already covers the Windows pipe path.
    #[cfg(unix)]
    #[test]
    fn shell_range_filter_sorts_lines() {
        let mut editor = make_editor_with_lines(&["banana", "apple", "cherry"]);
        let range = LineRange::new(1, 3);
        let result = shell_filter_handler(&mut editor, "sort", Some(range));
        assert_eq!(result, ExEffect::Ok, "got: {result:?}");
        let rope = editor.buffer().rope();
        assert_eq!(hjkl_buffer::rope_line_str(&rope, 0), "apple");
        assert_eq!(hjkl_buffer::rope_line_str(&rope, 1), "banana");
        assert_eq!(hjkl_buffer::rope_line_str(&rope, 2), "cherry");
    }
}
