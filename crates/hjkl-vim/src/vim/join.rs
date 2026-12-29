//! Vim FSM: line joining (`J` / `gJ`).

use hjkl_vim_types::{
    LastChange,
    Mode,
};

use super::*;
use crate::vim_state::{
    vim,
    vim_mut,
};
use hjkl_engine::Editor;
use hjkl_engine::buf_helpers::{
    buf_cursor_pos,
    buf_line,
    buf_line_chars,
    buf_row_count,
    buf_set_cursor_rc,
};

/// Whether `row` has a line below it for `J` / `gJ` to pull up. Vim does
/// not join with ropey's phantom trailing empty row (the ropey
/// representation of a trailing newline), so a phantom is no line below.
fn has_line_to_join<H: hjkl_engine::types::Host>(
    ed: &Editor<hjkl_buffer::View, H>,
    row: usize,
) -> bool {
    let n_rows = buf_row_count(ed.buffer());
    row + 1 < n_rows
        && !(row + 2 >= n_rows && buf_line(ed.buffer(), row + 1).is_some_and(|s| s.is_empty()))
}
/// `[count]J` / `[count]gJ` from the last line join nothing, but with a
/// count of 3 or more vim still moves the cursor to column 0 — column 0
/// itself, not the first non-blank; a bare or `2` count keeps the column.
/// Call before the joins.
pub fn reset_column_for_counted_join_on_last_line<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    count: usize,
) {
    let row = buf_cursor_pos(ed.buffer()).row;
    if count >= 3 && !has_line_to_join(ed, row) {
        buf_set_cursor_rc(ed.buffer_mut(), row, 0);
    }
}
/// Returns `false` when the cursor is on the last line (nothing to
/// join) so counted loops can stop instead of spinning.
pub fn join_line<H: hjkl_engine::types::Host>(ed: &mut Editor<hjkl_buffer::View, H>) -> bool {
    join_next_line(ed, &mut JoinRun::default())
}
/// What vim's `do_join` carries from one join of a command to the next:
/// the last character of the segment joined before (its `endcurr1`), which
/// decides whether the next join inserts a space. `None` until the first
/// join, which reads the cursor line's own last character instead; an empty
/// segment leaves `Some(None)`, so `"a "` joined over an empty line and then
/// `"b"` still gets a space before `b`.
#[derive(Default)]
pub struct JoinRun {
    prev_end: Option<Option<char>>,
}
/// One join of a `J` command, continuing `run`. See [`join_line`].
pub fn join_next_line<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    run: &mut JoinRun,
) -> bool {
    use hjkl_buffer::{
        Edit,
        Position,
    };
    ed.sync_buffer_content_from_textarea();
    let row = buf_cursor_pos(ed.buffer()).row;
    if !has_line_to_join(ed, row) {
        return false;
    }
    let cur_line = buf_line(ed.buffer(), row).unwrap_or_default();
    let next_raw = buf_line(ed.buffer(), row + 1).unwrap_or_default();
    // `'formatoptions'` `j`: a comment line joined onto a comment line loses
    // its leader, blanks after it included.
    let leader = joined_comment_leader(ed, &cur_line, &next_raw);
    let next_body: String = match &leader {
        Some(l) => next_raw.chars().skip(l.len).collect(),
        None => next_raw.clone(),
    };
    let next_trimmed = next_body.trim_start();
    let cur_chars = cur_line.chars().count();
    let next_chars = next_raw.chars().count();
    // `J` inserts a single space iff both sides are non-empty after
    // stripping the next line's leading whitespace, unless the segment
    // joined before ends in a blank or the next one starts with `)`.
    let prev_end = run.prev_end.unwrap_or_else(|| cur_line.chars().next_back());
    run.prev_end = Some(next_trimmed.chars().next_back());
    let separator = if !cur_line.is_empty()
        && !next_trimmed.is_empty()
        && !matches!(prev_end, Some(' ' | '\t'))
        && !next_trimmed.starts_with(')')
    {
        " "
    } else {
        ""
    };
    let joined = format!("{cur_line}{separator}{next_trimmed}");
    let joined_chars = joined.chars().count();
    // The next line's marks follow its text onto this row, less the indent
    // the join strips; one inside that indent lands on the join point.
    let indent = next_chars - next_trimmed.chars().count();
    let text_start = cur_chars + separator.len();
    ed.join_row_marks(row + 1, row, |c| {
        if c < indent {
            cur_chars
        } else {
            c - indent + text_start
        }
    });
    ed.mutate_edit(Edit::Replace {
        start: Position::new(row, 0),
        end: Position::new(row + 1, next_chars),
        with: joined,
    });
    // Vim parks the cursor on the inserted space — or at the join
    // point when no space went in (which is the same column either
    // way, since the space sits exactly at `cur_chars`). Joining an
    // empty or blank line appends nothing, and the join point is then
    // past the end: vim clamps it onto the last character.
    buf_set_cursor_rc(
        ed.buffer_mut(),
        row,
        cur_chars.min(joined_chars.saturating_sub(1)),
    );
    true
}
/// The leader `'formatoptions'` `j` strips from `next` when it is joined
/// onto `cur`: only when both lines are comments (vim's `do_join` keeps the
/// leader after a line that is not one).
fn joined_comment_leader<H: hjkl_engine::types::Host>(
    ed: &Editor<hjkl_buffer::View, H>,
    cur: &str,
    next: &str,
) -> Option<crate::vim::CommentLeader> {
    let settings = ed.settings();
    if !settings.formatoptions.contains('j') {
        return None;
    }
    crate::vim::comment_leader(cur, &settings.comments, settings.tabstop)?;
    crate::vim::comment_leader(next, &settings.comments, settings.tabstop)
}
/// `gJ` — join the next line onto the current one without inserting a
/// separating space or stripping leading whitespace.
/// Returns `false` when the cursor is on the last line. See [`join_line`].
pub fn join_line_raw<H: hjkl_engine::types::Host>(ed: &mut Editor<hjkl_buffer::View, H>) -> bool {
    use hjkl_buffer::Edit;
    ed.sync_buffer_content_from_textarea();
    let row = buf_cursor_pos(ed.buffer()).row;
    if !has_line_to_join(ed, row) {
        return false;
    }
    let join_col = buf_line_chars(ed.buffer(), row);
    // `'formatoptions'` `j`: drop the joined comment line's leader, keeping
    // the blank after it, as vim's `gJ` does.
    let cur_line = buf_line(ed.buffer(), row).unwrap_or_default();
    let next_raw = buf_line(ed.buffer(), row + 1).unwrap_or_default();
    if let Some(l) = joined_comment_leader(ed, &cur_line, &next_raw) {
        ed.mutate_edit(Edit::DeleteRange {
            start: hjkl_buffer::Position::new(row + 1, 0),
            end: hjkl_buffer::Position::new(row + 1, l.string_end),
            kind: hjkl_buffer::MotionKind::Char,
        });
    }
    ed.mutate_edit(Edit::JoinLines {
        row,
        count: 1,
        with_space: false,
    });
    // Vim leaves the cursor at the join point (end of original line),
    // clamped onto the last character when the joined line added nothing.
    let last_col = buf_line_chars(ed.buffer(), row).saturating_sub(1);
    buf_set_cursor_rc(ed.buffer_mut(), row, join_col.min(last_col));
    true
}
/// Visual-mode `J` (`with_space = true`) / `gJ` (`with_space = false`) — join
/// every line spanned by the selection into one. A single-line selection joins
/// the current line with the one below (matching normal-mode `J`).
pub fn visual_join<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    with_space: bool,
) {
    let (cursor_row, cursor_col) = ed.cursor();
    // `start_col`: the selection's start column, where vim leaves the cursor
    // when there is nothing to join.
    let (top, bot, start_col) = match vim(ed).mode {
        Mode::VisualLine => (
            cursor_row.min(vim(ed).visual_line_anchor),
            cursor_row.max(vim(ed).visual_line_anchor),
            0,
        ),
        Mode::VisualBlock => {
            let a = vim(ed).block_anchor;
            (
                a.0.min(cursor_row),
                a.0.max(cursor_row),
                a.1.min(cursor_col),
            )
        }
        Mode::Visual => {
            let a = vim(ed).visual_anchor;
            let start = a.min((cursor_row, cursor_col));
            (a.0.min(cursor_row), a.0.max(cursor_row), start.1)
        }
        _ => return,
    };
    // N selected lines → N-1 joins; a single line still does one join (with the
    // line below) like normal-mode `J`.
    let joins = (bot - top).max(1);
    ed.push_undo();
    buf_set_cursor_rc(ed.buffer_mut(), top, 0);
    let mut joined_any = false;
    let mut run = JoinRun::default();
    for _ in 0..joins {
        let joined = if with_space {
            join_next_line(ed, &mut run)
        } else {
            join_line_raw(ed)
        };
        if !joined {
            break;
        }
        joined_any = true;
    }
    if !joined_any {
        // Nothing to join (a one-row selection on the last line): vim leaves
        // the cursor where the selection starts, not at column 0.
        buf_set_cursor_rc(ed.buffer_mut(), top, start_col);
    }
    // B1: visual `J`/`gJ` is exactly `[joins + 1]J`/`gJ` from the top row —
    // reuse the existing `JoinLine` dot-repeat entry (`:h v_J`) rather than
    // adding a bespoke visual variant; replay already starts at whatever
    // row the cursor is on, same as this function does via the
    // `buf_set_cursor_rc` above.
    if !vim(ed).replaying {
        vim_mut(ed).last_change = Some(LastChange::JoinLine { count: joins });
    }
    vim_mut(ed).mode = Mode::Normal;
    remember_cursor_column(ed);
}
/// `J` — join `count` lines (default 2) onto the current one, inserting a
/// single space between each pair (vim semantics). Records for dot-repeat.
pub fn join_line_bridge<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    count: usize,
) {
    // vim `[count]J` joins `count` lines together — i.e. `count - 1` joins.
    // Bare `J` (and `1J`) join the current line with the one below (1 join).
    // One undo group for the whole counted command: nvim reverts `3J` with a
    // single `u`, not one per join. A group that ends up mutating nothing
    // (no line below) leaves zero undo entries, also matching nvim.
    let joins = count.max(2) - 1;
    reset_column_for_counted_join_on_last_line(ed, count);
    let _group = ed.undo_group();
    let mut run = JoinRun::default();
    for _ in 0..joins {
        ed.push_undo();
        if !join_next_line(ed, &mut run) {
            break;
        }
    }
    if !vim(ed).replaying {
        vim_mut(ed).last_change = Some(LastChange::JoinLine { count: joins });
    }
    remember_cursor_column(ed);
}
