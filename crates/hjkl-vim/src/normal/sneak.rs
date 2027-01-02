//! Two-character sneak chord handlers.

use super::pending::cancel_chord;
use crate::VimEditorExt;
use crate::pending::Key;
use hjkl_engine::{
    Host,
    Input,
    Operator,
};

// ─── Sneak chord handlers ──────────────────────────────────────────────────

/// Handle the first char of a bare sneak (no operator).
/// Transitions to `SneakSecond` so the second char can be captured.
///
/// State machine: `SneakFirst` → char1 → `SneakSecond { c1 }`
///                `SneakSecond` → char2 → `apply_sneak(c1, c2)`
///                Either state + Esc/non-char → cancel.
pub(super) fn handle_sneak_first<H: Host>(
    ed: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    input: Input,
    forward: bool,
    count: usize,
) -> bool {
    let Some(c1) = Key::from(input).name() else {
        return cancel_chord(ed);
    };
    // Store char1, wait for char2 via SneakSecond.
    ed.set_pending(hjkl_engine::Pending::SneakSecond { c1, forward, count });
    true
}

/// Handle the second char of a bare sneak: we have char1, this is char2.
/// Execute the jump.
pub(super) fn handle_sneak_second<H: Host>(
    ed: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    input: Input,
    c1: char,
    forward: bool,
    count: usize,
) -> bool {
    let Some(c2) = Key::from(input).name() else {
        return cancel_chord(ed);
    };
    ed.sneak(c1, c2, forward, count.max(1));
    true
}

/// Handle the first char of an op+sneak (`dsXY` — this is `X`).
pub(super) fn handle_op_sneak_first<H: Host>(
    ed: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    input: Input,
    op: Operator,
    count1: usize,
    forward: bool,
) -> bool {
    let Some(c1) = Key::from(input).name() else {
        return cancel_chord(ed);
    };
    ed.set_pending(hjkl_engine::Pending::OpSneakSecond {
        op,
        count1,
        c1,
        forward,
    });
    true
}

/// Handle the second char of an op+sneak (`dsXY` — this is `Y`).
pub(super) fn handle_op_sneak_second<H: Host>(
    ed: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    input: Input,
    op: Operator,
    count1: usize,
    c1: char,
    forward: bool,
) -> bool {
    // Consume the inner count first so a cancelled chord doesn't leak it.
    let count2 = ed.take_count();
    let Some(c2) = Key::from(input).name() else {
        return cancel_chord(ed);
    };
    let total = count1.max(1).saturating_mul(count2.max(1));
    ed.apply_op_sneak(op, c1, c2, forward, total);
    true
}
