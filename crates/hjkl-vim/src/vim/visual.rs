//! Vim FSM: visual.
//!
//! Split out of the monolithic `vim.rs` (#267 follow-up).

use hjkl_vim_types::{
    LastVisual,
    Mode,
    Operator,
    Pending,
};

use super::*;
use crate::vim_state::{
    vim,
    vim_mut,
};
use hjkl_engine::Editor;
use hjkl_engine::buf_helpers::{
    buf_line,
    buf_row_count,
    buf_set_cursor_rc,
};

/// Drop the `Blame` view overlay whenever the input mode is no longer
/// `Normal`. BLAME is a Normal-only read-only view; entering Insert/Visual/etc.
/// (by keyboard, mouse drag, or programmatic transition) implicitly leaves it.
/// Called from every mode-transition funnel so the FSM is the single source of
/// truth — the host never has to police this.
#[inline]
pub fn drop_blame_if_left_normal<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
) {
    if vim(ed).current_mode != hjkl_engine::VimMode::Normal {
        ed.set_view_mode(hjkl_engine::ViewMode::Normal);
    }
}
/// Helper — set both the FSM-internal `mode` and the stable `current_mode`
/// field in one call. Every Phase 6.3 bridge that changes mode calls this so
/// `vim_mode()` stays correct without going through the FSM's `step()` loop.
#[inline]
pub fn set_vim_mode_bridge<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    mode: Mode,
) {
    vim_mut(ed).mode = mode;
    vim_mut(ed).current_mode = vim_mut(ed).public_mode();
    drop_blame_if_left_normal(ed);
}
/// `v` from Normal — enter charwise Visual mode. Anchors at the current
/// cursor position; the cursor IS the live end of the selection.
pub fn enter_visual_char_bridge<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
) {
    let cur = ed.cursor();
    vim_mut(ed).visual_anchor = cur;
    set_vim_mode_bridge(ed, Mode::Visual);
}
/// `V` from Normal — enter linewise Visual mode. Anchors the whole line
/// containing the current cursor; `o` still swaps the anchor row.
pub fn enter_visual_line_bridge<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
) {
    let (row, _) = ed.cursor();
    vim_mut(ed).visual_anchor = ed.cursor();
    vim_mut(ed).visual_line_anchor = row;
    set_vim_mode_bridge(ed, Mode::VisualLine);
}
/// `<C-v>` from Normal — enter Visual-block mode. Anchors at the current
/// cursor; `block_vcol` is seeded from the cursor column so h/l navigation
/// preserves the desired virtual column.
pub fn enter_visual_block_bridge<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
) {
    let cur = ed.cursor();
    vim_mut(ed).block_anchor = cur;
    vim_mut(ed).block_vcol = cur.1;
    vim_mut(ed).block_to_eol = false;
    set_vim_mode_bridge(ed, Mode::VisualBlock);
}
/// Compute the `'<` / `'>` mark positions implied by a visual-mode exit.
///
/// Returns `(lo, hi)` — the low and high mark, always position-ordered, never
/// selection-ordered. Per flavour:
///
/// - `Visual` — the snapshot's anchor/cursor sorted by `(row, col)`.
/// - `VisualLine` — `(top_row, 0)` and `(bot_row, last_col)`, where `last_col`
///   is the **char** count of the bottom row minus one (char columns, not
///   bytes and not graphemes — matches the rest of the FSM's column math).
/// - `VisualBlock` — the block's top-left / bottom-right corners, which are
///   *not* the tuple-ordered anchor/cursor.
///
/// Single source of truth for both visual-exit sites: the FSM epilogue in
/// [`crate::step::end_step`] and the out-of-FSM [`exit_visual_to_normal_bridge`].
pub fn visual_marks_range<H: hjkl_engine::types::Host>(
    ed: &Editor<hjkl_buffer::View, H>,
    snap: &LastVisual,
) -> ((usize, usize), (usize, usize)) {
    match snap.mode {
        Mode::VisualLine => {
            let r_lo = snap.anchor.0.min(snap.cursor.0);
            let r_hi = snap.anchor.0.max(snap.cursor.0);
            let vl_rope = ed.buffer().rope();
            let r_hi_clamped = r_hi.min(vl_rope.len_lines().saturating_sub(1));
            let last_col = hjkl_buffer::rope_line_str(&vl_rope, r_hi_clamped)
                .chars()
                .count()
                .saturating_sub(1);
            ((r_lo, 0), (r_hi, last_col))
        }
        Mode::VisualBlock => {
            let (r1, c1) = snap.anchor;
            let (r2, c2) = snap.cursor;
            ((r1.min(r2), c1.min(c2)), (r1.max(r2), c1.max(c2)))
        }
        // `Visual` and every non-visual mode share the plain sorted-pair rule.
        _ => {
            if snap.anchor <= snap.cursor {
                (snap.anchor, snap.cursor)
            } else {
                (snap.cursor, snap.anchor)
            }
        }
    }
}
/// Esc from any visual mode — set `<` / `>` marks (per `:h v_:`), stash the
/// selection for `gv` re-entry, and return to Normal. Replicates the
/// `pre_visual_snapshot` logic in `step()` so callers outside the FSM get
/// identical behaviour.
pub fn exit_visual_to_normal_bridge<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
) {
    // Build the same snapshot that `step()` captures at pre-step time.
    let snap: Option<LastVisual> = match vim(ed).mode {
        Mode::Visual => Some(LastVisual {
            mode: Mode::Visual,
            anchor: vim(ed).visual_anchor,
            cursor: ed.cursor(),
            block_vcol: 0,
        }),
        Mode::VisualLine => Some(LastVisual {
            mode: Mode::VisualLine,
            anchor: vim(ed).visual_anchor,
            cursor: ed.cursor(),
            block_vcol: 0,
        }),
        Mode::VisualBlock => Some(LastVisual {
            mode: Mode::VisualBlock,
            anchor: vim(ed).block_anchor,
            cursor: ed.cursor(),
            block_vcol: vim(ed).block_vcol,
        }),
        _ => None,
    };
    // Transition to Normal first (matches FSM order).
    vim_mut(ed).pending = Pending::None;
    vim_mut(ed).reset_count();
    vim_mut(ed).insert_session = None;
    set_vim_mode_bridge(ed, Mode::Normal);
    // The snapshot above keeps a cursor on the NUL for `gv`; Normal mode
    // itself stands on the last character.
    clamp_cursor_to_normal_mode(ed);
    // Set `<` / `>` marks and stash `last_visual` — the same epilogue the FSM
    // runs when it detects a visual → non-visual transition, sharing the mark
    // math via `visual_marks_range`.
    if let Some(snap) = snap {
        let (lo, hi) = visual_marks_range(ed, &snap);
        ed.set_mark('<', lo);
        ed.set_mark('>', hi);
        vim_mut(ed).last_visual = Some(snap);
    }
}
/// `o` in Visual / VisualLine / VisualBlock — swap the cursor and anchor
/// without mutating the selection range. In charwise mode the cursor jumps
/// to the old anchor and the anchor takes the old cursor. In linewise mode
/// the anchor *row* swaps with the current cursor row. In block mode the
/// block corners swap.
pub fn visual_o_toggle_bridge<H: hjkl_engine::types::Host>(ed: &mut Editor<hjkl_buffer::View, H>) {
    match vim(ed).mode {
        Mode::Visual => {
            let cur = ed.cursor();
            let anchor = vim(ed).visual_anchor;
            vim_mut(ed).visual_anchor = cur;
            ed.jump_cursor(anchor.0, anchor.1);
        }
        Mode::VisualLine => {
            let cur = ed.cursor();
            let anchor = vim(ed).visual_anchor;
            vim_mut(ed).visual_anchor = cur;
            vim_mut(ed).visual_line_anchor = cur.0;
            ed.jump_cursor(anchor.0, anchor.1);
        }
        Mode::VisualBlock => {
            let cur = ed.cursor();
            let anchor = vim(ed).block_anchor;
            vim_mut(ed).block_anchor = cur;
            vim_mut(ed).block_vcol = anchor.1;
            ed.jump_cursor(anchor.0, anchor.1);
        }
        _ => {}
    }
}
/// `gv` — restore the last visual selection (mode + anchor + cursor).
/// No-op if no selection was ever stored. Mirrors the `gv` arm in
/// `handle_normal_g`.
pub fn reenter_last_visual_bridge<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
) {
    if let Some(snap) = vim(ed).last_visual {
        match snap.mode {
            Mode::Visual => {
                vim_mut(ed).visual_anchor = snap.anchor;
                set_vim_mode_bridge(ed, Mode::Visual);
            }
            Mode::VisualLine => {
                vim_mut(ed).visual_anchor = snap.anchor;
                vim_mut(ed).visual_line_anchor = snap.anchor.0;
                set_vim_mode_bridge(ed, Mode::VisualLine);
            }
            Mode::VisualBlock => {
                vim_mut(ed).block_anchor = snap.anchor;
                vim_mut(ed).block_vcol = snap.block_vcol;
                set_vim_mode_bridge(ed, Mode::VisualBlock);
            }
            _ => {}
        }
        ed.jump_cursor(snap.cursor.0, snap.cursor.1);
    }
}
/// Direct mode-transition entry point for external controllers (e.g.
/// hjkl-vim). Sets both the FSM-internal `mode` and the stable
/// `current_mode`. Use sparingly — prefer the semantic primitives
/// (`enter_visual_char_bridge`, `enter_insert_i_bridge`, …) which also
/// set up the required bookkeeping (anchors, sessions, …).
pub fn set_mode_bridge<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    mode: hjkl_engine::VimMode,
) {
    let internal = match mode {
        hjkl_engine::VimMode::Normal => Mode::Normal,
        hjkl_engine::VimMode::Insert => Mode::Insert,
        hjkl_engine::VimMode::Visual => Mode::Visual,
        hjkl_engine::VimMode::VisualLine => Mode::VisualLine,
        hjkl_engine::VimMode::VisualBlock => Mode::VisualBlock,
    };
    vim_mut(ed).mode = internal;
    vim_mut(ed).current_mode = mode;
    drop_blame_if_left_normal(ed);
}
/// `m{ch}` — public controller entry point. Validates `ch` (must be
/// alphanumeric to match vim's mark-name rules) and records the current
/// cursor position under that name. Promoted to the public surface in 0.6.7
/// so the hjkl-vim `PendingState::SetMark` reducer can dispatch
/// `EngineCmd::SetMark` without re-entering the engine FSM.
/// `handle_set_mark` delegates here to avoid logic duplication.
pub fn set_mark_at_cursor<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    ch: char,
) {
    if ch.is_ascii_lowercase() {
        let pos = ed.cursor();
        ed.set_mark(ch, pos);
    } else if ch.is_ascii_uppercase() {
        let pos = ed.cursor();
        let bid = ed.current_buffer_id();
        ed.set_global_mark(ch, bid, pos);
        tracing::debug!(
            mark = ch as u32,
            buffer_id = bid,
            row = pos.0,
            col = pos.1,
            "global mark set"
        );
    }
    // Invalid chars silently no-op (mirrors handle_set_mark behaviour).
}
/// `'<ch>` / `` `<ch> `` — public controller entry point for lowercase and
/// special marks. Validates `ch` against the set of legal mark names
/// (lowercase, special: `'`/`` ` ``/`.`/`[`/`]`/`<`/`>`), resolves the
/// target position, and jumps the cursor. `linewise = true` → row only, col
/// snaps to first non-blank; `linewise = false` → exact (row, col).
///
/// Uppercase marks are handled by [`try_goto_mark`] which can return a
/// `MarkJump::CrossBuffer` for cross-buffer jumps.
pub fn goto_mark<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    ch: char,
    linewise: bool,
) {
    if let Some(pos) = mark_pos(ed, ch) {
        jump_to_mark(ed, pos, linewise);
    }
}
/// Where lowercase or special mark `ch` points, or `None` when it is unset or
/// `ch` names no such mark.
pub fn mark_pos<H: hjkl_engine::types::Host>(
    ed: &Editor<hjkl_buffer::View, H>,
    ch: char,
) -> Option<(usize, usize)> {
    match ch {
        'a'..='z' | '[' | ']' | '<' | '>' => ed.mark(ch),
        '\'' | '`' => ed.jump_back_list().last().copied(),
        '.' => ed.last_edit_pos(),
        _ => None,
    }
}
/// Where uppercase mark `ch` points when it is set in THIS buffer.
pub fn same_buffer_global_mark_pos<H: hjkl_engine::types::Host>(
    ed: &Editor<hjkl_buffer::View, H>,
    ch: char,
) -> Option<(usize, usize)> {
    ed.global_mark(ch)
        .filter(|(bid, _, _)| *bid == ed.current_buffer_id())
        .map(|(_, row, col)| (row, col))
}
/// Move the cursor to a mark at `pos`: its row's first non-blank when
/// `linewise`, else the position itself (clamped to the buffer).
fn jump_to_mark<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    pos: (usize, usize),
    linewise: bool,
) {
    let pre = ed.cursor();
    let (r, c_clamped) = clamp_pos(ed, pos);
    if linewise {
        buf_set_cursor_rc(ed.buffer_mut(), r, 0);
        move_first_non_whitespace(ed);
    } else {
        buf_set_cursor_rc(ed.buffer_mut(), r, c_clamped);
    }
    if ed.cursor() != pre {
        ed.push_jump(pre);
        // `'foldopen'` `mark`: only a jump that moved opens the fold.
        foldopen_cursor(ed);
    }
    remember_cursor_column(ed);
}
/// Unified mark-jump entry point that returns a [`hjkl_engine::MarkJump`]
/// so the app layer can decide whether to switch buffers.
///
/// - Uppercase marks (`'A'`–`'Z'`) look in `global_marks`. If the stored
///   `buffer_id` differs from `ed.current_buffer_id()`, returns
///   `CrossBuffer`. Same-buffer uppercase marks execute the jump normally.
/// - All other legal mark chars delegate to [`goto_mark`] and return
///   `SameBuffer`.
pub fn try_goto_mark<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    ch: char,
    linewise: bool,
) -> hjkl_engine::MarkJump {
    use hjkl_engine::MarkJump;
    match ch {
        'A'..='Z' => {
            let Some((bid, row, col)) = ed.global_mark(ch) else {
                return MarkJump::Unset;
            };
            if bid != ed.current_buffer_id() {
                tracing::debug!(
                    mark = ch as u32,
                    buffer_id = bid,
                    row,
                    col,
                    "global mark cross-buffer jump"
                );
                return MarkJump::CrossBuffer {
                    buffer_id: bid,
                    row,
                    col,
                };
            }
            jump_to_mark(ed, (row, col), linewise);
            MarkJump::SameBuffer
        }
        'a'..='z' | '\'' | '`' | '.' | '[' | ']' | '<' | '>' => {
            goto_mark(ed, ch, linewise);
            MarkJump::SameBuffer
        }
        _ => MarkJump::Unset,
    }
}
/// `true` when `op` records a `last_change` entry for dot-repeat purposes.
/// Promoted to `pub` in Phase 6.6e so `hjkl-vim::normal` can use it without
/// duplicating the logic. vim redoes every operator but a yank and the fold
/// operators (`do_pending_operator`); `!` and `gc` are left out because their
/// replay through the motion path was not verified.
pub fn op_is_change(op: Operator) -> bool {
    matches!(
        op,
        Operator::Delete
            | Operator::Change
            | Operator::Uppercase
            | Operator::Lowercase
            | Operator::ToggleCase
            | Operator::Rot13
            | Operator::Indent
            | Operator::Outdent
            | Operator::AutoIndent
            | Operator::Reflow
            | Operator::ReflowKeepCursor
    )
}
pub fn force_normal_bridge<H: hjkl_engine::types::Host>(ed: &mut Editor<hjkl_buffer::View, H>) {
    vim_mut(ed).force_normal();
    // Visual may stand on a line's NUL (`5v`, a word object that ran out of
    // words); Normal mode puts the cursor back on the last character.
    clamp_cursor_to_normal_mode(ed);
}
pub fn mouse_click_doc_bridge<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    row: usize,
    col: usize,
) {
    if vim(ed).is_visual() {
        vim_mut(ed).force_normal();
    }
    // Mouse-position click counts as a motion — break the active
    // insert-mode undo group when the toggle is on (vim parity).
    break_undo_group_in_insert(ed);

    let max_row = buf_row_count(ed.buffer()).saturating_sub(1);
    let r = row.min(max_row);
    let line_len = buf_line(ed.buffer(), r).map_or(0, |l| l.chars().count());
    let cap = if vim(ed).current_mode == hjkl_engine::VimMode::Insert {
        line_len
    } else {
        line_len.saturating_sub(1)
    };
    let c = col.min(cap);
    buf_set_cursor_rc(ed.buffer_mut(), r, c);
    remember_cursor_column(ed);
    // In Insert mode a click is a cursor move like `<Left>`.
    restart_insert_at_cursor(ed);
}
pub fn mouse_begin_drag_bridge<H: hjkl_engine::types::Host>(ed: &mut Editor<hjkl_buffer::View, H>) {
    if !vim(ed).is_visual_char() {
        enter_visual_char_bridge(ed);
    }
}
