//! Visual-mode helpers for normal/visual dispatch.

use super::pending::cancel_chord;
use crate::VimEditorExt;
use hjkl_engine::{
    Host,
    Input,
    Key,
    Operator,
};

pub(super) fn handle_visual_text_obj<H: Host>(
    ed: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    input: Input,
    inner: bool,
) -> bool {
    let count = ed.take_count();
    let Some(ch) = crate::pending::Key::from(input).name() else {
        return cancel_chord(ed);
    };
    ed.visual_text_obj_extend_counted(ch, inner, count);
    true
}

pub(super) fn visual_operator(input: &Input) -> Option<Operator> {
    if input.ctrl {
        return None;
    }
    match input.key {
        Key::Char('y') => Some(Operator::Yank),
        Key::Char('d') | Key::Char('x') => Some(Operator::Delete),
        Key::Char('c') | Key::Char('s') => Some(Operator::Change),
        // Case operators — shift forms apply to the active selection.
        Key::Char('U') => Some(Operator::Uppercase),
        Key::Char('u') => Some(Operator::Lowercase),
        Key::Char('~') => Some(Operator::ToggleCase),
        // Indent operators on selection.
        Key::Char('>') => Some(Operator::Indent),
        Key::Char('<') => Some(Operator::Outdent),
        // Auto-indent selection.
        Key::Char('=') => Some(Operator::AutoIndent),
        _ => None,
    }
}
