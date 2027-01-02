//! The nvim API methods on tab pages.

use std::io::Write;

use anyhow::Result;
use rmpv::Value;

use crate::non_tty::settle;

use super::params::{
    as_array,
    param_tabpage,
};
use super::wire::{
    err,
    ok,
    tab_handle,
    win_handle,
};

pub(super) fn list_tabpages(
    app: &crate::app::App,
    stdout: &mut impl Write,
    msgid: u32,
) -> Result<()> {
    let handles: Vec<Value> = (0..app.tabs.len() as u64).map(tab_handle).collect();
    ok(stdout, msgid, Value::Array(handles))
}

pub(super) fn set_current_tabpage(
    app: &mut crate::app::App,
    params: &Value,
    stdout: &mut impl Write,
    msgid: u32,
) -> Result<()> {
    let p = match as_array(params) {
        Ok(p) => p,
        Err(e) => return err(stdout, msgid, &e),
    };
    let id = match param_tabpage(p, 0) {
        Ok(Some(id)) => id,
        Ok(None) => app.active_tab as u64,
        Err(e) => return err(stdout, msgid, &e),
    };
    if id as usize >= app.tabs.len() {
        return err(stdout, msgid, "invalid tabpage");
    }
    app.switch_tab(id as usize);
    settle(app);
    ok(stdout, msgid, Value::Nil)
}

pub(super) fn list_wins(
    app: &crate::app::App,
    params: &Value,
    stdout: &mut impl Write,
    msgid: u32,
) -> Result<()> {
    let p = match as_array(params) {
        Ok(p) => p,
        Err(e) => return err(stdout, msgid, &e),
    };
    let id = match param_tabpage(p, 0) {
        Ok(Some(id)) => id,
        Ok(None) => app.active_tab as u64,
        Err(e) => return err(stdout, msgid, &e),
    };
    match app.nvim_tab_window_ids(id as usize) {
        Some(wins) => {
            let handles: Vec<Value> = wins.into_iter().map(win_handle).collect();
            ok(stdout, msgid, Value::Array(handles))
        }
        None => err(stdout, msgid, "invalid tabpage"),
    }
}

pub(super) fn is_valid(
    app: &crate::app::App,
    params: &Value,
    stdout: &mut impl Write,
    msgid: u32,
) -> Result<()> {
    let p = match as_array(params) {
        Ok(p) => p,
        Err(e) => return err(stdout, msgid, &e),
    };
    let id = match param_tabpage(p, 0) {
        Ok(Some(id)) => id,
        Ok(None) => app.active_tab as u64,
        Err(e) => return err(stdout, msgid, &e),
    };
    ok(
        stdout,
        msgid,
        Value::Boolean((id as usize) < app.tabs.len()),
    )
}
