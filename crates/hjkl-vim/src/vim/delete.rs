//! Vim FSM: character delete, substitute, and to-end-of-line operators (`x`, `X`, `s`, `S`, `D`, `C`, `Y`).

use hjkl_vim_types::{
    InsertReason,
    LastChange,
    Motion,
    Operator,
};

use super::*;
use crate::vim_state::{
    vim,
    vim_mut,
};
use hjkl_engine::Editor;
use hjkl_engine::buf_helpers::{
    buf_cursor_pos,
    buf_line_chars,
};

/// `x` — delete `count` chars forward from the cursor, writing to the unnamed
/// register. Records `LastChange::CharDel` for dot-repeat.
pub fn delete_char_forward_bridge<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    count: usize,
) {
    // Read the register before `do_char_delete` consumes it, so `.` can
    // reuse it (`:h redo-register`).
    let register = vim(ed).pending_register;
    do_char_delete(ed, true, count.max(1));
    if !vim(ed).replaying {
        vim_mut(ed).last_change = Some(LastChange::CharDel {
            forward: true,
            count: count.max(1),
            register,
        });
    }
}
/// `X` — delete `count` chars backward from the cursor, writing to the unnamed
/// register. Records `LastChange::CharDel` for dot-repeat.
pub fn delete_char_backward_bridge<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    count: usize,
) {
    // Same as the `x` bridge: capture the register before it is consumed.
    let register = vim(ed).pending_register;
    do_char_delete(ed, false, count.max(1));
    if !vim(ed).replaying {
        vim_mut(ed).last_change = Some(LastChange::CharDel {
            forward: false,
            count: count.max(1),
            register,
        });
    }
}
/// `s` — substitute `count` chars (delete then enter Insert). Equivalent to
/// `cl`. Records `LastChange::OpMotion` for dot-repeat.
pub fn substitute_char_bridge<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    count: usize,
) {
    let register = vim(ed).pending_register;
    if on_closed_fold(ed) {
        // `cl` on a closed fold changes the whole fold, or just the line's
        // last character with the cursor on it; the operator path knows both.
        apply_op_with_motion(ed, Operator::Change, &Motion::Right, count.max(1));
    } else {
        substitute_chars(ed, count);
    }
    if !vim(ed).replaying {
        vim_mut(ed).last_change = Some(LastChange::OpMotion {
            op: Operator::Change,
            motion: Motion::Right,
            count: count.max(1),
            inserted: None,
            register,
        });
    }
}
fn substitute_chars<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    count: usize,
) {
    use hjkl_buffer::{
        Edit,
        MotionKind,
        Position,
    };
    ed.push_undo();
    ed.sync_buffer_content_from_textarea();
    // vim's `s` is `cl`: the deleted text lands in the unnamed register, so
    // `p` right after `s` pastes the substituted char. Collect it from each
    // delete's inverse (same shape as `do_char_delete` for `x`/`X`).
    let mut deleted = String::new();
    let count = if refuse_read_only_register(ed) {
        0
    } else {
        count.max(1)
    };
    for _ in 0..count {
        let cursor = buf_cursor_pos(ed.buffer());
        let line_chars = buf_line_chars(ed.buffer(), cursor.row);
        if cursor.col >= line_chars {
            break;
        }
        let inverse = ed.mutate_edit(Edit::DeleteRange {
            start: cursor,
            end: Position::new(cursor.row, cursor.col + 1),
            kind: MotionKind::Char,
        });
        if let Edit::InsertStr { text, .. } = inverse {
            deleted.push_str(&text);
        }
    }
    if !deleted.is_empty() {
        ed.record_yank_to_host(deleted.clone());
        let target = vim_mut(ed).pending_register.take();
        ed.record_delete(deleted, false, target);
    }
    begin_insert_noundo(ed, 1, InsertReason::AfterChange);
}
/// `S` — substitute the whole line (delete line contents then enter Insert).
/// Equivalent to `cc`. Records `LastChange::LineOp` for dot-repeat.
pub fn substitute_line_bridge<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    count: usize,
) {
    let register = vim(ed).pending_register;
    execute_line_op(ed, Operator::Change, count.max(1));
    if !vim(ed).replaying {
        vim_mut(ed).last_change = Some(LastChange::LineOp {
            op: Operator::Change,
            count: count.max(1),
            inserted: None,
            register,
        });
    }
}
/// Whether the cursor sits on a closed fold. `D` / `C` are `d$` / `c$`,
/// whose operator path takes a closed fold whole; the single-line shortcut
/// below would cut only the fold's first line.
fn on_closed_fold<H: hjkl_engine::types::Host>(ed: &Editor<hjkl_buffer::View, H>) -> bool {
    let row = ed.cursor().0;
    ed.buffer().is_row_hidden(row) || ed.buffer().is_row_hidden(row + 1)
}
/// `D` — delete from the cursor to end-of-line, writing to the `"reg` register
/// when one was named and the unnamed / `"-` pair otherwise. `[count]D` extends
/// the deletion down `count-1` lines (equivalent to `d[count]$`). Cursor parks
/// on the new last char. Records for dot-repeat.
pub fn delete_to_eol_bridge<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    count: usize,
) {
    // Peeked before the delete consumes it — see `operator::apply_op_double`.
    let register = vim(ed).pending_register;
    if refuse_read_only_register(ed) {
        // The cursor stays: `D`'s range starts under it.
    } else if count <= 1 && !on_closed_fold(ed) {
        ed.push_undo();
        delete_to_eol(ed);
        hjkl_engine::motions::move_left(ed.buffer_mut(), 1);
        // `D` is `d$`, and an operator sets curswant where it leaves the
        // cursor: a `j` after it aims for that column.
        remember_cursor_column(ed);
    } else {
        apply_op_with_motion(ed, Operator::Delete, &Motion::LineEnd, count);
    }
    if !vim(ed).replaying {
        vim_mut(ed).last_change = Some(LastChange::DeleteToEol {
            inserted: None,
            register,
        });
    }
}
/// `C` — change from the cursor to end-of-line (delete then enter Insert).
/// `[count]C` extends the change down `count-1` lines (equivalent to
/// `c[count]$`). Shares the delete path with `D`.
pub fn change_to_eol_bridge<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    count: usize,
) {
    let count = count.max(1);
    if count <= 1 && !on_closed_fold(ed) {
        // Stash the register before `delete_to_eol` consumes it; the insert-exit
        // handler rebuilds this `LastChange` to add the typed text and carries
        // the register across.
        let register = vim(ed).pending_register;
        ed.push_undo();
        if !refuse_read_only_register(ed) {
            delete_to_eol(ed);
        }
        if !vim(ed).replaying {
            vim_mut(ed).last_change = Some(LastChange::DeleteToEol {
                inserted: None,
                register,
            });
        }
        begin_insert_noundo(ed, 1, InsertReason::DeleteToEol);
    } else {
        // Stash last_change before the operation so AfterChange insert-exit
        // can fill in the `inserted` text for dot-repeat.
        if !vim(ed).replaying {
            let register = vim(ed).pending_register;
            vim_mut(ed).last_change = Some(LastChange::OpMotion {
                op: Operator::Change,
                motion: Motion::LineEnd,
                count,
                inserted: None,
                register,
            });
        }
        apply_op_with_motion(ed, Operator::Change, &Motion::LineEnd, count);
    }
}
/// `Y` — yank from the cursor to end-of-line (same as `y$` in Vim 8 default).
pub fn yank_to_eol_bridge<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    count: usize,
) {
    apply_op_with_motion(ed, Operator::Yank, &Motion::LineEnd, count.max(1));
}
#[cfg(test)]
mod substitute_char_tests {
    use hjkl_buffer::View;
    use hjkl_engine::{
        DefaultHost,
        Input,
        Key,
        Options,
    };

    fn inp(key: Key) -> Input {
        Input {
            key,
            ctrl: false,
            alt: false,
            shift: false,
        }
    }

    /// `yy` then `s<Esc>`: vim's `s` is `cl`, so the substituted char must
    /// overwrite the unnamed register (nvim parity — `p` after `s` pastes it).
    /// The `yy` primes the register with a linewise yank so this proves `s`
    /// REPLACES prior register content rather than merely leaving it alone.
    #[test]
    fn substitute_char_writes_deleted_text_to_unnamed_register() {
        let mut ed = crate::vim::vim_editor(
            View::from_str("ab\ncd"),
            DefaultHost::new(),
            Options::default(),
        );
        // `s` maps to sneak by default — disable it so `s` substitutes.
        ed.settings_mut().motion_sneak = false;
        crate::dispatch_input(&mut ed, inp(Key::Char('y')));
        crate::dispatch_input(&mut ed, inp(Key::Char('y')));
        crate::dispatch_input(&mut ed, inp(Key::Char('s')));
        crate::dispatch_input(&mut ed, inp(Key::Esc));
        assert_eq!(
            ed.with_registers(|r| r.unnamed.text.clone()),
            "a",
            "s must put the substituted char in the unnamed register"
        );
    }
}
