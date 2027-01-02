//! Driving the editor over the nvim API: keys, ex commands, the mode.

use std::io::Write;

use anyhow::Result;
use hjkl_buffer::View;
use hjkl_engine::VimMode;
use hjkl_vim::VimEditorExt;
use rmpv::Value;

use crate::host::TuiHost;
use crate::non_tty::settle;

use super::params::{
    as_array,
    map_get,
    param_str,
};
use super::wire::{
    err,
    ok,
};

pub(super) fn input(
    app: &mut crate::app::App,
    should_quit: &mut bool,
    params: &Value,
    stdout: &mut impl Write,
    msgid: u32,
) -> Result<()> {
    let p = match as_array(params) {
        Ok(p) => p,
        Err(e) => return err(stdout, msgid, &e),
    };
    let keys = match param_str(p, 0) {
        Ok(s) => s,
        Err(e) => return err(stdout, msgid, &e),
    };
    let len = app.feed_rpc_keys(&keys) as i64;
    // Use the canonical post-edit sync, NOT settle (#262): settle's
    // reconcile_window_editors rebuilds the focused window editor from
    // its slot when the content Arc diverges, resetting the cursor to
    // the slot's stale position (the edit landed on the window editor).
    // sync_after_engine_mutation mirrors the TUI keypress path —
    // scrolloff / viewport / syntax sync without a window rebuild.
    app.sync_after_engine_mutation();
    if app.exit_requested {
        *should_quit = true;
    }
    ok(stdout, msgid, Value::from(len))
}

pub(super) fn command(
    app: &mut crate::app::App,
    should_quit: &mut bool,
    params: &Value,
    stdout: &mut impl Write,
    msgid: u32,
) -> Result<()> {
    let p = match as_array(params) {
        Ok(p) => p,
        Err(e) => return err(stdout, msgid, &e),
    };
    let cmd_raw = match param_str(p, 0) {
        Ok(s) => s,
        Err(e) => return err(stdout, msgid, &e),
    };
    let cmd = cmd_raw.strip_prefix(':').unwrap_or(&cmd_raw).to_string();
    let outcome = app.dispatch_ex_from(&cmd, crate::app::Origin::Rpc);
    settle(app);
    if outcome.exit {
        *should_quit = true;
    }
    match outcome.error_text() {
        Some(msg) => err(stdout, msgid, msg),
        None => ok(stdout, msgid, Value::Nil),
    }
}

pub(super) fn get_mode(app: &crate::app::App, stdout: &mut impl Write, msgid: u32) -> Result<()> {
    let code = mode_code(app.active_editor());
    // Returns Map: {mode: str, blocking: false}
    let map = Value::Map(vec![
        (Value::from("mode"), Value::from(code)),
        (Value::from("blocking"), Value::Boolean(false)),
    ]);
    ok(stdout, msgid, map)
}

pub(super) fn nvim_replace_termcodes(
    params: &Value,
    stdout: &mut impl Write,
    msgid: u32,
) -> Result<()> {
    // nvim_replace_termcodes(str: string, from_part: bool, do_lt: bool, special: bool)
    //
    // v1: translates the common subset of vim key-notation tags to their
    // control-byte equivalents. Unrecognised <...> tags are left as-is.
    // This does NOT cover the full nvim termcode table (function keys,
    // mouse events, modifiers beyond C-x, etc.).
    let p = match as_array(params) {
        Ok(p) => p,
        Err(e) => return err(stdout, msgid, &e),
    };
    let src = match param_str(p, 0) {
        Ok(s) => s,
        Err(e) => return err(stdout, msgid, &e),
    };
    // from_part / do_lt / special are accepted but not acted on in v1.
    let result = replace_termcodes(&src);
    ok(stdout, msgid, Value::from(result.as_str()))
}

pub(super) fn feedkeys(
    app: &mut crate::app::App,
    should_quit: &mut bool,
    params: &Value,
    stdout: &mut impl Write,
    msgid: u32,
) -> Result<()> {
    // nvim_feedkeys(keys: string, mode: string, escape_ks: bool)
    //
    // v1: feeds `keys` through the same key route as `nvim_input`, as
    // `Origin::Rpc`: vim notation is decoded, mappings expand as for
    // typed keys, and a command run directly as `Origin::Rpc` that
    // needs a prompt is refused. The `mode` flags (remap/typeahead/etc.)
    // and `escape_ks` are NOT honoured in v1; all keys are fed
    // immediately in the current editor mode.
    let p = match as_array(params) {
        Ok(p) => p,
        Err(e) => return err(stdout, msgid, &e),
    };
    let keys = match param_str(p, 0) {
        Ok(s) => s,
        Err(e) => return err(stdout, msgid, &e),
    };
    // params[1]=mode, params[2]=escape_ks — both ignored in v1;
    // mappings expand regardless of the mode's remap flag.
    app.feed_rpc_keys(&keys);
    // Canonical post-edit sync, NOT settle — see nvim_input (#262).
    app.sync_after_engine_mutation();
    if app.exit_requested {
        *should_quit = true;
    }
    ok(stdout, msgid, Value::Nil)
}

pub(super) fn exec2(
    app: &mut crate::app::App,
    should_quit: &mut bool,
    params: &Value,
    stdout: &mut impl Write,
    msgid: u32,
) -> Result<()> {
    // nvim_exec2(src: string, opts: dict|nil)
    // → always returns a dict; if opts["output"]==true returns {"output": ""}
    //   (hjkl routes command output to its message bus; capturing it is a
    //   future task — v1 always returns an empty string for output).
    //
    // src is split on '\n'; each non-empty trimmed line (with a leading ':'
    // stripped) is dispatched as an ex command.
    let p = match as_array(params) {
        Ok(p) => p,
        Err(e) => return err(stdout, msgid, &e),
    };
    let src = match param_str(p, 0) {
        Ok(s) => s,
        Err(e) => return err(stdout, msgid, &e),
    };
    // Determine whether the caller wants captured output.
    let want_output = match p.get(1) {
        Some(Value::Map(m)) => map_get(m, "output")
            .and_then(|v| {
                if let Value::Boolean(b) = v {
                    Some(*b)
                } else {
                    None
                }
            })
            .unwrap_or(false),
        _ => false,
    };
    // Execute each line, stopping at the first request to exit or
    // at the first error (nvim's exec2 stops at the first error).
    let mut quit = false;
    for line in src.split('\n') {
        let line = line.trim();
        let line = line.strip_prefix(':').unwrap_or(line);
        if line.is_empty() {
            continue;
        }
        let outcome = app.dispatch_ex_from(line, crate::app::Origin::Rpc);
        // Exit is checked before the error: a line that requests exit
        // cannot also fail today (`:wq` returns before
        // `exit_requested` is set, and `quit_all` refuses dirty
        // buffers), so the order never hides one behind the other.
        if outcome.exit {
            quit = true;
            break;
        }
        if let Some(msg) = outcome.error_text() {
            settle(app);
            return err(stdout, msgid, msg);
        }
    }
    if quit {
        *should_quit = true;
    }
    settle(app);
    // nvim_exec2 always returns a Map dict.
    let result_map = if want_output {
        // v1: output capture not implemented — always returns empty string.
        Value::Map(vec![(Value::from("output"), Value::from(""))])
    } else {
        Value::Map(vec![])
    };
    ok(stdout, msgid, result_map)
}

// ── nvim_get_mode helper ───────────────────────────────────────────────────────

fn mode_code(editor: &hjkl_engine::Editor<View, TuiHost>) -> &'static str {
    match editor.vim_mode() {
        VimMode::Normal => "n",
        VimMode::Insert => "i",
        VimMode::Visual => "v",
        VimMode::VisualLine => "V",
        VimMode::VisualBlock => "\x16",
    }
}

// ── termcode translation ──────────────────────────────────────────────────────

/// Translate common vim key-notation tags to their control-byte equivalents.
///
/// Covered subset (case-insensitive tag names):
///   <CR> / <Enter> / <Return> → \r (0x0D)
///   <Esc>                     → \x1B
///   <Tab>                     → \t  (0x09)
///   <BS>                      → \x08
///   <Space>                   → ' ' (0x20)
///   <Nul>                     → \x00
///   <lt>                      → '<'
///   <Bar>                     → '|'
///   <Bslash>                  → '\'
///   <C-x> (any letter x)      → x & 0x1F  (ctrl byte)
///
/// Unrecognised `<...>` tags are left unchanged in the output.
/// This covers the common subset used by plugin configs; it does NOT implement
/// the full nvim termcode table (function keys, mouse, <M-x>, <A-x>, etc.).
pub(super) fn replace_termcodes(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let mut chars = src.chars();
    while let Some(ch) = chars.next() {
        if ch != '<' {
            out.push(ch);
            continue;
        }
        // Collect tag contents up to the matching '>'.
        let mut tag = String::new();
        let mut closed = false;
        for next in chars.by_ref() {
            if next == '>' {
                closed = true;
                break;
            }
            tag.push(next);
        }
        if !closed {
            // No closing '>' — emit literally and stop.
            out.push('<');
            out.push_str(&tag);
            break;
        }
        let lower = tag.to_ascii_lowercase();
        match lower.as_str() {
            "cr" | "enter" | "return" => out.push('\r'),
            "esc" => out.push('\x1B'),
            "tab" => out.push('\t'),
            "bs" => out.push('\x08'),
            "space" => out.push(' '),
            "nul" => out.push('\x00'),
            "lt" => out.push('<'),
            "bar" => out.push('|'),
            "bslash" => out.push('\\'),
            _ if lower.starts_with("c-") && lower.len() == 3 => {
                // <C-x> for a single ASCII letter → ctrl byte (x & 0x1F).
                let letter = lower.as_bytes()[2];
                if letter.is_ascii_alphabetic() || letter.is_ascii_digit() {
                    out.push((letter & 0x1F) as char);
                } else {
                    // Non-letter <C-x>: leave as-is.
                    out.push('<');
                    out.push_str(&tag);
                    out.push('>');
                }
            }
            _ => {
                // Unrecognised tag — leave as-is.
                out.push('<');
                out.push_str(&tag);
                out.push('>');
            }
        }
    }
    out
}
