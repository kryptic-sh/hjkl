//! Operator-pending and prefix chord handlers.

use crate::VimEditorExt;
use crate::vim::{
    op_is_change,
    parse_motion,
};
use hjkl_engine::Pending::OpSneakFirst;
use hjkl_engine::{
    FsmMode,
    Host,
    Input,
    Key,
    LastChange,
    Motion,
    Operator,
    Pending,
};

// ─── Pending chord handlers ────────────────────────────────────────────────

pub(super) fn handle_set_mark<H: Host>(
    ed: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    input: Input,
) -> bool {
    if let Key::Char(c) = input.key {
        ed.set_mark_at_cursor(c);
    }
    true
}

pub(super) fn handle_select_register<H: Host>(
    ed: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    input: Input,
) -> bool {
    if let Key::Char(c) = input.key {
        ed.set_pending_register(c);
    }
    true
}

pub(super) fn handle_goto_mark<H: Host>(
    ed: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    input: Input,
    linewise: bool,
) -> bool {
    let Key::Char(c) = input.key else {
        return true;
    };
    // CrossBuffer results are silently ignored here — the FSM has no
    // mechanism to switch buffers. The app layer handles uppercase marks
    // through chord_routing + apply_mark_jump. Lowercase/special marks
    // always resolve in the same buffer. Uppercase marks that are in the
    // same buffer (current_buffer_id matches) execute the jump normally.
    if linewise {
        let _ = ed.try_goto_mark_line(c);
    } else {
        let _ = ed.try_goto_mark_char(c);
    }
    true
}

pub(super) fn handle_after_op<H: Host>(
    ed: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    input: Input,
    op: Operator,
    count1: usize,
) -> bool {
    if handle_op_count_digit(ed, &input, op, count1) {
        return true;
    }

    // Esc cancels.
    if input.key == Key::Esc {
        ed.reset_count();
        return true;
    }

    if handle_op_double(ed, &input, op, count1) {
        return true;
    }

    if handle_op_prefixes(ed, &input, op, count1) {
        return true;
    }

    if handle_op_motion(ed, &input, op, count1) {
        return true;
    }

    // Unknown — cancel the operator.
    true
}

fn handle_op_count_digit<H: Host>(
    ed: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    input: &Input,
    op: Operator,
    count1: usize,
) -> bool {
    // Inner count after operator (e.g. d3w): accumulate in state.count.
    if let Key::Char(d @ '0'..='9') = input.key
        && !input.ctrl
        && (d != '0' || ed.count() > 0)
    {
        ed.accumulate_count_digit(d as usize - '0' as usize);
        ed.set_pending(Pending::Op { op, count1 });
        return true;
    }
    false
}

fn handle_op_double<H: Host>(
    ed: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    input: &Input,
    op: Operator,
    count1: usize,
) -> bool {
    let Key::Char(c) = input.key else {
        return false;
    };
    if input.ctrl {
        return false;
    }
    // Same-letter: dd / cc / yy / gUU / guu / g~~ / >> / <<. Fold has
    // no doubled form in vim — `zfzf` is two `zf` chords, not a line
    // op — so skip the branch entirely.
    let double_ch = match op {
        Operator::Delete => Some('d'),
        Operator::Change => Some('c'),
        Operator::Yank => Some('y'),
        Operator::Indent => Some('>'),
        Operator::Outdent => Some('<'),
        Operator::Uppercase => Some('U'),
        Operator::Lowercase => Some('u'),
        Operator::ToggleCase => Some('~'),
        Operator::Fold => None,
        // `gqq` reflows the current line — vim's doubled form for the
        // reflow operator is the second `q` after `gq`.
        Operator::Reflow => Some('q'),
        // `gww` reflows the current line keeping the cursor — second `w` after `gw`.
        Operator::ReflowKeepCursor => Some('w'),
        // `==` auto-indents the current line.
        Operator::AutoIndent => Some('='),
        // `!!` filters the current line — vim's doubled form.
        Operator::Filter => Some('!'),
        // `gcc` toggles comment on the current line — doubled 'c' after `gc`.
        Operator::Comment => Some('c'),
        // `g??` rot13s the current line — doubled '?' after `g?`.
        Operator::Rot13 => Some('?'),
    };
    if Some(c) == double_ch {
        let count2 = ed.take_count();
        let total = count1.max(1).saturating_mul(count2.max(1));
        ed.apply_op_double(op, total);
        return true;
    }
    false
}

fn handle_op_prefixes<H: Host>(
    ed: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    input: &Input,
    op: Operator,
    count1: usize,
) -> bool {
    if input.ctrl {
        return false;
    }

    // Text object: `i` or `a`.
    if let Key::Char('i') | Key::Char('a') = input.key {
        let inner = matches!(input.key, Key::Char('i'));
        ed.set_pending(Pending::OpTextObj { op, count1, inner });
        return true;
    }

    // `g` — awaiting `g` for `gg`.
    if input.key == Key::Char('g') {
        ed.set_pending(Pending::OpG { op, count1 });
        return true;
    }

    // `[` / `]` — section-motion prefix in operator-pending context (d[[ etc).
    if input.key == Key::Char('[') {
        ed.set_pending(Pending::OpSquareBracketOpen { op, count1 });
        return true;
    }
    if input.key == Key::Char(']') {
        ed.set_pending(Pending::OpSquareBracketClose { op, count1 });
        return true;
    }

    // `f`/`F`/`t`/`T` with pending target.
    if let Some((forward, till)) = super::find_entry(input) {
        ed.set_pending(Pending::OpFind {
            op,
            count1,
            forward,
            till,
        });
        return true;
    }

    // `'` / `` ` `` — operator + mark motion (`d'a`, ``y`a``). The count, if
    // any, is dropped: vim ignores it for mark motions.
    if matches!(input.key, Key::Char('\'') | Key::Char('`')) {
        ed.reset_count();
        ed.set_pending(Pending::OpMark {
            op,
            linewise: input.key == Key::Char('\''),
        });
        return true;
    }

    // `s`/`S` sneak with operator pending (e.g. `dsab`).
    if ed.settings().motion_sneak
        && let Key::Char(sc) = input.key
        && matches!(sc, 's' | 'S')
    {
        let forward = sc == 's';
        ed.set_pending(OpSneakFirst {
            op,
            count1,
            forward,
        });
        return true;
    }

    // `/` / `?` — operator + search motion (`d/pat`, `c/pat`, `y/pat`). Opens
    // the search prompt in operator-pending mode; the operator runs over the
    // range to the match on commit.
    if matches!(input.key, Key::Char('/') | Key::Char('?')) {
        let forward = input.key == Key::Char('/');
        ed.enter_search_op(forward, op, count1);
        return true;
    }

    false
}

fn handle_op_motion<H: Host>(
    ed: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    input: &Input,
    op: Operator,
    count1: usize,
) -> bool {
    // Motion.
    let count2 = ed.take_count();
    let total = count1.max(1).saturating_mul(count2.max(1));
    let Some(motion) = parse_motion(input) else {
        return false;
    };
    let motion = match motion {
        Motion::FindRepeat { reverse } => match ed.last_find() {
            Some((ch, forward, till)) => {
                // A `t`/`T` repeat skips an adjacent match under an
                // operator too (`tbd;`), as the cursor path flags it.
                crate::vim_state::vim_mut(ed).find_repeat_skip = true;
                Motion::Find {
                    ch,
                    forward: if reverse { !forward } else { forward },
                    till,
                }
            }
            None => return true,
        },
        m => crate::vim::operator::change_word_motion(
            m,
            op,
            ed.char_at_cursor().is_some_and(|c| !c.is_whitespace()),
        ),
    };
    // Peeked before the operator consumes it, so `.` can restore it
    // (`:h redo-register`).
    let register = ed.pending_register();
    ed.apply_op_with_motion_direct(op, &motion, total);
    if let Motion::Find { ch, forward, till } = &motion {
        ed.set_last_find(Some((*ch, *forward, *till)));
    }
    // Record for dot-repeat: every operator `.` redoes.
    if !ed.is_replaying() && op_is_change(op) {
        ed.set_last_change(Some(LastChange::OpMotion {
            op,
            motion,
            count: total,
            inserted: None,
            register,
        }));
    }
    true
}

pub(super) fn handle_op_after_g<H: Host>(
    ed: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    input: Input,
    op: Operator,
    count1: usize,
) -> bool {
    // Consume the inner count first so a cancelled chord (ctrl-key /
    // non-char) doesn't leak it into the next command.
    let count2 = ed.take_count();
    if input.ctrl {
        return true;
    }
    let total = count1.max(1).saturating_mul(count2.max(1));
    if let Key::Char(ch) = input.key {
        ed.apply_op_g(op, ch, total);
    }
    true
}

pub(super) fn handle_after_g<H: Host>(
    ed: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    input: Input,
) -> bool {
    let count = ed.take_count();
    // Visual-mode `g`-commands apply to the active selection rather than
    // entering operator-pending the way the Normal-mode forms do.
    if ed.is_visual() {
        if input.ctrl {
            // `g<C-a>` / `g<C-x>` — sequential increment over the selection.
            if let Key::Char(c) = input.key {
                match c {
                    'a' => ed.adjust_number_visual(count.max(1) as i64, true),
                    'x' => ed.adjust_number_visual(-(count.max(1) as i64), true),
                    _ => {}
                }
            }
            return true;
        }
        if let Key::Char(c) = input.key {
            match c {
                'u' => ed.apply_visual_operator(Operator::Lowercase, count.max(1)),
                'U' => ed.apply_visual_operator(Operator::Uppercase, count.max(1)),
                '~' => ed.apply_visual_operator(Operator::ToggleCase, count.max(1)),
                '?' => ed.apply_visual_operator(Operator::Rot13, count.max(1)),
                'q' => ed.apply_visual_operator(Operator::Reflow, count.max(1)),
                'w' => ed.apply_visual_operator(Operator::ReflowKeepCursor, count.max(1)),
                // `gJ` — join the selected lines without a space.
                'J' => ed.visual_join(false),
                // Extend-the-selection motions go through the shared body.
                'g' | 'e' | 'E' | '_' | 'j' | 'k' | 'M' | 'm' | '0' | '^' | '$' | '*' | '#' => {
                    ed.after_g(c, count)
                }
                // Other g-commands have no visual meaning here — swallow.
                _ => {}
            }
        }
        return true;
    }
    // Extract the char and delegate to the shared apply_after_g body.
    // Non-char keys (ctrl sequences etc.) are silently ignored.
    if let Key::Char(ch) = input.key {
        ed.after_g(ch, count);
    }
    true
}

pub(super) fn handle_after_z<H: Host>(
    ed: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    input: Input,
) -> bool {
    let count = ed.take_count();
    // Extract the char and delegate to the shared apply_after_z body.
    // Non-char keys (ctrl sequences etc.) are silently ignored.
    if let Key::Char(ch) = input.key {
        ed.after_z(ch, count);
    }
    true
}

pub(super) fn handle_replace<H: Host>(
    ed: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    input: Input,
) -> bool {
    // Consume the stashed count up front so a cancelled chord (Esc or any
    // non-char key) doesn't leak it into the next command.
    let count = ed.take_count();
    // `r<CR>` replaces with a line break in Normal mode. Visual `r<CR>` is
    // left out: vim puts a literal carriage return in every selected cell,
    // which the rope would read as a line break (see `docs/backlog/line-model.md`).
    let key = match input.key {
        Key::Enter if ed.fsm_mode() == FsmMode::Normal => Key::Char('\n'),
        key => key,
    };
    if let Key::Char(ch) = key {
        if ed.fsm_mode() == FsmMode::VisualBlock {
            ed.replace_block_char(ch);
            return true;
        }
        // B2: charwise / linewise Visual `r<ch>` — replace the whole
        // selection, not a single char at the cursor (that's the
        // normal-mode-only `replace_char_at` path below).
        if matches!(ed.fsm_mode(), FsmMode::Visual | FsmMode::VisualLine) {
            ed.visual_replace_char(ch);
            return true;
        }
        // `[count]r` fails, changing nothing, when fewer than `count`
        // characters remain on the line; a failed `r` is not a change for `.`.
        let (row, col) = ed.cursor();
        let fits = col + count.max(1) <= ed.line(row).map_or(0, |l| l.chars().count());
        ed.replace_char_at(ch, count.max(1));
        if fits && !ed.is_replaying() {
            ed.set_last_change(Some(LastChange::ReplaceChar {
                ch,
                count: count.max(1),
            }));
        }
    }
    true
}

pub(super) fn handle_find_target<H: Host>(
    ed: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    input: Input,
    forward: bool,
    till: bool,
) -> bool {
    // Consume the count first: a cancelled chord (Esc / non-char) must not
    // leak the stashed count into the next command.
    let count = ed.take_count();
    let Key::Char(ch) = input.key else {
        return true;
    };
    ed.find_char(ch, forward, till, count.max(1));
    true
}

pub(super) fn handle_op_find_target<H: Host>(
    ed: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    input: Input,
    op: Operator,
    count1: usize,
    forward: bool,
    till: bool,
) -> bool {
    // Consume the inner count first so a cancelled chord doesn't leak it.
    let count2 = ed.take_count();
    let Key::Char(ch) = input.key else {
        return true;
    };
    let total = count1.max(1).saturating_mul(count2.max(1));
    ed.apply_op_find(op, ch, forward, till, total);
    true
}

pub(super) fn handle_text_object<H: Host>(
    ed: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    input: Input,
    op: Operator,
    count1: usize,
    inner: bool,
) -> bool {
    // Counts multiply across the operator and the text object: both `2di{` and
    // `d2i{` target the 2nd enclosing pair. For bracket objects this selects
    // the Nth enclosing pair; non-bracket objects ignore the count (as in vim).
    // Consumed before the char check so a cancelled chord doesn't leak it.
    let count2 = ed.take_count();
    let Key::Char(ch) = input.key else {
        return true;
    };
    let total = count1.max(1).saturating_mul(count2.max(1));
    // Delegate to shared implementation; unknown chars are a no-op (return true
    // to consume the key from the FSM regardless).
    ed.apply_op_text_obj(op, ch, inner, total);
    true
}
