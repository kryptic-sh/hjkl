//! Undo/redo and time-travel (`:earlier`, `:later`, `:undolist`) built-in ex commands.

use crate::{
    effect::ExEffect,
    range::LineRange,
};
use hjkl_engine::Host;

// ---- undo / redo -----------------------------------------------------------

pub(super) fn undo_handler<H: Host>(
    editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    _args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    editor.undo();
    Some(ExEffect::Ok)
}

pub(super) fn redo_handler<H: Host>(
    editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    _args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    editor.redo();
    Some(ExEffect::Ok)
}

// ---- earlier / later (time-travel undo) ------------------------------------

/// Parsed form of a `:earlier` / `:later` argument.
enum EarlierLaterArg {
    Steps(usize),
    Duration(std::time::Duration),
}

/// Parse a `:earlier` / `:later` argument string.
///
/// Accepted forms:
/// - `""` or `"N"` (no suffix) → `Steps(N)`, default N=1 when empty.
/// - `"Ns"` → `Duration(N seconds)`
/// - `"Nm"` → `Duration(N*60 seconds)`
/// - `"Nh"` → `Duration(N*3600 seconds)`
///
/// Returns `Err(msg)` on a parse failure.
fn parse_earlier_later_arg(arg: &str) -> Result<EarlierLaterArg, String> {
    let arg = arg.trim();
    if arg.is_empty() {
        return Ok(EarlierLaterArg::Steps(1));
    }
    if let Some(rest) = arg.strip_suffix('s') {
        let n: u64 = rest
            .parse()
            .map_err(|_| format!("invalid count before 's': {rest:?}"))?;
        return Ok(EarlierLaterArg::Duration(std::time::Duration::from_secs(n)));
    }
    if let Some(rest) = arg.strip_suffix('m') {
        let n: u64 = rest
            .parse()
            .map_err(|_| format!("invalid count before 'm': {rest:?}"))?;
        return Ok(EarlierLaterArg::Duration(std::time::Duration::from_secs(
            n * 60,
        )));
    }
    if let Some(rest) = arg.strip_suffix('h') {
        let n: u64 = rest
            .parse()
            .map_err(|_| format!("invalid count before 'h': {rest:?}"))?;
        return Ok(EarlierLaterArg::Duration(std::time::Duration::from_secs(
            n * 3600,
        )));
    }
    let n: usize = arg
        .parse()
        .map_err(|_| format!("invalid argument: {arg:?}"))?;
    Ok(EarlierLaterArg::Steps(n))
}

pub(super) fn earlier_handler<H: Host>(
    editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    match parse_earlier_later_arg(args) {
        Err(msg) => Some(ExEffect::Error(msg)),
        Ok(EarlierLaterArg::Steps(n)) => {
            let applied = editor.earlier_by_steps(n);
            let s = if applied == 1 { "" } else { "s" };
            Some(ExEffect::Info(format!("{applied} change{s} earlier")))
        }
        Ok(EarlierLaterArg::Duration(duration)) => {
            let target = std::time::SystemTime::now()
                .checked_sub(duration)
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            let applied = editor.earlier_by_time(target);
            let s = if applied == 1 { "" } else { "s" };
            Some(ExEffect::Info(format!("{applied} change{s} earlier")))
        }
    }
}

pub(super) fn later_handler<H: Host>(
    editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    match parse_earlier_later_arg(args) {
        Err(msg) => Some(ExEffect::Error(msg)),
        Ok(EarlierLaterArg::Steps(n)) => {
            let applied = editor.later_by_steps(n);
            let s = if applied == 1 { "" } else { "s" };
            Some(ExEffect::Info(format!("{applied} change{s} later")))
        }
        Ok(EarlierLaterArg::Duration(duration)) => {
            // "later by duration" = advance from now toward the future.
            // The redo stack holds entries timestamped at their original edit
            // time; restore all entries whose timestamp ≤ (now + duration).
            let now = std::time::SystemTime::now();
            let target = now.checked_add(duration).unwrap_or(now);
            let applied = editor.later_by_time(target);
            let s = if applied == 1 { "" } else { "s" };
            Some(ExEffect::Info(format!("{applied} change{s} later")))
        }
    }
}

pub(super) fn undolist_handler<H: Host>(
    editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    _args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(ExEffect::InfoTitled {
        title: "undolist",
        content: crate::listings::format_undolist(editor),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{
        buf_line,
        make_editor,
    };
    use hjkl_engine::{
        DefaultHost,
        Editor,
    };
    // ── undo / redo ──────────────────────────────────────────────────────────

    #[test]
    fn undo_handler_returns_ok() {
        let mut ed = make_editor();
        let result = undo_handler(&mut ed, "", None);
        assert_eq!(result, Some(ExEffect::Ok));
    }

    #[test]
    fn redo_handler_returns_ok() {
        let mut ed = make_editor();
        let result = redo_handler(&mut ed, "", None);
        assert_eq!(result, Some(ExEffect::Ok));
    }

    // ── earlier / later ──────────────────────────────────────────────────────

    #[test]
    fn earlier_no_arg_undoes_one_step() {
        let mut ed = make_editor();
        ed.push_undo();
        ed.push_undo();
        let before = ed.undo_stack_len();
        let result = earlier_handler(&mut ed, "", None);
        assert!(
            matches!(result, Some(ExEffect::Info(_))),
            "expected Info, got {result:?}"
        );
        assert_eq!(ed.undo_stack_len(), before - 1);
    }

    #[test]
    fn earlier_numeric_arg_undoes_n_steps() {
        let mut ed = make_editor();
        ed.push_undo();
        ed.push_undo();
        ed.push_undo();
        let result = earlier_handler(&mut ed, "2", None);
        assert!(
            matches!(result, Some(ExEffect::Info(_))),
            "expected Info, got {result:?}"
        );
        assert_eq!(ed.undo_stack_len(), 1);
    }

    #[test]
    fn earlier_5s_passes_5_second_duration() {
        // Parses without error; no undo entries present so 0 steps applied.
        let mut ed = make_editor();
        let result = earlier_handler(&mut ed, "5s", None);
        assert!(
            matches!(result, Some(ExEffect::Info(_))),
            "expected Info, got {result:?}"
        );
    }

    #[test]
    fn earlier_2m_passes_120_seconds() {
        let mut ed = make_editor();
        let result = earlier_handler(&mut ed, "2m", None);
        assert!(
            matches!(result, Some(ExEffect::Info(_))),
            "expected Info, got {result:?}"
        );
    }

    #[test]
    fn earlier_3h_passes_3_hours() {
        let mut ed = make_editor();
        let result = earlier_handler(&mut ed, "3h", None);
        assert!(
            matches!(result, Some(ExEffect::Info(_))),
            "expected Info, got {result:?}"
        );
    }

    #[test]
    fn earlier_bad_arg_returns_error() {
        let mut ed = make_editor();
        let result = earlier_handler(&mut ed, "xyz", None);
        assert!(
            matches!(result, Some(ExEffect::Error(_))),
            "expected Error, got {result:?}"
        );
    }

    #[test]
    fn later_no_arg_redoes_one_step() {
        let mut ed = make_editor();
        ed.push_undo();
        // Undo so there's something to redo.
        ed.undo();
        let result = later_handler(&mut ed, "", None);
        assert!(
            matches!(result, Some(ExEffect::Info(_))),
            "expected Info, got {result:?}"
        );
    }

    #[test]
    fn later_numeric_arg_redoes_n_steps() {
        let mut ed = make_editor();
        ed.push_undo();
        ed.push_undo();
        ed.push_undo();
        ed.earlier_by_steps(3);
        let result = later_handler(&mut ed, "2", None);
        assert!(
            matches!(result, Some(ExEffect::Info(_))),
            "expected Info, got {result:?}"
        );
        assert_eq!(ed.undo_stack_len(), 2);
    }

    #[test]
    fn later_5s_passes_5_second_duration() {
        let mut ed = make_editor();
        let result = later_handler(&mut ed, "5s", None);
        assert!(
            matches!(result, Some(ExEffect::Info(_))),
            "expected Info, got {result:?}"
        );
    }

    #[test]
    fn later_bad_arg_returns_error() {
        let mut ed = make_editor();
        let result = later_handler(&mut ed, "abc", None);
        assert!(
            matches!(result, Some(ExEffect::Error(_))),
            "expected Error, got {result:?}"
        );
    }

    #[test]
    fn earlier_dispatch_resolves_min_prefix_2() {
        let reg = crate::default_registry::<hjkl_engine::DefaultHost>();
        assert!(reg.resolve("ea").is_some(), ":ea must resolve to :earlier");
        assert_eq!(reg.resolve("ea").unwrap().name, "earlier");
        assert!(reg.resolve("earlier").is_some(), ":earlier must resolve");
    }

    #[test]
    fn later_dispatch_resolves_min_prefix_3() {
        let reg = crate::default_registry::<hjkl_engine::DefaultHost>();
        assert!(reg.resolve("lat").is_some(), ":lat must resolve to :later");
        assert_eq!(reg.resolve("lat").unwrap().name, "later");
        assert!(reg.resolve("later").is_some(), ":later must resolve");
    }

    // ── :earlier / :later over a branched undo TREE (Phase 2b, #297) ──────────
    //
    // `:earlier`/`:later` are `:` commands the compat-oracle can't drive, so
    // these are hand-authored. The branch is built with real keystrokes; every
    // expected value was probed against nvim v0.12.4 (`iA<Esc>uiB<Esc>` builds
    // root -> {A(seq1), B(seq2)}, current = B; `:earlier`/`:later` walk by seq).

    fn press(ed: &mut Editor<hjkl_buffer::View, DefaultHost>, keys: &str) {
        for input in hjkl_engine::decode_macro(keys) {
            hjkl_vim::dispatch_input(ed, input);
        }
    }

    #[test]
    fn earlier_count_walks_tree_by_seq_across_branches() {
        let mut ed = make_editor();
        press(&mut ed, "iA<Esc>uiB<Esc>");
        assert_eq!(buf_line(&ed, 0), "B");
        // :earlier 1 -> greatest seq below B(2) = the SIBLING A(1), not the
        // branch-local parent (root). Confirms the tree-wide seq walk.
        earlier_handler(&mut ed, "1", None);
        assert_eq!(buf_line(&ed, 0), "A");
        // :earlier 1 again -> root ("").
        earlier_handler(&mut ed, "1", None);
        assert_eq!(buf_line(&ed, 0), "");
        // :later 2 -> forward by seq back to B.
        later_handler(&mut ed, "2", None);
        assert_eq!(buf_line(&ed, 0), "B");
    }

    #[test]
    fn later_count_clamps_at_newest_state() {
        let mut ed = make_editor();
        press(&mut ed, "iA<Esc>uiB<Esc>");
        earlier_handler(&mut ed, "2", None); // -> root ("")
        assert_eq!(buf_line(&ed, 0), "");
        later_handler(&mut ed, "99", None); // clamp at the newest state (B)
        assert_eq!(buf_line(&ed, 0), "B");
    }

    // ── :undolist ─────────────────────────────────────────────────────────────

    #[test]
    fn undolist_lists_leaves_by_seq_with_current_marker() {
        let mut ed = make_editor();
        press(&mut ed, "iA<Esc>uiB<Esc>");
        match undolist_handler(&mut ed, "", None) {
            Some(ExEffect::InfoTitled { title, content }) => {
                assert_eq!(title, "undolist");
                let lines: Vec<&str> = content.lines().collect();
                // nvim lists only leaves: header + A(seq1) + B(seq2).
                assert!(lines[0].starts_with("number changes"), "header: {content}");
                assert_eq!(lines.len(), 3, "header + 2 leaves; got: {content}");
                assert!(lines[1].trim_start().starts_with("1 "), "row1: {content}");
                assert!(lines[2].trim_start().starts_with("2 "), "row2: {content}");
                // current is B (seq2) -> marked; A is not.
                assert!(lines[2].contains('>'), "current marker on B: {content}");
                assert!(!lines[1].contains('>'), "A not current: {content}");
            }
            other => panic!("expected InfoTitled, got {other:?}"),
        }
    }

    #[test]
    fn undolist_empty_history_reports_nothing() {
        let mut ed = make_editor();
        match undolist_handler(&mut ed, "", None) {
            Some(ExEffect::InfoTitled { content, .. }) => {
                assert!(content.contains("Nothing to undo"), "got: {content}");
            }
            other => panic!("expected InfoTitled, got {other:?}"),
        }
    }

    #[test]
    fn undolist_dispatch_resolves_min_prefix_5() {
        let reg = crate::default_registry::<hjkl_engine::DefaultHost>();
        assert_eq!(reg.resolve("undol").unwrap().name, "undolist");
        assert_eq!(reg.resolve("undolist").unwrap().name, "undolist");
        // Shorter prefixes still resolve to :undo.
        assert_eq!(reg.resolve("u").unwrap().name, "undo");
        assert_eq!(reg.resolve("undo").unwrap().name, "undo");
    }
}
