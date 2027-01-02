//! The nvim API methods that read and set options.

use std::io::Write;

use anyhow::Result;
use rmpv::Value;

use crate::non_tty::settle;

use super::params::{
    as_array,
    param_str,
};
use super::wire::{
    err,
    ok,
};

pub(super) fn get_option_value(
    app: &crate::app::App,
    params: &Value,
    stdout: &mut impl Write,
    msgid: u32,
) -> Result<()> {
    // nvim_get_option_value(name: string, opts: dict|nil)
    // opts (scope/buf/win) are ignored in v1 — always operates on the
    // active editor.
    let p = match as_array(params) {
        Ok(p) => p,
        Err(e) => return err(stdout, msgid, &e),
    };
    let name = match param_str(p, 0) {
        Ok(s) => s,
        Err(e) => return err(stdout, msgid, &e),
    };
    // Reject unknown option names immediately.
    if !hjkl_ex::all_setting_names().contains(&name) {
        return err(stdout, msgid, &format!("unknown option: {name}"));
    }
    let Some(display) = hjkl_ex::query_option_value(app.active_editor(), &name) else {
        return err(stdout, msgid, &format!("unknown option: {name}"));
    };
    // Coerce the display string to the native nvim type:
    //   "on"  → Boolean(true)
    //   "off" → Boolean(false)
    //   all-digit (optionally leading '-') → Integer
    //   starts and ends with '"' → strip quotes → String
    //   otherwise → String (as-is)
    let value = coerce_option_display(&display);
    ok(stdout, msgid, value)
}

pub(super) fn set_option_value(
    app: &mut crate::app::App,
    params: &Value,
    stdout: &mut impl Write,
    msgid: u32,
) -> Result<()> {
    // nvim_set_option_value(name: string, value: any, opts: dict|nil)
    // opts (scope/buf/win) are ignored in v1 — always operates on the
    // active editor.
    let p = match as_array(params) {
        Ok(p) => p,
        Err(e) => return err(stdout, msgid, &e),
    };
    let name = match param_str(p, 0) {
        Ok(s) => s,
        Err(e) => return err(stdout, msgid, &e),
    };
    // Reject unknown option names.
    if !hjkl_ex::all_setting_names().contains(&name) {
        return err(stdout, msgid, &format!("unknown option: {name}"));
    }
    let value = match p.get(1) {
        Some(v) => v.clone(),
        None => return err(stdout, msgid, "params[1] (value) missing"),
    };
    // Build the `:set`-style token and apply it via apply_set_token.
    // We call apply_set_token directly (rather than routing through
    // dispatch_ex / apply_set) so that string values containing
    // whitespace (e.g. `makeprg=cargo build`) are treated as a single
    // token without being split by apply_set's split_whitespace loop.
    let set_token = match &value {
        Value::Boolean(true) => name,
        Value::Boolean(false) => format!("no{name}"),
        Value::Integer(n) => {
            let n = n.as_i64().unwrap_or(0);
            format!("{name}={n}")
        }
        Value::String(s) => {
            let s = s.as_str().unwrap_or("");
            format!("{name}={s}")
        }
        other => {
            return err(
                stdout,
                msgid,
                &format!("unsupported value type for nvim_set_option_value: {other:?}"),
            );
        }
    };
    let before_settings = app.active_editor().settings().clone();
    if let Err(e) = hjkl_ex::apply_set_token(app.active_editor_mut(), &set_token) {
        return err(stdout, msgid, &e);
    }
    app.sync_settings_from_active(&before_settings);
    settle(app);
    ok(stdout, msgid, Value::Nil)
}

/// Coerce a `:set`-style display string to the native nvim `Value` type.
///
/// Rules:
/// - `"on"`  → `Value::Boolean(true)`
/// - `"off"` → `Value::Boolean(false)`
/// - All-digit string (optionally with a leading `-`) → `Value::Integer`
/// - Starts and ends with `"` → strip the outer quotes → `Value::String`
/// - Otherwise → `Value::String` (the string as-is)
pub(super) fn coerce_option_display(display: &str) -> Value {
    match display {
        "on" => return Value::Boolean(true),
        "off" => return Value::Boolean(false),
        _ => {}
    }
    // Integer: optional leading '-' then one or more ASCII digits.
    let digit_part = display.strip_prefix('-').unwrap_or(display);
    if !digit_part.is_empty()
        && digit_part.chars().all(|c| c.is_ascii_digit())
        && let Ok(n) = display.parse::<i64>()
    {
        return Value::Integer(rmpv::Integer::from(n));
    }
    // Quoted string: `"..."` → strip outer quotes.
    if display.starts_with('"') && display.ends_with('"') && display.len() >= 2 {
        let inner = &display[1..display.len() - 1];
        return Value::from(inner);
    }
    // Fallback: raw string value.
    Value::from(display)
}
