//! Abbreviation (`:abbreviate`, `:unabbreviate`, `:abclear`, ...) built-in ex commands.

use crate::{
    effect::ExEffect,
    range::LineRange,
};
use hjkl_engine::Host;

// ---- abbreviations ---------------------------------------------------------

/// Parse abbreviation args: `{lhs} {rhs}`.
///
/// The lhs is the first whitespace-delimited token.  The rhs is everything
/// after the first run of whitespace (preserving internal spaces).  A
/// `<buffer>` arg is silently stripped.
fn parse_abbrev_args(args: &str) -> Option<(String, String)> {
    let args = args.trim();
    // Strip leading `<buffer>` modifier (unsupported; ignore it).
    let args = if let Some(rest) = args.strip_prefix("<buffer>") {
        rest.trim_start()
    } else {
        args
    };
    let mut parts = args.splitn(2, [' ', '\t']);
    let lhs = parts.next()?.trim();
    if lhs.is_empty() {
        return None;
    }
    let rhs = parts.next().unwrap_or("").trim();
    Some((lhs.to_string(), rhs.to_string()))
}

// `:abbreviate {lhs} {rhs}` — define insert + cmdline abbreviation.
pub(super) fn abbreviate_handler<H: Host>(
    editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    let Some((lhs, rhs)) = parse_abbrev_args(args) else {
        return Some(ExEffect::Ok); // no args → list (not implemented; no-op)
    };
    editor.add_abbrev(&lhs, &rhs, true, true, false);
    Some(ExEffect::Ok)
}

// `:iabbrev {lhs} {rhs}` — insert-mode only abbreviation.
pub(super) fn iabbrev_handler<H: Host>(
    editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    let Some((lhs, rhs)) = parse_abbrev_args(args) else {
        return Some(ExEffect::Ok);
    };
    editor.add_abbrev(&lhs, &rhs, true, false, false);
    Some(ExEffect::Ok)
}

// `:cabbrev {lhs} {rhs}` — cmdline-mode only abbreviation (stored, not expanded).
pub(super) fn cabbrev_handler<H: Host>(
    editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    let Some((lhs, rhs)) = parse_abbrev_args(args) else {
        return Some(ExEffect::Ok);
    };
    editor.add_abbrev(&lhs, &rhs, false, true, false);
    Some(ExEffect::Ok)
}

// `:noreabbrev {lhs} {rhs}` — non-recursive insert + cmdline abbreviation.
pub(super) fn noreabbrev_handler<H: Host>(
    editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    let Some((lhs, rhs)) = parse_abbrev_args(args) else {
        return Some(ExEffect::Ok);
    };
    editor.add_abbrev(&lhs, &rhs, true, true, true);
    Some(ExEffect::Ok)
}

// `:inoreabbrev {lhs} {rhs}` — non-recursive insert-only abbreviation.
pub(super) fn inoreabbrev_handler<H: Host>(
    editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    let Some((lhs, rhs)) = parse_abbrev_args(args) else {
        return Some(ExEffect::Ok);
    };
    editor.add_abbrev(&lhs, &rhs, true, false, true);
    Some(ExEffect::Ok)
}

// `:cnoreabbrev {lhs} {rhs}` — non-recursive cmdline-only abbreviation.
pub(super) fn cnoreabbrev_handler<H: Host>(
    editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    let Some((lhs, rhs)) = parse_abbrev_args(args) else {
        return Some(ExEffect::Ok);
    };
    editor.add_abbrev(&lhs, &rhs, false, true, true);
    Some(ExEffect::Ok)
}

// `:unabbreviate {lhs}` — remove insert + cmdline abbreviation.
pub(super) fn unabbreviate_handler<H: Host>(
    editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    let lhs = args.trim();
    if lhs.is_empty() {
        return Some(ExEffect::Ok);
    }
    editor.remove_abbrev(lhs, true, true);
    Some(ExEffect::Ok)
}

// `:iunabbrev {lhs}` — remove insert-only abbreviation.
pub(super) fn iunabbrev_handler<H: Host>(
    editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    let lhs = args.trim();
    if lhs.is_empty() {
        return Some(ExEffect::Ok);
    }
    editor.remove_abbrev(lhs, true, false);
    Some(ExEffect::Ok)
}

// `:cunabbrev {lhs}` — remove cmdline-only abbreviation.
pub(super) fn cunabbrev_handler<H: Host>(
    editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    let lhs = args.trim();
    if lhs.is_empty() {
        return Some(ExEffect::Ok);
    }
    editor.remove_abbrev(lhs, false, true);
    Some(ExEffect::Ok)
}

// `:abclear` — clear all insert + cmdline abbreviations.
pub(super) fn abclear_handler<H: Host>(
    editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    _args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    editor.clear_abbrevs(true, true);
    Some(ExEffect::Ok)
}

// `:iabclear` — clear all insert-only abbreviations.
pub(super) fn iabclear_handler<H: Host>(
    editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    _args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    editor.clear_abbrevs(true, false);
    Some(ExEffect::Ok)
}

// `:cabclear` — clear all cmdline-only abbreviations.
pub(super) fn cabclear_handler<H: Host>(
    editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    _args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    editor.clear_abbrevs(false, true);
    Some(ExEffect::Ok)
}
