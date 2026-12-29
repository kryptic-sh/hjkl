//! `:read` / `:r` / `:0r` / `:r !cmd` built-in ex command.

use crate::{
    effect::ExEffect,
    range::LineRange,
};
use hjkl_engine::Host;

// ---- read ------------------------------------------------------------------

/// `:r <path>` / `:read <path>` / `:r !cmd` — insert file or shell output
/// below the cursor row.
///
/// Replaces the Phase 2b stub that returned `ExEffect::ReadFile`. Now handles
/// the operation fully in hjkl-ex so the app no longer round-trips through
/// the legacy `ex::run("read {path}")` path.
///
/// Returns `None` when no path/cmd is given (vim errors on `:r` alone).
pub(super) fn read_handler<H: Host>(
    editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    range: Option<LineRange>,
) -> Option<ExEffect> {
    read_handler_impl(editor, args, range, false)
}

/// `:0r <path>` / `:0read <path>` / `:0re <path>` — like `:r`, but inserts
/// the file content BEFORE the first line (vim's `:0r` bypasses the range
/// parser's clamp of a literal `0` address to line 1). Cursor lands on the
/// first inserted row (row 0).
pub fn read_handler_at_zero<H: Host>(
    editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
) -> Option<ExEffect> {
    read_handler_impl(editor, args, None, true)
}

/// Shared body of `:r` / `:0r`. With `at_zero` the content is inserted as
/// `{trimmed}\n` at `(0, 0)` (before line 1); otherwise it is inserted as
/// `\n{trimmed}` after the range end / cursor row.
fn read_handler_impl<H: Host>(
    editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    range: Option<LineRange>,
    at_zero: bool,
) -> Option<ExEffect> {
    use hjkl_buffer::{
        Edit,
        Position,
    };

    let path = args.trim();
    if path.is_empty() {
        return None;
    }

    // `:r !cmd` — run `cmd` through the platform shell and capture stdout.
    let content = if let Some(cmd) = path.strip_prefix('!') {
        let cmd = cmd.trim();
        if cmd.is_empty() {
            return Some(ExEffect::Error(":r ! needs a shell command".into()));
        }
        if hjkl_engine::policy::shell_disabled() {
            return Some(ExEffect::Error(
                "shell commands are disabled in this mode (pass --allow-shell to enable)".into(),
            ));
        }
        match hjkl_engine::policy::shell_command(cmd).output() {
            Ok(out) if out.status.success() => match String::from_utf8(out.stdout) {
                Ok(s) => s,
                Err(_) => return Some(ExEffect::Error("command output was not UTF-8".into())),
            },
            Ok(out) => {
                let stderr = String::from_utf8_lossy(&out.stderr);
                let trimmed = stderr.trim();
                let label = if trimmed.is_empty() {
                    "no stderr".to_string()
                } else {
                    trimmed.to_string()
                };
                return Some(ExEffect::Error(format!(
                    "command exited {} ({label})",
                    out.status
                        .code()
                        .map_or_else(|| "?".into(), |c| c.to_string())
                )));
            }
            Err(e) => return Some(ExEffect::Error(format!("cannot run `{cmd}`: {e}"))),
        }
    } else {
        // Path reachable from `:r` in embed/nvim-api mode. The lexical
        // `check_fs_path` is the cheap first gate — it rejects obvious
        // escapes (`..`, absolute paths) without touching the filesystem,
        // but it passes any relative path whose components merely *spell*
        // as staying inside. `hjkl_fs::resolve_under` supplies the actual
        // symlink-safe confinement while the FS policy is active: it
        // resolves the path and refuses one that lands outside the cwd.
        // Nothing at the app layer intercepts `:r`, so this is the only
        // place the check can happen.
        if let Err(e) = hjkl_engine::policy::check_fs_path(std::path::Path::new(path)) {
            return Some(ExEffect::Error(e));
        }
        let target = if hjkl_engine::policy::fs_restricted() {
            let cwd = match std::env::current_dir() {
                Ok(c) => c,
                Err(e) => {
                    return Some(ExEffect::Error(format!(
                        "cannot read `{path}`: no working directory: {e}"
                    )));
                }
            };
            match hjkl_fs::resolve_under(&cwd, std::path::Path::new(path)) {
                Ok(resolved) => resolved,
                Err(e) => return Some(ExEffect::Error(format!("cannot read `{path}`: {e}"))),
            }
        } else {
            std::path::PathBuf::from(path)
        };
        // A confined caller controls the file's size too.
        let read = if hjkl_engine::policy::fs_restricted() {
            hjkl_fs::read_to_string_capped(&target, hjkl_engine::policy::rpc_read_cap())
        } else {
            hjkl_fs::read_to_string_unbounded(&target)
        };
        match read {
            Ok(s) => s,
            Err(e) => return Some(ExEffect::Error(format!("cannot read `{path}`: {e}"))),
        }
    };

    // Vim's `:r` inserts after the current row (or range's last row if
    // specified); trailing newline in file is dropped (vim does the same).
    let trimmed = content.strip_suffix('\n').unwrap_or(&content);
    editor.push_undo();
    if at_zero {
        // `:0r f` — the file content followed by a newline, BEFORE line 1;
        // cursor lands on the first inserted row (row 0).
        editor.mutate_edit(Edit::InsertStr {
            at: Position::new(0, 0),
            text: format!("{trimmed}\n"),
        });
        editor.jump_cursor(0, 0);
    } else {
        // Insert below range end if range given, else below cursor.
        let row = match range {
            Some(r) => r.end_one_based().saturating_sub(1),
            None => editor.cursor().0,
        };
        let line_chars = hjkl_buffer::rope_line_str(&editor.buffer().rope(), row)
            .chars()
            .count();
        let insert_text = format!("\n{trimmed}");
        editor.mutate_edit(Edit::InsertStr {
            at: Position::new(row, line_chars),
            text: insert_text,
        });
        // Cursor lands on the first inserted row at col 0.
        editor.jump_cursor(row + 1, 0);
    }
    editor.mark_content_dirty();
    Some(ExEffect::Ok)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{
        buf_lines,
        make_editor,
        make_editor_with_lines,
    };
    // ── read_handler ─────────────────────────────────────────────────────────

    #[test]
    fn read_handler_empty_args_returns_none() {
        let mut ed = make_editor_with_lines(&["first"]);
        let result = read_handler(&mut ed, "   ", None);
        assert!(
            result.is_none(),
            "empty args should return None, got {result:?}"
        );
    }

    #[test]
    fn read_handler_missing_file_returns_error() {
        let mut ed = make_editor_with_lines(&["first"]);
        let result = read_handler(&mut ed, "/nonexistent/path/that/does/not/exist.txt", None);
        assert!(
            matches!(result, Some(ExEffect::Error(_))),
            "got: {result:?}"
        );
    }

    #[test]
    fn read_handler_file_inserts_content_below_cursor() {
        use std::io::Write;
        let mut tmp = tempfile::NamedTempFile::new().unwrap();
        writeln!(tmp, "inserted line").unwrap();
        let path = tmp.path().to_str().unwrap().to_string();

        let mut ed = make_editor_with_lines(&["first"]);
        let result = read_handler(&mut ed, &path, None);
        assert_eq!(result, Some(ExEffect::Ok));
        let lines = buf_lines(&ed);
        assert!(
            lines.contains(&"inserted line".to_string()),
            "lines: {lines:?}"
        );
    }

    #[test]
    fn read_handler_shell_cmd_success_inserts_output() {
        let mut ed = make_editor_with_lines(&["first"]);
        let result = read_handler(&mut ed, "!echo hello", None);
        assert_eq!(result, Some(ExEffect::Ok));
        let lines = buf_lines(&ed);
        assert!(lines.contains(&"hello".to_string()), "lines: {lines:?}");
    }

    #[test]
    fn read_handler_shell_cmd_nonzero_exit_returns_error() {
        let mut ed = make_editor_with_lines(&["first"]);
        // `exit 1` means the same in sh and cmd.exe. Match the exit message, not
        // just `Error`: a shell that fails to spawn is an `Error` too.
        let result = read_handler(&mut ed, "!exit 1", None);
        match result {
            Some(ExEffect::Error(msg)) => {
                assert!(msg.starts_with("command exited 1"), "got: {msg}");
            }
            other => panic!("expected Error, got {other:?}"),
        }
    }

    #[test]
    fn read_handler_shell_cmd_stderr_included_in_error() {
        let mut ed = make_editor_with_lines(&["first"]);
        // Output to stderr then exit non-zero so we can observe it in the error.
        let cmd = if cfg!(windows) {
            "!echo boom>&2& exit 1"
        } else {
            "!echo boom >&2; exit 1"
        };
        let result = read_handler(&mut ed, cmd, None);
        match result {
            // The spawn-failure message echoes the command text, which also
            // contains "boom" — require the exit message around it.
            Some(ExEffect::Error(msg)) => {
                assert_eq!(msg, "command exited 1 (boom)");
            }
            other => panic!("expected Error, got {other:?}"),
        }
    }

    #[test]
    fn read_handler_empty_shell_cmd_returns_error() {
        let mut ed = make_editor();
        let result = read_handler(&mut ed, "! ", None);
        match result {
            Some(ExEffect::Error(msg)) => {
                assert!(
                    msg.contains("needs a shell command"),
                    "unexpected error: {msg}"
                );
            }
            other => panic!("expected Error, got {other:?}"),
        }
    }

    /// `:0r file` reads the file BEFORE the first line — the range parser's
    /// clamp of a literal `0` to line 1 would otherwise make this a plain
    /// `:1r` (insert after line 1, so "a\nb" → "a\nX\nb" instead of
    /// "X\na\nb"). Cursor lands on the first inserted row (row 0).
    #[test]
    fn read_handler_at_zero_inserts_before_first_line() {
        use std::io::Write;
        let mut tmp = tempfile::NamedTempFile::new().unwrap();
        writeln!(tmp, "X").unwrap();
        let path = tmp.path().to_str().unwrap().to_string();

        let mut ed = make_editor_with_lines(&["a", "b"]);
        let result = read_handler_at_zero(&mut ed, &path);
        assert_eq!(result, Some(ExEffect::Ok));
        assert_eq!(buf_lines(&ed), vec!["X", "a", "b"]);
        assert_eq!(
            ed.cursor().0,
            0,
            "cursor must land on the first inserted row"
        );
    }
}
