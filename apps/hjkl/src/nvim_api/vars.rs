//! The nvim API methods on `g:`, `b:` and `w:` variables.

use std::io::Write;

use anyhow::Result;
use rmpv::Value;

use super::params::{
    as_array,
    param_buf,
    param_str,
    param_win,
};
use super::wire::{
    err,
    ok,
};

pub(super) fn set_var(
    app: &mut crate::app::App,
    params: &Value,
    stdout: &mut impl Write,
    msgid: u32,
) -> Result<()> {
    let p = match as_array(params) {
        Ok(p) => p,
        Err(e) => return err(stdout, msgid, &e),
    };
    let name = match param_str(p, 0) {
        Ok(s) => s,
        Err(e) => return err(stdout, msgid, &e),
    };
    let value = match p.get(1) {
        Some(v) => v.clone(),
        None => return err(stdout, msgid, "params[1] (value) missing"),
    };
    app.nvim_gvars.insert(name, value);
    ok(stdout, msgid, Value::Nil)
}

pub(super) fn get_var(
    app: &crate::app::App,
    params: &Value,
    stdout: &mut impl Write,
    msgid: u32,
) -> Result<()> {
    let p = match as_array(params) {
        Ok(p) => p,
        Err(e) => return err(stdout, msgid, &e),
    };
    let name = match param_str(p, 0) {
        Ok(s) => s,
        Err(e) => return err(stdout, msgid, &e),
    };
    match app.nvim_gvars.get(&name) {
        Some(v) => ok(stdout, msgid, v.clone()),
        None => err(stdout, msgid, &format!("Key not found: {name}")),
    }
}

pub(super) fn del_var(
    app: &mut crate::app::App,
    params: &Value,
    stdout: &mut impl Write,
    msgid: u32,
) -> Result<()> {
    let p = match as_array(params) {
        Ok(p) => p,
        Err(e) => return err(stdout, msgid, &e),
    };
    let name = match param_str(p, 0) {
        Ok(s) => s,
        Err(e) => return err(stdout, msgid, &e),
    };
    match app.nvim_gvars.remove(&name) {
        Some(_) => ok(stdout, msgid, Value::Nil),
        None => err(stdout, msgid, &format!("Key not found: {name}")),
    }
}

pub(super) fn buf_set_var(
    app: &mut crate::app::App,
    params: &Value,
    stdout: &mut impl Write,
    msgid: u32,
) -> Result<()> {
    let p = match as_array(params) {
        Ok(p) => p,
        Err(e) => return err(stdout, msgid, &e),
    };
    let buf_id = match param_buf(p, 0) {
        Ok(Some(id)) => id,
        Ok(None) => app.nvim_current_buffer_id(),
        Err(e) => return err(stdout, msgid, &e),
    };
    let name = match param_str(p, 1) {
        Ok(s) => s,
        Err(e) => return err(stdout, msgid, &e),
    };
    let value = match p.get(2) {
        Some(v) => v.clone(),
        None => return err(stdout, msgid, "params[2] (value) missing"),
    };
    app.nvim_bvars.insert((buf_id, name), value);
    ok(stdout, msgid, Value::Nil)
}

pub(super) fn buf_get_var(
    app: &crate::app::App,
    params: &Value,
    stdout: &mut impl Write,
    msgid: u32,
) -> Result<()> {
    let p = match as_array(params) {
        Ok(p) => p,
        Err(e) => return err(stdout, msgid, &e),
    };
    let buf_id = match param_buf(p, 0) {
        Ok(Some(id)) => id,
        Ok(None) => app.nvim_current_buffer_id(),
        Err(e) => return err(stdout, msgid, &e),
    };
    let name = match param_str(p, 1) {
        Ok(s) => s,
        Err(e) => return err(stdout, msgid, &e),
    };
    match app.nvim_bvars.get(&(buf_id, name.clone())) {
        Some(v) => ok(stdout, msgid, v.clone()),
        None => err(stdout, msgid, &format!("Key not found: {name}")),
    }
}

pub(super) fn buf_del_var(
    app: &mut crate::app::App,
    params: &Value,
    stdout: &mut impl Write,
    msgid: u32,
) -> Result<()> {
    let p = match as_array(params) {
        Ok(p) => p,
        Err(e) => return err(stdout, msgid, &e),
    };
    let buf_id = match param_buf(p, 0) {
        Ok(Some(id)) => id,
        Ok(None) => app.nvim_current_buffer_id(),
        Err(e) => return err(stdout, msgid, &e),
    };
    let name = match param_str(p, 1) {
        Ok(s) => s,
        Err(e) => return err(stdout, msgid, &e),
    };
    match app.nvim_bvars.remove(&(buf_id, name.clone())) {
        Some(_) => ok(stdout, msgid, Value::Nil),
        None => err(stdout, msgid, &format!("Key not found: {name}")),
    }
}

pub(super) fn win_set_var(
    app: &mut crate::app::App,
    params: &Value,
    stdout: &mut impl Write,
    msgid: u32,
) -> Result<()> {
    let p = match as_array(params) {
        Ok(p) => p,
        Err(e) => return err(stdout, msgid, &e),
    };
    let win_id = match param_win(p, 0) {
        Ok(Some(id)) => id,
        Ok(None) => app.nvim_current_window_id(),
        Err(e) => return err(stdout, msgid, &e),
    };
    let name = match param_str(p, 1) {
        Ok(s) => s,
        Err(e) => return err(stdout, msgid, &e),
    };
    let value = match p.get(2) {
        Some(v) => v.clone(),
        None => return err(stdout, msgid, "params[2] (value) missing"),
    };
    app.nvim_wvars.insert((win_id, name), value);
    ok(stdout, msgid, Value::Nil)
}

pub(super) fn win_get_var(
    app: &crate::app::App,
    params: &Value,
    stdout: &mut impl Write,
    msgid: u32,
) -> Result<()> {
    let p = match as_array(params) {
        Ok(p) => p,
        Err(e) => return err(stdout, msgid, &e),
    };
    let win_id = match param_win(p, 0) {
        Ok(Some(id)) => id,
        Ok(None) => app.nvim_current_window_id(),
        Err(e) => return err(stdout, msgid, &e),
    };
    let name = match param_str(p, 1) {
        Ok(s) => s,
        Err(e) => return err(stdout, msgid, &e),
    };
    match app.nvim_wvars.get(&(win_id, name.clone())) {
        Some(v) => ok(stdout, msgid, v.clone()),
        None => err(stdout, msgid, &format!("Key not found: {name}")),
    }
}

pub(super) fn win_del_var(
    app: &mut crate::app::App,
    params: &Value,
    stdout: &mut impl Write,
    msgid: u32,
) -> Result<()> {
    let p = match as_array(params) {
        Ok(p) => p,
        Err(e) => return err(stdout, msgid, &e),
    };
    let win_id = match param_win(p, 0) {
        Ok(Some(id)) => id,
        Ok(None) => app.nvim_current_window_id(),
        Err(e) => return err(stdout, msgid, &e),
    };
    let name = match param_str(p, 1) {
        Ok(s) => s,
        Err(e) => return err(stdout, msgid, &e),
    };
    match app.nvim_wvars.remove(&(win_id, name.clone())) {
        Some(_) => ok(stdout, msgid, Value::Nil),
        None => err(stdout, msgid, &format!("Key not found: {name}")),
    }
}
