//! Swap-file (`:preserve`, `:recover`) built-in ex commands.

use crate::{
    effect::ExEffect,
    range::LineRange,
};
use hjkl_engine::Host;

/// `:preserve` — force-write the swap file for the active buffer immediately.
///
/// The engine side is a pure pass-through; the host (TUI app) handles the
/// actual write when it receives `ExEffect::Preserve`. Issue #185.
pub(super) fn preserve_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    _args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(ExEffect::Preserve)
}

/// `:recover [file]` — explicit swap-file recovery (issue #185).
///
/// No arg → recover the current buffer's swap (force recovery prompt even if
/// the swap appears stale).  With a path arg → open/switch to that file then
/// force recovery on it.  The host (TUI app) handles the logic when it
/// receives `ExEffect::Recover`.
pub(super) fn recover_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(ExEffect::Recover(args.trim().to_string()))
}
