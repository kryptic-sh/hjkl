//! `:normal` built-in ex command.

use crate::{
    effect::ExEffect,
    range::LineRange,
};
use hjkl_engine::Host;

// ---- normal ----------------------------------------------------------------

/// Replay `keys` as Normal-mode input through the vim FSM, then force Normal
/// mode at the end — nvim terminates an unclosed insert/visual/operator-pending
/// state when a `:normal` invocation finishes (`:normal iX` leaves `X` inserted
/// and returns to Normal). An `<Esc>` keystroke models this exactly.
fn replay_normal_keys<H: Host>(
    editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    keys: &[hjkl_engine::input::Input],
) {
    for k in keys.iter().copied() {
        hjkl_vim::dispatch_input(editor, k);
    }
    hjkl_vim::dispatch_input(
        editor,
        hjkl_engine::input::Input {
            key: hjkl_engine::input::Key::Esc,
            ..Default::default()
        },
    );
}

/// `:[range]normal[!] {keys}` — execute `{keys}` as Normal-mode keystrokes via
/// the vim FSM (issue #283, item V4).
///
/// - No range → run once at the current cursor position.
/// - With a range → run once per line. nvim uses a FIXED upper line-number
///   bound (`line2`, captured before any mutation) and walks the current line
///   from `line1` upward by 1, forcing the cursor to column 0 of that line each
///   step and CLAMPING it to the last line once the buffer shrinks. It does NOT
///   re-mark rows the way `:g` does — verified against nvim v0.12.4:
///   `:%normal dd` empties a 3-line buffer, but `:1,2normal dd` leaves the
///   middle line, and `:%normal yyp` yields `a a a a b c` (only the first line
///   is repeatedly duplicated because the cursor keeps landing on the growing
///   run of copies at the top).
///
/// `args` is the verbatim key string: [`split_name_args`](crate::parse) already
/// stripped the command name + leading whitespace but kept internal/trailing
/// spaces and `|` (nvim: `:normal` consumes the rest of the line — `|` does not
/// start a new command). An empty argument is an error (nvim E471).
///
/// The bang (`:normal!`) skips user mappings in vim; hjkl's macro replay never
/// applies user mappings, so `:normal!` is observationally identical to
/// `:normal` here and both route through this handler.
///
/// The whole invocation is a single undo group (nvim: one `u` reverts a
/// `:%normal` entirely). An [`hjkl_engine::UndoGroup`] guard coalesces the
/// base checkpoint and every per-command checkpoint the FSM records during
/// replay into one undo entry; a no-op `:normal` (pure motion) mutates nothing
/// so the guard drops its armed snapshot, recording none — exactly as nvim.
pub fn normal_handler<H: Host>(
    editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    range: Option<LineRange>,
) -> Option<ExEffect> {
    if args.is_empty() {
        return Some(ExEffect::Error("E471: Argument required: normal".into()));
    }
    let keys = hjkl_engine::decode_macro(args);

    let _undo_group = editor.undo_group();
    // Arm the group with the pre-`:normal` state (and cursor) up front, so the
    // single coalesced entry restores to where the command started.
    editor.push_undo();

    match range {
        None => replay_normal_keys(editor, &keys),
        Some(r) => {
            let line2 = r.end_one_based();
            let mut lnum = r.start_one_based();
            while lnum <= line2 {
                let count = editor.buffer().row_count();
                if count == 0 {
                    break;
                }
                let row = (lnum - 1).min(count - 1);
                editor.jump_cursor(row, 0);
                replay_normal_keys(editor, &keys);
                lnum += 1;
            }
        }
    }

    editor.mark_content_dirty();
    Some(ExEffect::Ok)
}

#[cfg(test)]
mod tests {
    use super::super::tests::dispatch;
    use super::*;
    use crate::test_util::{
        buf_lines,
        make_editor_with_lines,
    };
    // ---- :normal undo grouping (issue #294) --------------------------------

    #[test]
    fn normal_percent_is_single_undo_step() {
        // `:%normal Ax` appends "x" to every line; one undo reverts them all,
        // recorded as exactly one undo entry (behavior preserved, now via the
        // undo_group primitive rather than the base_len/pop_last_undo hack).
        let mut ed = make_editor_with_lines(&["a", "b", "c"]);
        assert_eq!(ed.undo_stack_len(), 0);
        assert_eq!(dispatch(&mut ed, "%normal Ax"), Some(ExEffect::Ok));
        assert_eq!(buf_lines(&ed), vec!["ax", "bx", "cx"]);
        assert_eq!(ed.undo_stack_len(), 1, ":%normal must be one undo group");
        ed.undo();
        assert_eq!(buf_lines(&ed), vec!["a", "b", "c"]);
        assert_eq!(ed.undo_stack_len(), 0);
    }

    #[test]
    fn normal_single_line_is_single_undo_step() {
        let mut ed = make_editor_with_lines(&["hello"]);
        assert_eq!(dispatch(&mut ed, "normal A!"), Some(ExEffect::Ok));
        assert_eq!(buf_lines(&ed), vec!["hello!"]);
        assert_eq!(ed.undo_stack_len(), 1);
        ed.undo();
        assert_eq!(buf_lines(&ed), vec!["hello"]);
    }

    #[test]
    fn normal_noop_creates_zero_undo_entries() {
        // Pure-motion keys mutate nothing, so the group leaves no undo entry
        // (nvim records none for a no-op :normal).
        let mut ed = make_editor_with_lines(&["hello", "world"]);
        assert_eq!(ed.undo_stack_len(), 0);
        assert_eq!(dispatch(&mut ed, "%normal l"), Some(ExEffect::Ok));
        assert_eq!(buf_lines(&ed), vec!["hello", "world"]);
        assert_eq!(
            ed.undo_stack_len(),
            0,
            "a no-op :normal must not push an undo entry"
        );
    }
}
