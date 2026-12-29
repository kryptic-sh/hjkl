//! Vim FSM: insert and replace mode entry (`i`, `I`, `a`, `A`, `o`, `O`, `R`).

use hjkl_vim_types::{
    InsertEntry,
    InsertReason,
};

use super::*;
use crate::vim_state::vim_mut;
use hjkl_engine::Editor;
use hjkl_engine::buf_helpers::{
    buf_cursor_pos,
    buf_line,
    buf_line_chars,
    buf_set_cursor_rc,
};

/// `i` — begin Insert at the cursor. `count` is stored in the session for
/// insert-exit replay. Returns `true`.
pub fn enter_insert_i_bridge<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    count: usize,
) {
    begin_insert(ed, count.max(1), InsertReason::Enter(InsertEntry::I));
}
/// `I` — move to the insert start (see [`move_to_insert_start`]) then begin
/// Insert. `count` stored for replay.
pub fn enter_insert_shift_i_bridge<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    count: usize,
) {
    move_to_insert_start(ed);
    begin_insert(ed, count.max(1), InsertReason::Enter(InsertEntry::ShiftI));
}
/// `a` — advance past the cursor char then begin Insert. `count` for replay.
pub fn enter_insert_a_bridge<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    count: usize,
) {
    hjkl_engine::motions::move_right_to_end(ed.buffer_mut(), 1);
    begin_insert(ed, count.max(1), InsertReason::Enter(InsertEntry::A));
}
/// `A` — move to end-of-line then begin Insert. `count` for replay.
pub fn enter_insert_shift_a_bridge<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    count: usize,
) {
    hjkl_engine::motions::move_line_end(ed.buffer_mut());
    hjkl_engine::motions::move_right_to_end(ed.buffer_mut(), 1);
    begin_insert(ed, count.max(1), InsertReason::Enter(InsertEntry::ShiftA));
}
/// `o` — open a new line below the cursor and begin Insert.
/// When `formatoptions` has `o` and the current line is a comment, the
/// continuation prefix is inserted automatically.
pub fn open_line_below_bridge<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    count: usize,
) {
    use hjkl_buffer::{
        Edit,
        Position,
    };
    move_to_closed_fold_edge(ed, false);
    ed.push_undo();
    begin_insert_noundo(ed, count.max(1), InsertReason::Open { above: false });
    ed.sync_buffer_content_from_textarea();
    let row = buf_cursor_pos(ed.buffer()).row;
    let line_chars = buf_line_chars(ed.buffer(), row);
    let prev_line = buf_line(ed.buffer(), row).unwrap_or_default();

    // formatoptions `o`: continue comment on open-below.
    let comment_cont = if ed.settings().formatoptions.contains('o') {
        continue_comment(ed.buffer(), ed.settings(), row)
    } else {
        None
    };

    let suffix = if let Some(cont) = comment_cont {
        format!("\n{cont}")
    } else {
        let indent = compute_enter_indent(ed.settings(), &prev_line);
        if !indent.is_empty() {
            vim_mut(ed).auto_indent_row = Some(row + 1);
        }
        format!("\n{indent}")
    };
    ed.mutate_edit(Edit::InsertStr {
        at: Position::new(row, line_chars),
        text: suffix,
    });
    restart_insert_snapshot(ed);
}
/// vim's `n_opencmd`: on a closed fold `O` opens above the fold's first line
/// and `o` below its last, so the cursor moves to that line first, keeping its
/// column, and the undo step saved after it returns there.
fn move_to_closed_fold_edge<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    first: bool,
) {
    let (row, col) = ed.cursor();
    let (top, bot) = expand_linewise_over_closed_folds(ed.buffer(), row, row);
    let edge = if first { top } else { bot };
    if edge != row {
        let col = col.min(buf_line_chars(ed.buffer(), edge).saturating_sub(1));
        buf_set_cursor_rc(ed.buffer_mut(), edge, col);
    }
}
/// Restart the insert session's "before" snapshot at the freshly opened line.
/// The session began before `o` / `O` opened it, so without this the text it
/// records for `.` would include the opened line break and the indent or
/// comment leader that came with it, which the repeat adds again itself.
fn restart_insert_snapshot<H: hjkl_engine::types::Host>(ed: &mut Editor<hjkl_buffer::View, H>) {
    let (row, col) = ed.cursor();
    let rope = hjkl_engine::types::Query::rope(ed.buffer());
    if let Some(session) = vim_mut(ed).insert_session.as_mut() {
        session.before_rope = rope;
        session.row_min = row;
        session.row_max = row;
        // The typed text starts on the opened line, after its leader.
        session.start_row = row;
        session.start_col = col;
    }
}
/// `O` — open a new line above the cursor and begin Insert.
/// When `formatoptions` has `o` and the current line is a comment, the
/// continuation prefix is inserted automatically on the new line above.
pub fn open_line_above_bridge<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    count: usize,
) {
    use hjkl_buffer::{
        Edit,
        Position,
    };
    move_to_closed_fold_edge(ed, true);
    ed.push_undo();
    begin_insert_noundo(ed, count.max(1), InsertReason::Open { above: true });
    ed.sync_buffer_content_from_textarea();
    let row = buf_cursor_pos(ed.buffer()).row;

    // formatoptions `o`: continue comment on open-above (current line drives).
    let comment_cont = if ed.settings().formatoptions.contains('o') {
        continue_comment(ed.buffer(), ed.settings(), row)
    } else {
        None
    };

    // `new_line_content` is the text of the new line (without the trailing `\n`).
    // Used to position the cursor at the end of that content after the move.
    let (insert_text, new_line_content) = if let Some(cont) = comment_cont {
        let content = cont.clone();
        (format!("{cont}\n"), content)
    } else {
        // vim `O` autoindent copies the CURRENT line's indent (the line the
        // cursor sits on, which becomes the line *below* the new one), NOT the
        // line above. Using the line above wrongly inherits a deeper child's
        // indent when the cursor is on a shallower line (e.g. explorer tree:
        // `O` on a dir whose preceding row is its own nested child).
        let cur = buf_line(ed.buffer(), row).unwrap_or_default();
        let indent = compute_enter_indent(ed.settings(), &cur);
        if !indent.is_empty() {
            vim_mut(ed).auto_indent_row = Some(row);
        }
        let content = indent.clone();
        (format!("{indent}\n"), content)
    };
    ed.mutate_edit(Edit::InsertStr {
        at: Position::new(row, 0),
        text: insert_text,
    });
    // The new line is `row` itself; a fold-aware `k` from the line pushed
    // below it would step over a closed fold that line starts.
    buf_set_cursor_rc(ed.buffer_mut(), row, new_line_content.chars().count());
    restart_insert_snapshot(ed);
}
/// `R` — enter Replace mode (overstrike). `count` stored for replay.
pub fn enter_replace_mode_bridge<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    count: usize,
) {
    // Guard delegated to begin_insert which already checks modifiable/Blame.
    begin_insert(ed, count.max(1), InsertReason::Replace);
}
