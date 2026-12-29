//! `:substitute` and `:&` / `:&&` built-in ex commands.

use crate::{
    effect::ExEffect,
    range::LineRange,
};
use hjkl_engine::Host;

// ---- substitute ------------------------------------------------------------

/// `:[range]s/pattern/replacement/[flags]` — substitute text in lines.
///
/// `args` arrives already stripped of the leading `s` command name, so it
/// begins with the delimiter (`/`) that `hjkl_engine::substitute::parse_substitute`
/// expects.  No-range → current cursor line; with range the engine receives a
/// 0-based inclusive `RangeInclusive<u32>`.
///
/// On success the parsed `SubstituteCmd` is stored on the editor so `:&` / `:&&`
/// can repeat it (part of #171).
///
/// # B17: bare `:s` (repeat last substitute)
///
/// When `args` (trimmed) is empty or doesn't start with `/`, vim treats this
/// as "repeat the last substitute": both the PATTERN and the REPLACEMENT are
/// reused from `editor.last_substitute()` (unlike `:s//rep/`, which reuses
/// only `last_search()`'s pattern). Flags are NOT reused — `:s` alone always
/// runs with default (no) flags; `:s g` / `:s 3` parse `args` as a bare
/// flags+count tail via `parse_flags` (verified against nvim v0.12.4).
pub fn substitute_handler<H: Host>(
    editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    range: Option<LineRange>,
) -> Option<ExEffect> {
    use hjkl_engine::substitute::{
        SubstituteCmd,
        apply_substitute,
        collect_substitute_matches,
        parse_flags,
        parse_substitute,
    };

    let trimmed = args.trim_start();
    let mut cmd = if trimmed.starts_with('/') {
        // args already starts with `/` (the delimiter); pass straight to engine.
        match parse_substitute(args) {
            Ok(c) => c,
            Err(e) => return Some(ExEffect::Error(e)),
        }
    } else {
        // Bare `:s [flags] [count]` — repeat the last substitute's pattern
        // AND replacement (`:h :s` — "If a pattern is not given ... the
        // pattern and replacement string ... are used from the last
        // substitute").
        let Some(prev) = editor.last_substitute() else {
            return Some(ExEffect::Error(
                "E33: No previous substitute regular expression".into(),
            ));
        };
        let (flags, count) = match parse_flags(trimmed) {
            Ok(fc) => fc,
            Err(e) => return Some(ExEffect::Error(e)),
        };
        SubstituteCmd {
            pattern: prev.pattern,
            replacement: prev.replacement,
            flags,
            count,
        }
    };

    // `&` flag: reuse the previous substitute's flags (`:h :s_flags`), unioned
    // with any flags typed alongside it. Resolved here because the parser has
    // no access to `last_substitute`.
    if cmd.flags.reuse_previous {
        let prev = editor.last_substitute().map(|c| c.flags);
        cmd.flags.reuse_previous = false;
        if let Some(pf) = prev {
            cmd.flags.all |= pf.all;
            cmd.flags.ignore_case |= pf.ignore_case;
            cmd.flags.case_sensitive |= pf.case_sensitive;
            cmd.flags.confirm |= pf.confirm;
            cmd.flags.report_only |= pf.report_only;
            cmd.flags.no_error |= pf.no_error;
            cmd.flags.print |= pf.print;
            cmd.flags.print_num |= pf.print_num;
            cmd.flags.print_list |= pf.print_list;
        }
    }

    // Resolve range to 0-based inclusive u32 bounds.
    // No range → current cursor line (cursor() returns 0-based (row, col)).
    let mut r = match range {
        Some(lr) => {
            let start = lr.start_one_based().saturating_sub(1) as u32;
            let end = lr.end_one_based().saturating_sub(1) as u32;
            start..=end
        }
        None => {
            let row = editor.cursor().0 as u32;
            row..=row
        }
    };

    // Trailing `[count]` (`:s/a/b/g 3`): operate on `count` lines starting at
    // the range's last line (vim semantics). apply_substitute clamps the end
    // to the buffer, so a huge count is harmless.
    if let Some(n) = cmd.count {
        let start = *r.end();
        let end = start.saturating_add((n as u32).saturating_sub(1));
        r = start..=end;
    }

    // `/c` flag: collect matches without mutating buffer; let the host prompt.
    if cmd.flags.confirm {
        // Store so `:&` / `:&&` can repeat this substitution.
        editor.set_last_substitute(cmd.clone());
        return match collect_substitute_matches(editor, &cmd, r) {
            Ok(matches) => Some(ExEffect::SubstituteConfirm { matches }),
            Err(e) => Some(ExEffect::Error(e)),
        };
    }

    match apply_substitute(editor, &cmd, r) {
        Ok(out) => {
            let (print, print_num, print_list) =
                (cmd.flags.print, cmd.flags.print_num, cmd.flags.print_list);
            // Store so `:&` / `:&&` can repeat this substitution.
            editor.set_last_substitute(cmd);
            // `p` / `#` / `l` flags: echo the last changed line.
            if print && let Some(row) = out.last_row {
                let line = hjkl_buffer::rope_line_str(&editor.buffer().rope(), row);
                let msg =
                    format_print_line(line.trim_end_matches('\n'), row, print_num, print_list);
                return Some(ExEffect::Info(msg));
            }
            Some(ExEffect::Substituted {
                count: out.replacements,
                lines_changed: out.lines_changed,
            })
        }
        Err(e) => Some(ExEffect::Error(e)),
    }
}

/// Format a substitute `p` / `#` / `l` print line.
///
/// - `list` renders `:list`-style: tabs as `^I` and a trailing `$` marking EOL.
/// - `num` prefixes the 1-based line number.
fn format_print_line(line: &str, row: usize, num: bool, list: bool) -> String {
    let body = if list {
        let mut s = String::with_capacity(line.len() + 1);
        for ch in line.chars() {
            if ch == '\t' {
                s.push_str("^I");
            } else {
                s.push(ch);
            }
        }
        s.push('$');
        s
    } else {
        line.to_string()
    };
    if num {
        format!("{} {}", row + 1, body)
    } else {
        body
    }
}

/// `:&`  — repeat with original flags dropped (pattern and replacement kept).
/// `:&&` — repeat with original flags preserved.
///
/// `keep_flags` is `true` for `&&`, `false` for `&`.
pub fn repeat_substitute_handler<H: Host>(
    editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    keep_flags: bool,
    range: Option<LineRange>,
) -> ExEffect {
    use hjkl_engine::substitute::{
        SubstFlags,
        apply_substitute,
    };

    let Some(cmd) = editor.last_substitute() else {
        return ExEffect::Error("no previous substitute".into());
    };

    // `:&` drops flags; `:&&` keeps them (vim semantics).
    let effective_cmd = if keep_flags {
        cmd
    } else {
        hjkl_engine::substitute::SubstituteCmd {
            flags: SubstFlags::default(),
            ..cmd
        }
    };

    // Resolve range; default to current line.
    let r = match range {
        Some(lr) => {
            let start = lr.start_one_based().saturating_sub(1) as u32;
            let end = lr.end_one_based().saturating_sub(1) as u32;
            start..=end
        }
        None => {
            let row = editor.cursor().0 as u32;
            row..=row
        }
    };

    match apply_substitute(editor, &effective_cmd, r) {
        Ok(out) => {
            // Keep last_substitute updated with what was actually run.
            editor.set_last_substitute(effective_cmd);
            ExEffect::Substituted {
                count: out.replacements,
                lines_changed: out.lines_changed,
            }
        }
        Err(e) => ExEffect::Error(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::range::LineRange;
    use crate::test_util::{
        buf_line,
        make_editor_with_lines,
    };
    // ── substitute_handler ───────────────────────────────────────────────────

    #[test]
    fn substitute_simple_replace() {
        let mut ed = make_editor_with_lines(&["hello world"]);
        let result = substitute_handler(&mut ed, "/hello/goodbye", None);
        match result {
            Some(ExEffect::Substituted { count, .. }) => {
                assert_eq!(count, 1);
            }
            other => panic!("expected Substituted, got {other:?}"),
        }
        let line = buf_line(&ed, 0);
        assert!(line.contains("goodbye"), "line: {line}");
    }

    #[test]
    fn substitute_global_flag_replaces_all() {
        let mut ed = make_editor_with_lines(&["aXbXcX"]);
        let result = substitute_handler(&mut ed, "/X/Y/g", None);
        match result {
            Some(ExEffect::Substituted { count, .. }) => {
                assert_eq!(count, 3);
            }
            other => panic!("expected Substituted, got {other:?}"),
        }
        assert_eq!(buf_line(&ed, 0), "aYbYcY");
    }

    #[test]
    fn substitute_ignore_case_flag() {
        let mut ed = make_editor_with_lines(&["Hello World"]);
        let result = substitute_handler(&mut ed, "/hello/bye/i", None);
        match result {
            Some(ExEffect::Substituted { count, .. }) => assert!(count >= 1),
            other => panic!("expected Substituted, got {other:?}"),
        }
    }

    #[test]
    fn substitute_no_match_returns_substituted_zero() {
        let mut ed = make_editor_with_lines(&["no match here"]);
        let result = substitute_handler(&mut ed, "/zzz/yyy", None);
        match result {
            Some(ExEffect::Substituted {
                count,
                lines_changed,
            }) => {
                assert_eq!(count, 0);
                assert_eq!(lines_changed, 0);
            }
            other => panic!("expected Substituted, got {other:?}"),
        }
    }

    #[test]
    fn substitute_bad_pattern_returns_error() {
        let mut ed = make_editor_with_lines(&["text"]);
        let result = substitute_handler(&mut ed, "/[bad/ok", None);
        assert!(
            matches!(result, Some(ExEffect::Error(_))),
            "got: {result:?}"
        );
    }

    #[test]
    fn substitute_range_limits_scope() {
        let mut ed = make_editor_with_lines(&["foo", "foo", "foo"]);
        // Only substitute on line 2 (1-based).
        let range = LineRange::new(2, 2);
        let result = substitute_handler(&mut ed, "/foo/bar", Some(range));
        match result {
            Some(ExEffect::Substituted { count, .. }) => assert_eq!(count, 1),
            other => panic!("expected Substituted, got {other:?}"),
        }
        assert_eq!(buf_line(&ed, 0), "foo", "line 1 untouched");
        assert_eq!(buf_line(&ed, 1), "bar", "line 2 changed");
        assert_eq!(buf_line(&ed, 2), "foo", "line 3 untouched");
    }

    // ── repeat_substitute_handler (:& / :&&) ─────────────────────────────────

    #[test]
    fn repeat_substitute_no_prior_returns_error() {
        let mut ed = make_editor_with_lines(&["foo"]);
        let result = repeat_substitute_handler(&mut ed, false, None);
        assert!(
            matches!(result, ExEffect::Error(_)),
            "expected Error, got {result:?}"
        );
    }

    #[test]
    fn repeat_substitute_repeats_on_current_line() {
        let mut ed = make_editor_with_lines(&["foo", "foo"]);
        substitute_handler(&mut ed, "/foo/bar", None);
        assert_eq!(buf_line(&ed, 0), "bar");
        ed.goto_line(2);
        let result = repeat_substitute_handler(&mut ed, false, None);
        assert!(
            matches!(result, ExEffect::Substituted { count: 1, .. }),
            "expected Substituted(1), got {result:?}"
        );
        assert_eq!(buf_line(&ed, 1), "bar");
    }

    #[test]
    fn repeat_substitute_amp_amp_keeps_global_flag() {
        let mut ed = make_editor_with_lines(&["x x x", "x x x"]);
        substitute_handler(&mut ed, "/x/y/g", None);
        assert_eq!(buf_line(&ed, 0), "y y y");
        ed.goto_line(2);
        let result = repeat_substitute_handler(&mut ed, true, None);
        assert!(
            matches!(result, ExEffect::Substituted { count: 3, .. }),
            "expected Substituted(3), got {result:?}"
        );
        assert_eq!(buf_line(&ed, 1), "y y y");
    }

    #[test]
    fn repeat_substitute_amp_drops_global_flag() {
        let mut ed = make_editor_with_lines(&["x x x", "x x x"]);
        substitute_handler(&mut ed, "/x/y/g", None);
        assert_eq!(buf_line(&ed, 0), "y y y");
        ed.goto_line(2);
        let result = repeat_substitute_handler(&mut ed, false, None);
        assert!(
            matches!(result, ExEffect::Substituted { count: 1, .. }),
            "expected Substituted(1) (first only), got {result:?}"
        );
        assert_eq!(buf_line(&ed, 1), "y x x");
    }
}
