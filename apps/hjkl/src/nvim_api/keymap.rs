//! The nvim API methods that set or delete key mappings.

use std::io::Write;

use anyhow::Result;
use rmpv::Value;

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

pub(super) fn set_keymap(
    app: &mut crate::app::App,
    params: &Value,
    stdout: &mut impl Write,
    msgid: u32,
) -> Result<()> {
    // nvim_set_keymap(mode: string, lhs: string, rhs: string, opts: dict|nil)
    //
    // Maps the nvim single-char mode to the hjkl ex-command prefix,
    // then calls dispatch_ex_from("{prefix}{noremap|map} {lhs} {rhs}",
    // Origin::Rpc).
    //
    // Mode character → prefix mapping (confirmed from app/keymap.rs parse_mode_groups):
    //   "n"  → n   (nmap / nnoremap)
    //   "i"  → i   (imap / inoremap)
    //   "v"  → v   (vmap / vnoremap)
    //   "x"  → x   (xmap / xnoremap — also Visual in hjkl)
    //   "o"  → o   (omap / onoremap — OperatorPending)
    //   ""   →     (map / noremap — Normal+Visual+OpPending)
    //   any other → plain map (best-effort fallback)
    let p = match as_array(params) {
        Ok(p) => p,
        Err(e) => return err(stdout, msgid, &e),
    };
    let mode = match param_str(p, 0) {
        Ok(s) => s,
        Err(e) => return err(stdout, msgid, &e),
    };
    let lhs = match param_str(p, 1) {
        Ok(s) => s,
        Err(e) => return err(stdout, msgid, &e),
    };
    let rhs = match param_str(p, 2) {
        Ok(s) => s,
        Err(e) => return err(stdout, msgid, &e),
    };
    // Extract opts dict — noremap defaults to false.
    let noremap = match p.get(3) {
        Some(Value::Map(m)) => map_get(m, "noremap")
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
    let prefix = match mode.as_str() {
        "n" => "n",
        "i" => "i",
        "v" => "v",
        "x" => "x",
        "o" => "o",
        "" => "",
        _ => "", // unknown modes fall back to plain map
    };
    let verb = if noremap {
        if prefix.is_empty() {
            "noremap".to_string()
        } else {
            format!("{prefix}noremap")
        }
    } else if prefix.is_empty() {
        "map".to_string()
    } else {
        format!("{prefix}map")
    };
    let cmd = format!("{verb} {lhs} {rhs}");
    let outcome = app.dispatch_ex_from(&cmd, crate::app::Origin::Rpc);
    settle(app);
    match outcome.error_text() {
        Some(msg) => err(stdout, msgid, msg),
        None => ok(stdout, msgid, Value::Nil),
    }
}

pub(super) fn del_keymap(
    app: &mut crate::app::App,
    params: &Value,
    stdout: &mut impl Write,
    msgid: u32,
) -> Result<()> {
    // nvim_del_keymap(mode: string, lhs: string)
    // Builds "{prefix}unmap {lhs}" and dispatches it.
    // Mode → unmap prefix mapping (from app/keymap.rs parse_mode_groups):
    //   "n" → nunmap, "i" → iunmap, "v" → vunmap, "x" → xunmap,
    //   "o" → ounmap, "" → unmap (Normal+Visual+OpPending+Insert+...)
    let p = match as_array(params) {
        Ok(p) => p,
        Err(e) => return err(stdout, msgid, &e),
    };
    let mode = match param_str(p, 0) {
        Ok(s) => s,
        Err(e) => return err(stdout, msgid, &e),
    };
    let lhs = match param_str(p, 1) {
        Ok(s) => s,
        Err(e) => return err(stdout, msgid, &e),
    };
    let prefix = match mode.as_str() {
        "n" => "n",
        "i" => "i",
        "v" => "v",
        "x" => "x",
        "o" => "o",
        _ => "", // "" and unknowns → plain unmap
    };
    let verb = format!("{prefix}unmap");
    let cmd = format!("{verb} {lhs}");
    let outcome = app.dispatch_ex_from(&cmd, crate::app::Origin::Rpc);
    settle(app);
    match outcome.error_text() {
        Some(msg) => err(stdout, msgid, msg),
        None => ok(stdout, msgid, Value::Nil),
    }
}
