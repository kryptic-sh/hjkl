//! Macro record (`q`) and replay (`@`) chord handlers.

use super::pending::cancel_chord;
use crate::VimEditorExt;
use crate::pending::Key as ChordKey;
use hjkl_engine::{
    Host,
    Input,
};

pub(super) fn handle_record_macro_target<H: Host>(
    ed: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    input: Input,
) -> bool {
    if let Some(c) = ChordKey::from(input).name()
        && (c.is_ascii_alphabetic() || c.is_ascii_digit())
    {
        ed.set_recording_macro(Some(c));
        // For `qA` (capital), seed the buffer with the existing
        // lowercase recording so the new keystrokes append.
        if c.is_ascii_uppercase() {
            let lower = c.to_ascii_lowercase();
            // Seed `recording_keys` with the existing register's text
            // decoded back to inputs, so capital-register append
            // continues from where the previous recording left off.
            let text = ed
                .with_registers(|r| r.read(lower).map(|s| s.text.clone()))
                .unwrap_or_default();
            ed.set_recording_keys(hjkl_engine::decode_macro(&text));
        } else {
            ed.set_recording_keys(vec![]);
        }
    } else {
        cancel_chord(ed);
    }
    true
}

pub(super) fn handle_play_macro_target<H: Host>(
    ed: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    input: Input,
    count: usize,
) -> bool {
    let reg = match ChordKey::from(input).name() {
        Some('@') => ed.last_macro(),
        Some(c) if c.is_ascii_alphabetic() || c.is_ascii_digit() => Some(c.to_ascii_lowercase()),
        _ => return cancel_chord(ed),
    };
    let Some(reg) = reg else {
        return true;
    };
    // Read the macro text from the named register and decode back to
    // an Input stream. Empty / unset registers replay nothing.
    let text = match ed.with_registers(|r| r.read(reg).cloned()) {
        Some(slot) if !slot.text.is_empty() => slot.text,
        _ => return true,
    };
    let keys = hjkl_engine::decode_macro(&text);
    ed.set_last_macro(Some(reg));
    // Replay-recursion guard: a register whose text plays itself (e.g.
    // register `a` holding "@a") would otherwise recurse through
    // `dispatch_input` until the stack overflows. Vim bounds nested
    // replay via 'maxmapdepth'; we cap the same way and silently stop
    // at the limit.
    const MAX_REPLAY_DEPTH: usize = 100;
    thread_local! {
        static REPLAY_DEPTH: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }
    let depth = REPLAY_DEPTH.with(std::cell::Cell::get);
    if depth >= MAX_REPLAY_DEPTH {
        return true;
    }
    REPLAY_DEPTH.with(|d| d.set(depth + 1));
    let times = count.max(1);
    let was_replaying = ed.is_replaying_macro_raw();
    ed.set_replaying_macro_raw(true);
    // One undo group per `@reg` invocation (incl. `[count]@reg`): nvim reverts
    // a whole macro replay — and every repeat of it — with a single `u`. The
    // group is re-entrant, so a macro that itself plays a macro still collapses
    // to one step. Verified against nvim v0.12.4.
    {
        let _undo_group = ed.undo_group();
        for _ in 0..times {
            for k in keys.iter().copied() {
                crate::dispatch_input(ed, k);
            }
        }
    }
    ed.set_replaying_macro_raw(was_replaying);
    REPLAY_DEPTH.with(|d| d.set(depth));
    true
}
