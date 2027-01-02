//! Phase 6.6e: normal-mode FSM body relocated from `hjkl-engine::vim`.
//!
//! Dispatched by [`crate::dispatch_input`] for all non-insert,
//! non-search-prompt modes (Normal, Visual, VisualLine, VisualBlock).

mod brackets;
mod macros;
mod pending;
mod sneak;
mod visual;

use crate::vim::{
    parse_motion,
    search_selected_text,
    visual_selection_for_search,
};
use hjkl_engine::{
    FsmMode,
    Host,
    Input,
    Key,
    Motion,
    Operator,
    Pending,
    ScrollDir,
    VimMode,
};

// Re-export sneak variants for shorter usage in this module.
use hjkl_engine::Pending::{
    OpSneakFirst,
    OpSneakSecond,
    SneakFirst,
    SneakSecond,
};

use crate::VimEditorExt;

// ─── Public entry point ────────────────────────────────────────────────────

/// Drive the normal / visual / operator-pending FSM for one keystroke.
///
/// Returns `true` when the input was consumed. Every key is consumed in
/// these modes (unknown keys swallow silently to avoid TUI bubbling).
pub fn step_normal<H: Host>(
    ed: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    input: Input,
) -> bool {
    if handle_count_digit(ed, input) {
        return true;
    }

    if let Some(handled) = dispatch_pending(ed, input) {
        return handled;
    }

    // Whether the user typed an explicit count before this key (`take_count`
    // defaults to 1, erasing the distinction — capture it first).
    let had_explicit_count = ed.count() > 0;
    let count = ed.take_count();

    if input.key == Key::Esc {
        // BLAME is a Normal-only read-only view; Esc leaves it (returning
        // to a plain Normal view) as well as clearing any pending state.
        ed.exit_blame();
        ed.force_normal();
        return true;
    }

    if handle_visual_entry_and_switch(ed, input, had_explicit_count, count) {
        return true;
    }

    if handle_visual_operators(ed, input, count) {
        return true;
    }

    if handle_block_keys(ed, input, count) {
        return true;
    }

    if handle_control_keys(ed, input, count) {
        return true;
    }

    if handle_motions(ed, input, had_explicit_count, count) {
        return true;
    }

    // `.` dot-repeat: vim *replaces* the stored count with an explicit
    // `[count].` (`:h .`) — `3x` then `2.` deletes 2, not 6. Pass 0 when the
    // user typed no count so the engine reuses the change's original count.
    // Handled here (not in `handle_normal_only`) because that helper only
    // sees the count-defaulted-to-1 value and loses `had_explicit_count`.
    if ed.fsm_mode() == FsmMode::Normal
        && !input.ctrl
        && !input.alt
        && !input.shift
        && input.key == Key::Char('.')
    {
        ed.replay_last_change(if had_explicit_count { count } else { 0 });
        return true;
    }

    // Mode transitions + pure normal-mode commands (not applicable in visual).
    if ed.fsm_mode() == FsmMode::Normal && handle_normal_only(ed, &input, count) {
        return true;
    }

    if handle_prefixes(ed, input, had_explicit_count, count) {
        return true;
    }

    // Unknown key — swallow so it doesn't bubble into the TUI layer.
    true
}

// ─── Step helpers for `step_normal` ────────────────────────────────────────

fn pending_takes_literal_digit(pending: &Pending) -> bool {
    match pending {
        Pending::Replace
        | Pending::Find { .. }
        | Pending::OpFind { .. }
        | Pending::VisualTextObj { .. }
        // Pendings whose next key is a literal NAME, not a count, so a
        // digit selects e.g. `"1` (numbered register), `` `1 `` /
        // `'1` (numbered mark), `q1` (macro register) — not a count.
        | Pending::SelectRegister
        | Pending::SetMark
        | Pending::GotoMarkLine
        | Pending::GotoMarkChar
        | Pending::OpMark { .. }
        | Pending::RecordMacroTarget
        | Pending::PlayMacroTarget { .. }
        | SneakFirst { .. }
        | SneakSecond { .. }
        | OpSneakFirst { .. }
        | OpSneakSecond { .. }
        // A digit after `g` is the command (`g0`), never a count;
        // the `g` arm stashes the count, so `0` would extend it.
        | Pending::G
        | Pending::OpG { .. } => true,
        Pending::None
        | Pending::Op { .. }
        | Pending::OpTextObj { .. }
        | Pending::Z
        | Pending::SquareBracketOpen
        | Pending::SquareBracketClose
        | Pending::OpSquareBracketOpen { .. }
        | Pending::OpSquareBracketClose { .. } => false,
        #[cfg(not(hjkl_exhaustive))]
        _ => false,
    }
}

fn handle_count_digit<H: Host>(
    ed: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    input: Input,
) -> bool {
    // Consume digits first — except '0' at start of count (that's LineStart).
    if let Key::Char(d @ '0'..='9') = input.key
        && !input.ctrl
        && !input.alt
        && !pending_takes_literal_digit(&ed.pending())
        && (d != '0' || ed.count() > 0)
    {
        ed.accumulate_count_digit(d as usize - '0' as usize);
        return true;
    }
    false
}

fn dispatch_pending<H: Host>(
    ed: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    input: Input,
) -> Option<bool> {
    // Handle pending two-key sequences first.
    match ed.take_pending() {
        Pending::Replace => Some(pending::handle_replace(ed, input)),
        Pending::Find { forward, till } => {
            Some(pending::handle_find_target(ed, input, forward, till))
        }
        Pending::OpFind {
            op,
            count1,
            forward,
            till,
        } => Some(pending::handle_op_find_target(
            ed, input, op, count1, forward, till,
        )),
        Pending::OpMark { op, linewise } => {
            let Some(ch) = crate::pending::Key::from(input).name() else {
                return Some(pending::cancel_chord(ed));
            };
            ed.apply_op_mark(op, ch, linewise);
            Some(true)
        }
        Pending::G => Some(pending::handle_after_g(ed, input)),
        Pending::OpG { op, count1 } => Some(pending::handle_op_after_g(ed, input, op, count1)),
        Pending::Op { op, count1 } => Some(pending::handle_after_op(ed, input, op, count1)),
        Pending::OpTextObj { op, count1, inner } => {
            Some(pending::handle_text_object(ed, input, op, count1, inner))
        }
        Pending::VisualTextObj { inner } => Some(visual::handle_visual_text_obj(ed, input, inner)),
        Pending::Z => Some(pending::handle_after_z(ed, input)),
        Pending::SetMark => Some(pending::handle_set_mark(ed, input)),
        Pending::GotoMarkLine => Some(pending::handle_goto_mark(ed, input, true)),
        Pending::GotoMarkChar => Some(pending::handle_goto_mark(ed, input, false)),
        Pending::SelectRegister => Some(pending::handle_select_register(ed, input)),
        Pending::RecordMacroTarget => Some(macros::handle_record_macro_target(ed, input)),
        Pending::PlayMacroTarget { count } => {
            Some(macros::handle_play_macro_target(ed, input, count))
        }
        Pending::SquareBracketOpen => {
            let cnt = ed.take_count();
            Some(brackets::handle_after_square_bracket_open(ed, input, cnt))
        }
        Pending::SquareBracketClose => {
            let cnt = ed.take_count();
            Some(brackets::handle_after_square_bracket_close(ed, input, cnt))
        }
        Pending::OpSquareBracketOpen { op, count1 } => Some(
            brackets::handle_op_after_square_bracket_open(ed, input, op, count1),
        ),
        Pending::OpSquareBracketClose { op, count1 } => Some(
            brackets::handle_op_after_square_bracket_close(ed, input, op, count1),
        ),
        SneakFirst { forward, count } => Some(sneak::handle_sneak_first(ed, input, forward, count)),
        SneakSecond { c1, forward, count } => {
            Some(sneak::handle_sneak_second(ed, input, c1, forward, count))
        }
        OpSneakFirst {
            op,
            count1,
            forward,
        } => Some(sneak::handle_op_sneak_first(ed, input, op, count1, forward)),
        OpSneakSecond {
            op,
            count1,
            c1,
            forward,
        } => Some(sneak::handle_op_sneak_second(
            ed, input, op, count1, c1, forward,
        )),
        Pending::None => None,
        #[cfg(not(hjkl_exhaustive))]
        _ => None,
    }
}

fn switch_block_to_visual<H: Host>(
    ed: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    mode: VimMode,
) -> bool {
    let anchor = ed.block_anchor();
    ed.set_visual_anchor(anchor);
    ed.set_visual_line_anchor(anchor.0);
    ed.set_mode(mode);
    true
}

fn swap_visual_block_corners<H: Host>(ed: &mut hjkl_engine::Editor<hjkl_buffer::View, H>) {
    // vim's `v_swap_corners`: the anchor goes to the block's left
    // display column on its row and the cursor to the right one on
    // its own; when that leaves the cursor where it was, the other
    // way round.
    let cur = ed.cursor();
    let anchor = ed.block_anchor();
    let tabstop = ed.settings().tabstop;
    let line = |row| hjkl_engine::buf_helpers::buf_line(ed.buffer(), row).unwrap_or_default();
    let (cur_line, anchor_line) = (line(cur.0), line(anchor.0));
    // A character's first and last display columns.
    let span = |line: &str, col: usize| {
        let start = hjkl_buffer::char_col_to_visual_col(line, col, tabstop);
        let width = line
            .chars()
            .nth(col)
            .map_or(1, |ch| crate::vim::block_cell_width(ch, start, tabstop));
        (start, start + width.max(1) - 1)
    };
    let (cur_start, cur_end) = span(&cur_line, cur.1);
    let (anchor_start, anchor_end) = span(&anchor_line, anchor.1);
    let (left, right) = (cur_start.min(anchor_start), cur_end.max(anchor_end));
    // vim's `coladvance`: the character covering the column, or the
    // line's last one past its end.
    let landing = |line: &str, vcol| {
        hjkl_buffer::visual_col_to_char_col(line, vcol, tabstop)
            .min(line.chars().count().saturating_sub(1))
    };
    let (mut new_anchor, mut new_cur) = (landing(&anchor_line, left), landing(&cur_line, right));
    if new_cur == cur.1 {
        (new_anchor, new_cur) = (landing(&anchor_line, right), landing(&cur_line, left));
    }
    ed.set_block_anchor((anchor.0, new_anchor));
    ed.set_block_vcol(new_cur);
    ed.jump_cursor(cur.0, new_cur);
}

fn handle_visual_entry_and_switch<H: Host>(
    ed: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    input: Input,
    had_explicit_count: bool,
    count: usize,
) -> bool {
    match input.key {
        Key::Char('v') if !input.ctrl => match ed.fsm_mode() {
            FsmMode::Normal => {
                ed.set_visual_anchor(ed.cursor());
                ed.set_mode(VimMode::Visual);
                // B5: `[count]v` extends the initial selection to `count`
                // chars from the anchor — verified against real nvim: the
                // selection stays within the CURRENT LINE, clamped at
                // one-past-the-last-char (absorbing the trailing newline into
                // an operator's range, same as `v$`) once `count` reaches or
                // exceeds the remaining line length; it never wraps onto the
                // next line's real characters no matter how large `count` is
                // (`3v` through `8v` on a 2-char line all select identically).
                if had_explicit_count && count > 1 {
                    let (row, col) = ed.cursor();
                    let line_chars = hjkl_engine::buf_helpers::buf_line_chars(ed.buffer(), row);
                    let target_col = (col + count - 1).min(line_chars);
                    ed.jump_cursor(row, target_col);
                }
                true
            }
            // Switching between the Visual modes keeps the selection's start,
            // as vim's single `VIsual` position does.
            FsmMode::VisualLine => {
                ed.set_mode(VimMode::Visual);
                true
            }
            FsmMode::VisualBlock => switch_block_to_visual(ed, VimMode::Visual),
            FsmMode::Visual | FsmMode::Insert => false,
        },
        Key::Char('V') if !input.ctrl => match ed.fsm_mode() {
            FsmMode::Normal => {
                let (row, _) = ed.cursor();
                ed.set_visual_anchor(ed.cursor());
                ed.set_visual_line_anchor(row);
                ed.set_mode(VimMode::VisualLine);
                // B5: `[count]V` extends the initial selection to `count`
                // lines from the anchor, clamped to the buffer's LAST CONTENT
                // row — `buf_row_count` counts ropey's phantom trailing row
                // (the empty remainder after a buffer's own trailing `\n`), so
                // clamping to `total - 1` directly would land the cursor one
                // row past the real content (`:h phantom row`-style bug, same
                // class as H2's linewise-delete clamp).
                if had_explicit_count && count > 1 {
                    let target_row = (row + count - 1).min(crate::vim::last_content_row(ed));
                    ed.jump_cursor(target_row, 0);
                }
                true
            }
            FsmMode::Visual => {
                ed.set_visual_line_anchor(ed.visual_anchor().0);
                ed.set_mode(VimMode::VisualLine);
                true
            }
            FsmMode::VisualBlock => switch_block_to_visual(ed, VimMode::VisualLine),
            FsmMode::VisualLine | FsmMode::Insert => false,
        },
        Key::Char('v') if input.ctrl => match ed.fsm_mode() {
            FsmMode::Visual | FsmMode::VisualLine => {
                let cur = ed.cursor();
                ed.set_block_anchor(ed.visual_anchor());
                ed.set_block_vcol(cur.1);
                ed.set_block_to_eol(false);
                ed.set_mode(VimMode::VisualBlock);
                true
            }
            FsmMode::Normal => {
                let cur = ed.cursor();
                ed.set_block_anchor(cur);
                ed.set_block_vcol(cur.1);
                ed.set_block_to_eol(false);
                ed.set_mode(VimMode::VisualBlock);
                true
            }
            FsmMode::VisualBlock => {
                // Second Ctrl-v exits block mode back to Normal.
                ed.set_mode(VimMode::Normal);
                true
            }
            FsmMode::Insert => false,
        },
        // `O` in a block — the other end of the same rows (`:h v_b_O`): the
        // cursor and anchor trade columns and keep their rows.
        Key::Char('O') if !input.ctrl && ed.fsm_mode() == FsmMode::VisualBlock => {
            swap_visual_block_corners(ed);
            true
        }
        // `o` in visual modes — swap anchor and cursor so the user
        // can extend the other end of the selection. Outside a block `O`
        // does the same (`:h v_O`).
        Key::Char('o' | 'O') if !input.ctrl => match ed.fsm_mode() {
            FsmMode::Visual => {
                let cur = ed.cursor();
                let anchor = ed.visual_anchor();
                ed.set_visual_anchor(cur);
                ed.jump_cursor(anchor.0, anchor.1);
                true
            }
            FsmMode::VisualLine => {
                let cur = ed.cursor();
                let anchor = ed.visual_anchor();
                ed.set_visual_anchor(cur);
                ed.set_visual_line_anchor(cur.0);
                ed.jump_cursor(anchor.0, anchor.1);
                true
            }
            FsmMode::VisualBlock if input.key == Key::Char('o') => {
                let cur = ed.cursor();
                let anchor = ed.block_anchor();
                ed.set_block_anchor(cur);
                ed.set_block_vcol(anchor.1);
                ed.jump_cursor(anchor.0, anchor.1);
                true
            }
            FsmMode::VisualBlock | FsmMode::Normal | FsmMode::Insert => false,
        },
        _ => false,
    }
}

fn handle_visual_operators<H: Host>(
    ed: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    input: Input,
    count: usize,
) -> bool {
    if !ed.is_visual() {
        return false;
    }

    // Visual mode: `/` / `?` search, the match extending the selection.
    if !input.ctrl && matches!(input.key, Key::Char('/') | Key::Char('?')) {
        ed.enter_search(input.key == Key::Char('/'));
        return true;
    }

    // Visual mode: `p` / `P` replace the selection with the register.
    if !input.ctrl && matches!(input.key, Key::Char('p') | Key::Char('P')) {
        ed.visual_paste(matches!(input.key, Key::Char('P')));
        return true;
    }

    // Visual mode: `J` joins the selected lines (with a space).
    if !input.ctrl && input.key == Key::Char('J') {
        ed.visual_join(true);
        return true;
    }

    // Visual mode: operators act on the current selection. The leading count
    // (drained into `count` above) multiplies indent levels (`2>` = two
    // shiftwidths); other visual operators ignore it.
    if let Some(op) = visual::visual_operator(&input) {
        ed.apply_visual_operator(op, count.max(1));
        return true;
    }

    let is_char_or_line_visual = match ed.fsm_mode() {
        FsmMode::Visual | FsmMode::VisualLine => true,
        FsmMode::Normal | FsmMode::Insert | FsmMode::VisualBlock => false,
    };
    if !is_char_or_line_visual || input.ctrl {
        return false;
    }

    // B2: charwise (`v`) / linewise (`V`) Visual mode `r<ch>` — replace
    // every character in the selection with `ch`. `visual_operator()`
    // deliberately has no `r` arm (it isn't an operator: it takes its own
    // pending char, like normal-mode `r`), so without this arm bare `r`
    // fell through every branch to the unknown-key no-op — leaving Visual
    // mode active — and the NEXT key got redispatched as a fresh visual
    // command (e.g. `vllrx` silently swallowed `r`, then `x` deleted the
    // still-active selection: real data loss, not a replace).
    if input.key == Key::Char('r') {
        ed.set_pending(Pending::Replace);
        return true;
    }

    // Charwise / linewise Visual `X` `D` (delete), `C` `S` `R` (change) and
    // `Y` (yank) act on the selected lines WHOLE, like `Vd` / `Vc` / `Vy`
    // (`:h v_X`, `v_D`, `v_C`, `v_S`, `v_R`, `v_Y`) — verified against nvim
    // 0.12.5. A charwise selection becomes the linewise one over its rows.
    let op = match input.key {
        Key::Char('X' | 'D') => Some(Operator::Delete),
        Key::Char('C' | 'S' | 'R') => Some(Operator::Change),
        Key::Char('Y') => Some(Operator::Yank),
        _ => None,
    };
    if let Some(op) = op {
        if ed.fsm_mode() == FsmMode::Visual {
            let anchor_row = ed.visual_anchor().0;
            ed.set_visual_line_anchor(anchor_row);
            ed.set_mode(VimMode::VisualLine);
        }
        ed.apply_visual_operator(op, 1);
        return true;
    }

    false
}

fn handle_block_keys<H: Host>(
    ed: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    input: Input,
    count: usize,
) -> bool {
    // VisualBlock: extra commands beyond the standard y/d/c/x — `r`
    // replaces the block with a single char, `I` / `A` enter insert
    // mode at the block's left / right edge and repeat on every row.
    if ed.fsm_mode() != FsmMode::VisualBlock || input.ctrl {
        return false;
    }

    match input.key {
        Key::Char('r') => {
            ed.set_pending(Pending::Replace);
            true
        }
        Key::Char('I') => {
            let (top, mut bot, cols) = crate::vim::block_rect(ed);
            let left = crate::vim::block_start_col(ed, top, cols);
            // When the block's left edge cuts a tab on the top row, vim's
            // `op_insert` types before the tab and, finding nothing typed
            // at the block's own column, copies it to no other row.
            let top_line = ed.line(top).unwrap_or_default();
            if crate::vim::block_row(&top_line, cols, ed.settings().tabstop, false).startspaces > 0
            {
                bot = top;
            }
            // `[count]I` repeats the typed text `count` times on every
            // row (`:h v_b_I` + count) — verified against nvim v0.12.4:
            // `<C-v>jj2Ix` → "xx" on each row.
            ed.visual_block_insert_at_left(top, bot, left, count.max(1));
            true
        }
        Key::Char('A') => {
            // vim `v_b_A`: append one past the block's right column on
            // EVERY row, padding short rows to reach it first (`:h
            // v_b_A`). The old `.min(line_char_count(top))` clamp here
            // capped the column by the TOP row's length alone, so on
            // longer rows the typed text landed inside the block
            // instead of past its right edge — `visual_block_append_
            // at_right` now does the per-row padding itself.
            //
            // Ragged (`$` was pressed — `:h v_b_$`): append at EACH
            // row's own EOL instead, so the top row's insertion column
            // is that row's own current length rather than a fixed
            // `right + 1`.
            // The block is display columns: the top row's character
            // just past its right edge, or past the row's end by however
            // many cells the row is short of it (padded on entry).
            let (top, bot, cols) = crate::vim::block_rect(ed);
            let left = crate::vim::block_start_col(ed, top, cols);
            let col = if ed.block_to_eol() {
                ed.line_char_count(top)
            } else {
                let line = ed.line(top).unwrap_or_default();
                match crate::vim::char_at_vcol(&line, cols.right + 1, ed.settings().tabstop) {
                    Ok(c) => c,
                    Err(short) => ed.line_char_count(top) + short,
                }
            };
            // `[count]A` repeats the typed text `count` times on every
            // row (`:h v_b_A` + count) — verified against nvim v0.12.4:
            // `<C-v>jj2A!` → "!!" on each row.
            ed.visual_block_append_at_right(top, bot, col, left, count.max(1));
            true
        }
        // Uppercase block operators beyond the standard set (verified
        // against nvim v0.12.4):
        //   `D` — delete from the block's left column to EOL on every row.
        //   `C` — change from the block's left column to EOL on every row.
        //   `X` — delete the rectangle (identical to block `d`).
        //   `Y` — yank the rectangle (identical to block `y`).
        // `D`/`C` force the ragged (`$`-style) right edge so the operation
        // always extends to each row's own end of line.
        Key::Char('D') => {
            ed.set_block_to_eol(true);
            ed.apply_visual_operator(Operator::Delete, 1);
            true
        }
        Key::Char('C') => {
            ed.set_block_to_eol(true);
            ed.apply_visual_operator(Operator::Change, 1);
            true
        }
        Key::Char('X') => {
            ed.apply_visual_operator(Operator::Delete, 1);
            true
        }
        Key::Char('Y') => {
            ed.apply_visual_operator(Operator::Yank, 1);
            true
        }
        // `S` / `R` change the block's WHOLE rows linewise (like `Vc`) —
        // verified against nvim v0.12.4: `<C-v>jSxx<Esc>` replaces both
        // selected lines with "xx". Reuse the VisualLine change path.
        Key::Char('S') | Key::Char('R') => {
            let (top, bot, _left, _right) = ed.visual_block_bounds();
            ed.set_visual_line_anchor(top);
            ed.jump_cursor(bot, 0);
            ed.set_mode(VimMode::VisualLine);
            ed.apply_visual_operator(Operator::Change, 1);
            true
        }
        _ => false,
    }
}

fn handle_control_keys<H: Host>(
    ed: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    input: Input,
    count: usize,
) -> bool {
    // Ctrl-prefixed scrolling + misc. Vim semantics: Ctrl-d / Ctrl-u
    // move the cursor by half a window, Ctrl-f / Ctrl-b by a full
    // window. Viewport follows the cursor. Cursor lands on the first
    // non-blank of the target row (matches vim).
    if input.ctrl
        && let Key::Char(c) = input.key
    {
        match c {
            'd' => {
                ed.scroll_half_page(ScrollDir::Down, count);
                return true;
            }
            'u' => {
                ed.scroll_half_page(ScrollDir::Up, count);
                return true;
            }
            'f' => {
                ed.scroll_full_page(ScrollDir::Down, count);
                return true;
            }
            'b' => {
                ed.scroll_full_page(ScrollDir::Up, count);
                return true;
            }
            'e' if ed.fsm_mode() == FsmMode::Normal => {
                ed.scroll_line(ScrollDir::Down, count);
                return true;
            }
            'y' if ed.fsm_mode() == FsmMode::Normal => {
                ed.scroll_line(ScrollDir::Up, count);
                return true;
            }
            'r' => {
                // `<C-r>` is branch-local (follows last_child), unlike `g+`.
                ed.redo_by_steps(count.max(1));
                return true;
            }
            'a' if ed.fsm_mode() == FsmMode::Normal => {
                ed.adjust_number(count.max(1) as i64);
                return true;
            }
            // Visual `<C-a>` — add the same amount to each selected line's
            // first number (uniform). `g<C-a>` (sequential) takes the g path.
            'a' if ed.is_visual() => {
                ed.adjust_number_visual(count.max(1) as i64, false);
                return true;
            }
            'x' if ed.is_visual() => {
                ed.adjust_number_visual(-(count.max(1) as i64), false);
                return true;
            }
            'x' if ed.fsm_mode() == FsmMode::Normal => {
                ed.adjust_number(-(count.max(1) as i64));
                return true;
            }
            'o' if ed.fsm_mode() == FsmMode::Normal => {
                ed.jump_back(count);
                return true;
            }
            'i' if ed.fsm_mode() == FsmMode::Normal => {
                ed.jump_forward(count);
                return true;
            }
            _ => {}
        }
    }

    // `Tab` in normal mode is also `Ctrl-i` — vim aliases them.
    if !input.ctrl && input.key == Key::Tab && ed.fsm_mode() == FsmMode::Normal {
        ed.jump_forward(count);
        return true;
    }

    false
}

fn handle_motions<H: Host>(
    ed: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    input: Input,
    had_explicit_count: bool,
    count: usize,
) -> bool {
    // `[count]%` — go to the line at `count` percent of the file. With no
    // count, `%` is the match-pair motion (handled by `parse_motion` below).
    if !input.ctrl && input.key == Key::Char('%') && had_explicit_count {
        ed.goto_percent(count);
        return true;
    }

    // Visual `*` / `#` search the selected text rather than dispatching the
    // normal-mode word-under-cursor motion.
    if ed.is_visual()
        && !input.ctrl
        && !input.alt
        && let Key::Char(ch @ ('*' | '#')) = input.key
    {
        let head = ed.cursor();
        let (start, selected) = visual_selection_for_search(ed);
        ed.jump_cursor(start.0, start.1);
        if !search_selected_text(ed, &selected, ch == '*', count) {
            ed.jump_cursor(head.0, head.1);
        }
        ed.set_mode(VimMode::Normal);
        return true;
    }

    // Motion-only commands.
    if let Some(motion) = parse_motion(&input) {
        ed.execute_motion(motion.clone(), count);
        // Block mode: maintain the virtual column across j/k clamps.
        if ed.fsm_mode() == FsmMode::VisualBlock {
            ed.update_block_vcol(&motion);
        }
        if let Motion::Find { ch, forward, till } = motion {
            ed.set_last_find(Some((ch, forward, till)));
        }
        return true;
    }

    false
}

fn handle_prefixes<H: Host>(
    ed: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    input: Input,
    had_explicit_count: bool,
    count: usize,
) -> bool {
    if input.ctrl {
        return false;
    }

    let is_visual = match ed.fsm_mode() {
        FsmMode::Visual | FsmMode::VisualLine | FsmMode::VisualBlock => true,
        FsmMode::Normal | FsmMode::Insert => false,
    };
    let is_normal_or_visual = match ed.fsm_mode() {
        FsmMode::Normal | FsmMode::Visual | FsmMode::VisualLine | FsmMode::VisualBlock => true,
        FsmMode::Insert => false,
    };

    // Visual mode: `i` / `a` start a text-object extension.
    if is_visual && matches!(input.key, Key::Char('i') | Key::Char('a')) {
        let inner = matches!(input.key, Key::Char('i'));
        if had_explicit_count {
            ed.set_count(count);
        }
        ed.set_pending(Pending::VisualTextObj { inner });
        return true;
    }

    // Operator triggers in normal mode.
    if ed.fsm_mode() == FsmMode::Normal
        && let Key::Char(op_ch) = input.key
        && let Some(op) = char_to_operator(op_ch)
    {
        ed.set_pending(Pending::Op { op, count1: count });
        return true;
    }

    // `f`/`F`/`t`/`T` entry — in the Visual modes too, where the find moves
    // the selection's end (`vfdy` yanks through the `d`).
    if is_normal_or_visual && let Some((forward, till)) = find_entry(&input) {
        ed.set_count(count);
        ed.set_pending(Pending::Find { forward, till });
        return true;
    }

    // `g` prefix. Available in Normal and the Visual modes (visual `gu`/`gU`/
    // `g~`, `gq`/`gw`, `g<C-a>`/`g<C-x>`, and the `gg`/`ge` extend motions).
    if is_normal_or_visual && input.key == Key::Char('g') {
        ed.set_count(count);
        ed.set_pending(Pending::G);
        return true;
    }

    // `z` prefix (zz / zt / zb / zh / zl / zH / zL — cursor-relative
    // viewport scrolls). B13: re-arm the count the digit-accumulation
    // above already consumed via `take_count()` (line ~126) so
    // `handle_after_z`'s own `take_count()` sees `[count]` instead of the
    // default 1 — mirrors the sibling `g` prefix handler just above.
    if is_normal_or_visual && input.key == Key::Char('z') {
        ed.set_count(count);
        ed.set_pending(Pending::Z);
        return true;
    }

    // `[` prefix (section motions `[[` / `[]`). Available in Normal and Visual modes.
    if is_normal_or_visual && input.key == Key::Char('[') {
        ed.set_count(count);
        ed.set_pending(Pending::SquareBracketOpen);
        return true;
    }

    // `]` prefix (section motions `]]` / `][`). Available in Normal and Visual modes.
    if is_normal_or_visual && input.key == Key::Char(']') {
        ed.set_count(count);
        ed.set_pending(Pending::SquareBracketClose);
        return true;
    }

    // Mark set / jump entries. `m` arms the set-mark pending state;
    // `'` and `` ` `` arm the goto states (linewise vs charwise). The
    // mark letter is consumed on the next keystroke.
    // In visual modes, `` ` `` also arms GotoMarkChar so the cursor can
    // extend the selection to a mark position (e.g. `` `[v`] `` idiom).
    if is_normal_or_visual && input.key == Key::Char('`') {
        ed.set_pending(Pending::GotoMarkChar);
        return true;
    }

    // `"x` picks the register the next operator writes or reads. Vim takes it
    // in visual mode too, right before the operator (`vll"ad`), so this arm
    // covers the visual modes the same way the `` ` `` one above does. When it
    // was Normal-only the `"` fell through unconsumed, `a` armed the
    // around-text-object chord, and the operator key was eaten as that
    // chord's target — the whole sequence did nothing and the selection
    // stayed up.
    if is_normal_or_visual && input.key == Key::Char('"') {
        // A count typed before the register belongs to the command after it
        // (`2"ap` pastes twice), times any count typed after it.
        if had_explicit_count {
            ed.set_count(count);
            crate::vim_state::vim_mut(ed).register_count = count;
        }
        ed.set_pending(Pending::SelectRegister);
        return true;
    }

    if ed.fsm_mode() == FsmMode::Normal {
        match input.key {
            Key::Char('m') => {
                ed.set_pending(Pending::SetMark);
                return true;
            }
            Key::Char('\'') => {
                ed.set_pending(Pending::GotoMarkLine);
                return true;
            }
            Key::Char('`') => {
                // Already handled above for all visual modes + normal.
                ed.set_pending(Pending::GotoMarkChar);
                return true;
            }
            Key::Char('@') => {
                // Open the macro-play chord. Next char names the
                // register; `@@` re-plays the last-played macro.
                // Stash any count so the chord can multiply replays.
                ed.set_pending(Pending::PlayMacroTarget { count });
                return true;
            }
            Key::Char('q') if ed.recording_macro().is_none() => {
                // Open the macro-record chord. The bare-q stop is
                // handled at the top of `step` so it's not consumed
                // as another open. Recording-in-progress falls through
                // here and is treated as a no-op (matches vim).
                ed.set_pending(Pending::RecordMacroTarget);
                return true;
            }
            _ => {}
        }
    }

    false
}

// ─── Phase 6.6a thin dispatcher ───────────────────────────────────────────

/// Normal-only commands (not motion, not operator, not applicable in visual).
fn handle_normal_only<H: Host>(
    ed: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    input: &Input,
    count: usize,
) -> bool {
    if input.ctrl {
        return false;
    }
    match input.key {
        Key::Char('i') => {
            ed.enter_insert_i(count);
            true
        }
        Key::Char('I') => {
            ed.enter_insert_shift_i(count);
            true
        }
        Key::Char('a') => {
            ed.enter_insert_a(count);
            true
        }
        Key::Char('A') => {
            ed.enter_insert_shift_a(count);
            true
        }
        Key::Char('R') => {
            ed.enter_replace_mode(count);
            true
        }
        Key::Char('o') => {
            ed.open_line_below(count);
            true
        }
        Key::Char('O') => {
            ed.open_line_above(count);
            true
        }
        Key::Char('x') => {
            ed.delete_char_forward(count);
            true
        }
        Key::Char('X') => {
            ed.delete_char_backward(count);
            true
        }
        Key::Char('~') => {
            ed.toggle_case_at_cursor(count);
            true
        }
        Key::Char('J') => {
            ed.join_line(count);
            true
        }
        Key::Char('D') => {
            ed.delete_to_eol(count);
            true
        }
        Key::Char('Y') => {
            ed.yank_to_eol(count);
            true
        }
        Key::Char('C') => {
            ed.change_to_eol(count);
            true
        }
        Key::Char('s') => {
            if ed.settings().motion_sneak {
                // vim-sneak: `s` enters SneakFirst (forward). The count is
                // threaded through the pending payload only — stashing it in
                // the editor accumulator too would leak it into the command
                // that follows the sneak (nothing on this path takes it back).
                ed.set_pending(SneakFirst {
                    forward: true,
                    count,
                });
            } else {
                ed.substitute_char(count);
            }
            true
        }
        Key::Char('S') => {
            if ed.settings().motion_sneak {
                // vim-sneak: `S` enters SneakFirst (backward). Count threads
                // through the pending payload only (see `s` above).
                ed.set_pending(SneakFirst {
                    forward: false,
                    count,
                });
            } else {
                ed.substitute_line(count);
            }
            true
        }
        Key::Char('p') => {
            ed.paste_after(count);
            true
        }
        Key::Char('P') => {
            ed.paste_before(count);
            true
        }
        Key::Char('&') => {
            // `&` — repeat last `:s` on the current line (no flags).
            ed.ampersand_repeat();
            true
        }
        Key::Char('u') => {
            // `u` is branch-local (walks to the parent state), unlike `g-`
            // which walks the whole tree by change number.
            ed.undo_by_steps(count.max(1));
            true
        }
        Key::Char('U') => {
            // `U` — restore the last-changed line (`:h U`). Vim ignores
            // any count. `undo_line` handles the "nothing to restore"
            // no-op and the undo/toggle semantics itself.
            ed.undo_line();
            true
        }
        Key::Char('r') => {
            ed.set_count(count);
            ed.set_pending(Pending::Replace);
            true
        }
        Key::Char('/') => {
            ed.enter_search(true);
            true
        }
        Key::Char('?') => {
            ed.enter_search(false);
            true
        }
        _ => false,
    }
}

// ─── Pure utility helpers (no Editor mutation) ─────────────────────────────

fn char_to_operator(c: char) -> Option<Operator> {
    match c {
        'd' => Some(Operator::Delete),
        'c' => Some(Operator::Change),
        'y' => Some(Operator::Yank),
        '>' => Some(Operator::Indent),
        '<' => Some(Operator::Outdent),
        '=' => Some(Operator::AutoIndent),
        _ => None,
    }
}

fn find_entry(input: &Input) -> Option<(bool, bool)> {
    if input.ctrl {
        return None;
    }
    match input.key {
        Key::Char('f') => Some((true, false)),
        Key::Char('F') => Some((false, false)),
        Key::Char('t') => Some((true, true)),
        Key::Char('T') => Some((false, true)),
        _ => None,
    }
}
