//! The nvim API methods on windows.

use std::io::Write;

use anyhow::Result;
use hjkl_engine::Host;
use hjkl_layout::{
    LayoutRect,
    SplitDir,
};
use rmpv::Value;

use crate::non_tty::settle;

use super::coords::byte_col_to_char_col;
use super::params::{
    as_array,
    param_buf,
    param_i64,
    param_win,
};
use super::wire::{
    buf_handle,
    err,
    ok,
    win_handle,
};

pub(super) fn list_wins(app: &crate::app::App, stdout: &mut impl Write, msgid: u32) -> Result<()> {
    let handles: Vec<Value> = app.nvim_window_ids().into_iter().map(win_handle).collect();
    ok(stdout, msgid, Value::Array(handles))
}

pub(super) fn set_current_win(
    app: &mut crate::app::App,
    params: &Value,
    stdout: &mut impl Write,
    msgid: u32,
) -> Result<()> {
    let p = match as_array(params) {
        Ok(p) => p,
        Err(e) => return err(stdout, msgid, &e),
    };
    let id = match param_win(p, 0) {
        Ok(Some(id)) => id,
        Ok(None) => app.nvim_current_window_id(),
        Err(e) => return err(stdout, msgid, &e),
    };
    if app.nvim_set_focused_window_checked(id) {
        settle(app);
        ok(stdout, msgid, Value::Nil)
    } else {
        err(stdout, msgid, "invalid window id")
    }
}

pub(super) fn get_buf(
    app: &crate::app::App,
    params: &Value,
    stdout: &mut impl Write,
    msgid: u32,
) -> Result<()> {
    let p = match as_array(params) {
        Ok(p) => p,
        Err(e) => return err(stdout, msgid, &e),
    };
    let id = match param_win(p, 0) {
        Ok(Some(id)) => id,
        Ok(None) => app.nvim_current_window_id(),
        Err(e) => return err(stdout, msgid, &e),
    };
    match app.nvim_window_buffer_id(id) {
        Some(buf_id) => ok(stdout, msgid, buf_handle(buf_id)),
        None => err(stdout, msgid, "invalid window id"),
    }
}

pub(super) fn set_buf(
    app: &mut crate::app::App,
    params: &Value,
    stdout: &mut impl Write,
    msgid: u32,
) -> Result<()> {
    let p = match as_array(params) {
        Ok(p) => p,
        Err(e) => return err(stdout, msgid, &e),
    };
    let win = match param_win(p, 0) {
        Ok(Some(id)) => id,
        Ok(None) => app.nvim_current_window_id(),
        Err(e) => return err(stdout, msgid, &e),
    };
    let buf = match param_buf(p, 1) {
        Ok(Some(id)) => id,
        Ok(None) => app.nvim_current_buffer_id(),
        Err(e) => return err(stdout, msgid, &e),
    };
    if app.nvim_set_window_buffer(win, buf) {
        settle(app);
        ok(stdout, msgid, Value::Nil)
    } else {
        err(stdout, msgid, "invalid window or buffer id")
    }
}

pub(super) fn close(
    app: &mut crate::app::App,
    params: &Value,
    stdout: &mut impl Write,
    msgid: u32,
) -> Result<()> {
    let p = match as_array(params) {
        Ok(p) => p,
        Err(e) => return err(stdout, msgid, &e),
    };
    let id = match param_win(p, 0) {
        Ok(Some(id)) => id,
        Ok(None) => app.nvim_current_window_id(),
        Err(e) => return err(stdout, msgid, &e),
    };
    // Guard: do not close the last window.
    if app.nvim_window_ids().len() <= 1 {
        return ok(stdout, msgid, Value::Nil);
    }
    if !app.nvim_window_is_valid(id) {
        return err(stdout, msgid, "invalid window id");
    }
    // Focus the target window first if it isn't already focused.
    if app.nvim_current_window_id() != id {
        app.nvim_set_focused_window_checked(id);
    }
    app.close_focused_window();
    settle(app);
    ok(stdout, msgid, Value::Nil)
}

pub(super) fn set_cursor(
    app: &mut crate::app::App,
    params: &Value,
    stdout: &mut impl Write,
    msgid: u32,
) -> Result<()> {
    // nvim_win_set_cursor(win, [row, col])
    // row is 1-based; col is byte-col (we treat as char-col for ASCII).
    let p = match as_array(params) {
        Ok(p) => p,
        Err(e) => return err(stdout, msgid, &e),
    };
    // params[0]=win handle, params[1]=[row, col]
    let win_id = match param_win(p, 0) {
        Ok(Some(id)) => id,
        Ok(None) => app.nvim_current_window_id(),
        Err(e) => return err(stdout, msgid, &e),
    };
    let pair = match p.get(1) {
        Some(Value::Array(arr)) => arr.as_slice(),
        Some(other) => {
            return err(
                stdout,
                msgid,
                &format!("params[1] must be [row, col] array, got {other:?}"),
            );
        }
        None => return err(stdout, msgid, "params[1] missing"),
    };
    let row_1based = match pair.first() {
        Some(Value::Integer(n)) => n.as_i64().unwrap_or(1),
        _ => return err(stdout, msgid, "cursor row must be integer"),
    };
    let col = match pair.get(1) {
        Some(Value::Integer(n)) => n.as_i64().unwrap_or(0),
        _ => return err(stdout, msgid, "cursor col must be integer"),
    };
    // Convert 1-based nvim row to 0-based engine row (saturating —
    // a hostile row of i64::MIN must not overflow the subtraction).
    let row = row_1based.saturating_sub(1).max(0) as usize;
    let current_win = app.nvim_current_window_id();
    if win_id == current_win {
        // Fast path: active editor (oracle-parity path).
        let char_col = {
            let rope = app.active_editor().buffer().rope();
            if row < rope.len_lines() {
                let line = hjkl_buffer::rope_line_str(&rope, row);
                byte_col_to_char_col(&line, col)
            } else {
                0
            }
        };
        app.active_editor_mut().jump_cursor(row, char_col);
    } else {
        // Non-focused window: get rope from window's buffer for byte→char.
        let char_col = match app.nvim_window_cursor(win_id) {
            Some(_) => {
                // Determine rope for this window's buffer.
                let buf_id = app.nvim_window_buffer_id(win_id);
                let rope = if let Some(bid) = buf_id {
                    let current_id = app.nvim_current_buffer_id();
                    if bid == current_id {
                        app.active_editor().buffer().rope()
                    } else if let Some(ed) = app.nvim_slot(bid) {
                        ed.buffer().rope()
                    } else {
                        app.active_editor().buffer().rope()
                    }
                } else {
                    app.active_editor().buffer().rope()
                };
                if row < rope.len_lines() {
                    let line = hjkl_buffer::rope_line_str(&rope, row);
                    byte_col_to_char_col(&line, col)
                } else {
                    0
                }
            }
            None => return err(stdout, msgid, "invalid window id"),
        };
        if !app.nvim_set_window_cursor(win_id, row, char_col) {
            return err(stdout, msgid, "invalid window id");
        }
    }
    settle(app);
    ok(stdout, msgid, Value::Nil)
}

pub(super) fn get_cursor(
    app: &crate::app::App,
    params: &Value,
    stdout: &mut impl Write,
    msgid: u32,
) -> Result<()> {
    // nvim_win_get_cursor(win) — Returns [row (1-based), col (byte-col)].
    let p = match as_array(params) {
        Ok(p) => p,
        Err(e) => return err(stdout, msgid, &e),
    };
    let win_id = match param_win(p, 0) {
        Ok(Some(id)) => id,
        Ok(None) => app.nvim_current_window_id(),
        Err(e) => return err(stdout, msgid, &e),
    };
    let current_win = app.nvim_current_window_id();
    let (row, char_col) = if win_id == current_win {
        // Oracle-parity path: use active editor directly.
        app.active_editor().cursor()
    } else {
        match app.nvim_window_cursor(win_id) {
            Some(c) => c,
            None => return err(stdout, msgid, "invalid window id"),
        }
    };
    // Convert char-col to byte-col using the window's buffer rope.
    let byte_col = {
        let buf_id = app.nvim_window_buffer_id(win_id);
        let rope = if win_id == current_win {
            app.active_editor().buffer().rope()
        } else if let Some(bid) = buf_id {
            let current_id = app.nvim_current_buffer_id();
            if bid == current_id {
                app.active_editor().buffer().rope()
            } else if let Some(ed) = app.nvim_slot(bid) {
                ed.buffer().rope()
            } else {
                app.active_editor().buffer().rope()
            }
        } else {
            app.active_editor().buffer().rope()
        };
        if row < rope.len_lines() {
            let line = hjkl_buffer::rope_line_str(&rope, row);
            line.chars()
                .take(char_col)
                .map(|c| c.len_utf8())
                .sum::<usize>()
        } else {
            char_col
        }
    };
    let result = Value::Array(vec![
        Value::from((row + 1) as i64), // 1-based
        Value::from(byte_col as i64),
    ]);
    ok(stdout, msgid, result)
}

pub(super) fn get_height(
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
    if !app.nvim_window_is_valid(win_id) {
        return err(stdout, msgid, "invalid window id");
    }
    let area = win_area(app);
    let layout = &app.tabs[app.active_tab].layout;
    match layout
        .window_rects(area)
        .into_iter()
        .find(|(id, _)| *id == win_id as usize)
    {
        Some((_, rect)) => ok(stdout, msgid, Value::from(rect.h as i64)),
        None => err(stdout, msgid, "window not found in active tab layout"),
    }
}

pub(super) fn get_width(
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
    if !app.nvim_window_is_valid(win_id) {
        return err(stdout, msgid, "invalid window id");
    }
    let area = win_area(app);
    let layout = &app.tabs[app.active_tab].layout;
    match layout
        .window_rects(area)
        .into_iter()
        .find(|(id, _)| *id == win_id as usize)
    {
        Some((_, rect)) => ok(stdout, msgid, Value::from(rect.w as i64)),
        None => err(stdout, msgid, "window not found in active tab layout"),
    }
}

pub(super) fn set_height(
    app: &mut crate::app::App,
    params: &Value,
    stdout: &mut impl Write,
    msgid: u32,
) -> Result<()> {
    // nvim_win_set_height(win, height)
    // Best-effort: find the enclosing Horizontal split and adjust its ratio
    // so the target window gets approximately `height` rows.
    // No-op (ok) when the window has no enclosing horizontal split.
    let p = match as_array(params) {
        Ok(p) => p,
        Err(e) => return err(stdout, msgid, &e),
    };
    let win_id = match param_win(p, 0) {
        Ok(Some(id)) => id,
        Ok(None) => app.nvim_current_window_id(),
        Err(e) => return err(stdout, msgid, &e),
    };
    let desired_h = match param_i64(p, 1) {
        Ok(v) => v,
        Err(e) => return err(stdout, msgid, &e),
    };
    if !app.nvim_window_is_valid(win_id) {
        return err(stdout, msgid, "invalid window id");
    }
    let area = win_area(app);
    let layout = &mut app.tabs[app.active_tab].layout;
    if let Some((ratio, _saved, in_a)) =
        layout.enclosing_split_mut(win_id as usize, SplitDir::Horizontal)
    {
        // The parent height comes from the full headless area for the
        // enclosing split. We use `area.h` as a conservative estimate
        // (the actual parent may be smaller in deeply nested layouts,
        // but for top-level splits this is exact).
        let parent_h = area.h as f32;
        let desired = (desired_h as f32).clamp(1.0, parent_h - 1.0);
        let new_ratio = if in_a {
            desired / parent_h
        } else {
            1.0 - desired / parent_h
        };
        *ratio = new_ratio.clamp(0.05, 0.95);
    }
    settle(app);
    ok(stdout, msgid, Value::Nil)
}

pub(super) fn set_width(
    app: &mut crate::app::App,
    params: &Value,
    stdout: &mut impl Write,
    msgid: u32,
) -> Result<()> {
    // nvim_win_set_width(win, width)
    // Best-effort: find the enclosing Vertical split and adjust its ratio
    // so the target window gets approximately `width` columns.
    // No-op (ok) when the window has no enclosing vertical split.
    let p = match as_array(params) {
        Ok(p) => p,
        Err(e) => return err(stdout, msgid, &e),
    };
    let win_id = match param_win(p, 0) {
        Ok(Some(id)) => id,
        Ok(None) => app.nvim_current_window_id(),
        Err(e) => return err(stdout, msgid, &e),
    };
    let desired_w = match param_i64(p, 1) {
        Ok(v) => v,
        Err(e) => return err(stdout, msgid, &e),
    };
    if !app.nvim_window_is_valid(win_id) {
        return err(stdout, msgid, "invalid window id");
    }
    let area = win_area(app);
    let layout = &mut app.tabs[app.active_tab].layout;
    if let Some((ratio, _saved, in_a)) =
        layout.enclosing_split_mut(win_id as usize, SplitDir::Vertical)
    {
        let parent_w = area.w as f32;
        let desired = (desired_w as f32).clamp(1.0, parent_w - 1.0);
        let new_ratio = if in_a {
            desired / parent_w
        } else {
            1.0 - desired / parent_w
        };
        *ratio = new_ratio.clamp(0.05, 0.95);
    }
    settle(app);
    ok(stdout, msgid, Value::Nil)
}

// ── headless window-geometry helpers ──────────────────────────────────────────

/// Return the headless buffer-pane area that the layout tree is divided into.
///
/// `build_app` stores the BUFFER-PANE height (total terminal height minus the
/// 1-row status line) directly in the slot editor and the initial window
/// editor. Subsequent splits inherit that height via `make_view_editor`.
/// Therefore `vp.height` already IS the buffer-pane height — no further
/// subtraction is needed here.
///
/// A fresh 80×24 headless app → `vp.height = 23` → single window height = 23,
/// matching neovim's reported value.
fn win_area(app: &crate::app::App) -> LayoutRect {
    let vp = app.active_editor().host().viewport();
    let w = vp.width.max(1);
    let h = vp.height.max(1);
    LayoutRect::new(0, 0, w, h)
}
