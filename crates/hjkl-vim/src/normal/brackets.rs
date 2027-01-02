//! Square-bracket (`[` and `]`) section and unmatched-bracket chord handlers.

use super::pending::cancel_chord;
use crate::VimEditorExt;
use hjkl_engine::{
    FsmMode,
    Host,
    Input,
    Key,
    Motion,
    Operator,
};

// ─── Section-motion chord handlers ────────────────────────────────────────

/// `[[` — backward to previous `{` at col 0; `[]` — backward to `}` at col 0.
pub(super) fn handle_after_square_bracket_open<H: Host>(
    ed: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    input: Input,
    count: usize,
) -> bool {
    if input.ctrl || input.alt {
        return cancel_chord(ed);
    }
    // `[p` / `[P` — indent-adjusted paste ABOVE the current line.
    if let Key::Char('p' | 'P') = input.key {
        ed.paste_reindent(true, count.max(1));
        return true;
    }
    let motion = match input.key {
        Key::Char('[') => Motion::SectionBackward,
        Key::Char(']') => Motion::SectionEndBackward,
        // `[(` / `[{` — previous unmatched open bracket.
        Key::Char('(') => Motion::UnmatchedBracket {
            forward: false,
            open: '(',
        },
        Key::Char('{') => Motion::UnmatchedBracket {
            forward: false,
            open: '{',
        },
        _ => return cancel_chord(ed),
    };
    ed.execute_motion(motion.clone(), count);
    if ed.fsm_mode() == FsmMode::VisualBlock {
        ed.update_block_vcol(&motion);
    }
    true
}

/// `]]` — forward to next `{` at col 0; `][` — forward to `}` at col 0.
pub(super) fn handle_after_square_bracket_close<H: Host>(
    ed: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    input: Input,
    count: usize,
) -> bool {
    if input.ctrl || input.alt {
        return cancel_chord(ed);
    }
    // `]p` — indent-adjusted paste BELOW; `]P` — indent-adjusted paste ABOVE.
    match input.key {
        Key::Char('p') => {
            ed.paste_reindent(false, count.max(1));
            return true;
        }
        Key::Char('P') => {
            ed.paste_reindent(true, count.max(1));
            return true;
        }
        _ => {}
    }
    let motion = match input.key {
        Key::Char(']') => Motion::SectionForward,
        Key::Char('[') => Motion::SectionEndForward,
        // `])` / `]}` — next unmatched close bracket.
        Key::Char(')') => Motion::UnmatchedBracket {
            forward: true,
            open: '(',
        },
        Key::Char('}') => Motion::UnmatchedBracket {
            forward: true,
            open: '{',
        },
        _ => return cancel_chord(ed),
    };
    ed.execute_motion(motion.clone(), count);
    if ed.fsm_mode() == FsmMode::VisualBlock {
        ed.update_block_vcol(&motion);
    }
    true
}

/// Operator + `[[` / `[]`.
pub(super) fn handle_op_after_square_bracket_open<H: Host>(
    ed: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    input: Input,
    op: Operator,
    count1: usize,
) -> bool {
    // Consume the inner count first so an unknown second key (cancel path)
    // doesn't leak it into the next command.
    let count2 = ed.take_count();
    if input.ctrl || input.alt {
        return cancel_chord(ed);
    }
    let motion = match input.key {
        Key::Char('[') => Motion::SectionBackward,
        Key::Char(']') => Motion::SectionEndBackward,
        Key::Char('(') => Motion::UnmatchedBracket {
            forward: false,
            open: '(',
        },
        Key::Char('{') => Motion::UnmatchedBracket {
            forward: false,
            open: '{',
        },
        _ => return cancel_chord(ed),
    };
    let total = count1.max(1).saturating_mul(count2.max(1));
    ed.apply_op_with_motion_direct(op, &motion, total);
    true
}

/// Operator + `]]` / `][`.
pub(super) fn handle_op_after_square_bracket_close<H: Host>(
    ed: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    input: Input,
    op: Operator,
    count1: usize,
) -> bool {
    // Consume the inner count first (mirrors the `[`-prefix handler).
    let count2 = ed.take_count();
    if input.ctrl || input.alt {
        return cancel_chord(ed);
    }
    let motion = match input.key {
        Key::Char(']') => Motion::SectionForward,
        Key::Char('[') => Motion::SectionEndForward,
        Key::Char(')') => Motion::UnmatchedBracket {
            forward: true,
            open: '(',
        },
        Key::Char('}') => Motion::UnmatchedBracket {
            forward: true,
            open: '{',
        },
        _ => return cancel_chord(ed),
    };
    let total = count1.max(1).saturating_mul(count2.max(1));
    ed.apply_op_with_motion_direct(op, &motion, total);
    true
}
