//! `nvim_call_function` and the vimscript functions it serves.

use std::io::Write;
use std::path::PathBuf;

use anyhow::Result;
use hjkl_quickfix::{
    QfEntry,
    QfKind,
};
use hjkl_vim::VimEditorExt;
use rmpv::Value;

use super::params::{
    as_array,
    map_get,
    param_str,
};
use super::wire::{
    err,
    ok,
};

pub(super) fn call_function(
    app: &mut crate::app::App,
    params: &Value,
    stdout: &mut impl Write,
    msgid: u32,
) -> Result<()> {
    let p = match as_array(params) {
        Ok(p) => p,
        Err(e) => return err(stdout, msgid, &e),
    };
    let fn_name = match param_str(p, 0) {
        Ok(s) => s,
        Err(e) => return err(stdout, msgid, &e),
    };
    // params[1] is the argument array for the function.
    let fn_args: &[Value] = match p.get(1) {
        Some(Value::Array(arr)) => arr.as_slice(),
        _ => &[],
    };

    match fn_name.as_str() {
        "getreg" => getreg(app, fn_args, stdout, msgid),
        "getqflist" => getqflist(app, stdout, msgid),
        "getloclist" => getloclist(app, stdout, msgid),
        "setqflist" => setqflist(app, fn_args, stdout, msgid),
        "setloclist" => setloclist(app, fn_args, stdout, msgid),

        // ── bufnr ─────────────────────────────────────────────────────
        "bufnr" => {
            let result = match fn_args.first() {
                None => app.nvim_current_buffer_id() as i64,
                Some(Value::String(s)) => {
                    let s = s.as_str().unwrap_or("");
                    if s.is_empty() || s == "%" {
                        app.nvim_current_buffer_id() as i64
                    } else if s == "$" {
                        app.nvim_buffer_ids().into_iter().max().unwrap_or(0) as i64
                    } else {
                        // substring match on buffer name
                        match app.nvim_buffer_id_for_name(s) {
                            Some(id) => id as i64,
                            None => -1,
                        }
                    }
                }
                Some(Value::Integer(n)) => {
                    let id = n.as_u64().unwrap_or(0);
                    if app.nvim_slot_index_for_buffer(id).is_some() {
                        id as i64
                    } else {
                        -1
                    }
                }
                _ => -1,
            };
            ok(stdout, msgid, Value::from(result))
        }

        // ── bufname ───────────────────────────────────────────────────
        "bufname" => {
            let name = match fn_args.first() {
                None => app
                    .nvim_buffer_name(app.nvim_current_buffer_id())
                    .unwrap_or_default(),
                Some(Value::String(s)) => {
                    let s = s.as_str().unwrap_or("");
                    if s.is_empty() || s == "%" {
                        app.nvim_buffer_name(app.nvim_current_buffer_id())
                            .unwrap_or_default()
                    } else {
                        match app.nvim_buffer_id_for_name(s) {
                            Some(id) => app.nvim_buffer_name(id).unwrap_or_default(),
                            None => String::new(),
                        }
                    }
                }
                Some(Value::Integer(n)) => {
                    let id = n.as_u64().unwrap_or(0);
                    let cid = if id == 0 {
                        app.nvim_current_buffer_id()
                    } else {
                        id
                    };
                    app.nvim_buffer_name(cid).unwrap_or_default()
                }
                _ => String::new(),
            };
            ok(stdout, msgid, Value::from(name.as_str()))
        }

        // ── expand ────────────────────────────────────────────────────
        "expand" => {
            let expr = match fn_args.first() {
                Some(Value::String(s)) => s.as_str().unwrap_or("").to_owned(),
                _ => String::new(),
            };
            let result = expand_expr(app, &expr);
            ok(stdout, msgid, Value::from(result.as_str()))
        }

        // ── line ──────────────────────────────────────────────────────
        "line" => {
            let expr = match fn_args.first() {
                Some(Value::String(s)) => s.as_str().unwrap_or(".").to_owned(),
                _ => ".".to_owned(),
            };
            let rope = app.active_editor().buffer().rope();
            let result: i64 = match expr.as_str() {
                "." => {
                    let (row, _) = app.active_editor().cursor();
                    (row + 1) as i64
                }
                "$" => {
                    let n = rope.len_lines();
                    // vim: empty buffer has 1 line
                    n.max(1) as i64
                }
                // "v" → anchor row when in charwise Visual, else cursor row
                "v" => {
                    let ed = app.active_editor();
                    let row = if ed.vim_mode() == hjkl_engine::VimMode::Visual {
                        ed.visual_anchor().0
                    } else {
                        ed.cursor().0
                    };
                    (row + 1) as i64
                }
                _ => 0,
            };
            ok(stdout, msgid, Value::from(result))
        }

        // ── col ───────────────────────────────────────────────────────
        "col" => {
            let expr = match fn_args.first() {
                Some(Value::String(s)) => s.as_str().unwrap_or(".").to_owned(),
                _ => ".".to_owned(),
            };
            let (row, char_col) = app.active_editor().cursor();
            let rope = app.active_editor().buffer().rope();
            let result: i64 = match expr.as_str() {
                "." => (char_col + 1) as i64,
                "$" => {
                    // Length of the current line in chars + 1
                    let line = hjkl_buffer::rope_line_str(&rope, row);
                    (line.chars().count() + 1) as i64
                }
                // "v" → anchor char-col when in charwise Visual, else cursor col.
                // Matches the char-col convention used by col(".") throughout
                // this file (1-based char-col, NOT byte-col).
                "v" => {
                    let ed = app.active_editor();
                    let col = if ed.vim_mode() == hjkl_engine::VimMode::Visual {
                        ed.visual_anchor().1
                    } else {
                        char_col
                    };
                    (col + 1) as i64
                }
                _ => 0,
            };
            ok(stdout, msgid, Value::from(result))
        }

        // ── getpos ────────────────────────────────────────────────────
        // Returns nvim's 4-element [bufnum, lnum, col, off] form
        // (1-based lnum and col, bufnum=0, off=0).
        // Col follows the same char-col convention as col(".") above —
        // 1-based char index, NOT byte offset. Supported exprs:
        //   "."  → cursor
        //   "v"  → visual anchor when in charwise Visual; cursor otherwise
        //          (nvim fallback when not in visual)
        //   "'<" / "'>": last-visual-start / end — not tracked; returns cursor
        "getpos" => {
            let expr = match fn_args.first() {
                Some(Value::String(s)) => s.as_str().unwrap_or(".").to_owned(),
                _ => ".".to_owned(),
            };
            let ed = app.active_editor();
            let (cur_row, cur_col) = ed.cursor();
            let (lnum, col): (usize, usize) = match expr.as_str() {
                "v" => {
                    if ed.vim_mode() == hjkl_engine::VimMode::Visual {
                        ed.visual_anchor()
                    } else {
                        (cur_row, cur_col)
                    }
                }
                // "'<" and "'>" are not yet tracked; fall back to cursor
                // position as nvim does when no prior visual selection exists.
                _ => (cur_row, cur_col),
            };
            let pos = Value::Array(vec![
                Value::from(0i64),              // bufnum
                Value::from((lnum + 1) as i64), // 1-based row
                Value::from((col + 1) as i64),  // 1-based char-col
                Value::from(0i64),              // off
            ]);
            ok(stdout, msgid, pos)
        }

        _ => err(
            stdout,
            msgid,
            &format!("nvim_call_function: unsupported function: {fn_name}"),
        ),
    }
}

fn getreg(
    app: &crate::app::App,
    fn_args: &[Value],
    stdout: &mut impl Write,
    msgid: u32,
) -> Result<()> {
    let reg_name = match fn_args.first() {
        Some(Value::String(s)) => s.as_str().unwrap_or("\"").to_owned(),
        _ => "\"".to_owned(),
    };
    let reg_char = reg_name.chars().next().unwrap_or('"');
    let text = app
        .active_editor()
        .with_registers(|r| r.read(reg_char).map(|slot| slot.text.clone()))
        .unwrap_or_default();
    ok(stdout, msgid, Value::from(text.as_str()))
}

fn getqflist(app: &crate::app::App, stdout: &mut impl Write, msgid: u32) -> Result<()> {
    let entries: Vec<Value> = app
        .quickfix
        .entries()
        .iter()
        .map(|e| qf_entry_to_value(app, e))
        .collect();
    ok(stdout, msgid, Value::Array(entries))
}

fn getloclist(app: &crate::app::App, stdout: &mut impl Write, msgid: u32) -> Result<()> {
    // args[0] = window (ignored)
    let entries: Vec<Value> = app
        .loclist
        .entries()
        .iter()
        .map(|e| qf_entry_to_value(app, e))
        .collect();
    ok(stdout, msgid, Value::Array(entries))
}

fn setqflist(
    app: &mut crate::app::App,
    fn_args: &[Value],
    stdout: &mut impl Write,
    msgid: u32,
) -> Result<()> {
    // args[0] = list of dicts; optional args[1]=action, args[2]=what ignored
    let qf_entries = parse_qf_list(fn_args, 0, app);
    app.qf_push_history(crate::app::quickfix::QfWhich::Quickfix);
    app.quickfix.set(qf_entries);
    ok(stdout, msgid, Value::from(0i64))
}

fn setloclist(
    app: &mut crate::app::App,
    fn_args: &[Value],
    stdout: &mut impl Write,
    msgid: u32,
) -> Result<()> {
    // args[0] = window (ignored); args[1] = list of dicts
    let qf_entries = parse_qf_list(fn_args, 1, app);
    app.qf_push_history(crate::app::quickfix::QfWhich::Location);
    app.loclist.set(qf_entries);
    ok(stdout, msgid, Value::from(0i64))
}

/// Convert a `QfEntry` into the `Value::Map` dict that `getqflist` /
/// `getloclist` returns. Shape:
/// `{bufnr, lnum, col, text, valid}` (matches nvim wire semantics).
fn qf_entry_to_value(app: &crate::app::App, entry: &QfEntry) -> Value {
    let path_str = entry.path.to_string_lossy();
    let bufnr: i64 = if path_str.is_empty() {
        0
    } else {
        app.nvim_buffer_id_for_name(&path_str).unwrap_or(0) as i64
    };
    Value::Map(vec![
        (Value::from("bufnr"), Value::from(bufnr)),
        (Value::from("lnum"), Value::from((entry.row + 1) as i64)),
        (Value::from("col"), Value::from((entry.col + 1) as i64)),
        (Value::from("text"), Value::from(entry.message.as_str())),
        (Value::from("valid"), Value::from(1i64)),
    ])
}

/// Parse `fn_args[list_idx]` as a list of dicts and convert to `Vec<QfEntry>`.
/// Used by both `setqflist` and `setloclist`.
fn parse_qf_list(fn_args: &[Value], list_idx: usize, app: &crate::app::App) -> Vec<QfEntry> {
    let list = match fn_args.get(list_idx) {
        Some(Value::Array(arr)) => arr.as_slice(),
        _ => return Vec::new(),
    };

    list.iter()
        .filter_map(|v| {
            let map = match v {
                Value::Map(m) => m.as_slice(),
                _ => return None,
            };

            // path: from "filename" or "bufnr"
            let path = if let Some(Value::String(s)) = map_get(map, "filename") {
                PathBuf::from(s.as_str().unwrap_or(""))
            } else if let Some(Value::Integer(n)) = map_get(map, "bufnr") {
                let id = n.as_u64().unwrap_or(0);
                if id > 0 {
                    if let Some(name) = app.nvim_buffer_name(id) {
                        PathBuf::from(name)
                    } else {
                        PathBuf::new()
                    }
                } else {
                    PathBuf::new()
                }
            } else {
                PathBuf::new()
            };

            // row: lnum (1-based in dict) → 0-based; default 0. Clamp
            // negatives to 0 BEFORE the usize cast so a hostile lnum like -5
            // can't wrap into a huge row.
            let row = match map_get(map, "lnum") {
                Some(Value::Integer(n)) => {
                    (n.as_i64().unwrap_or(0).max(0) as usize).saturating_sub(1)
                }
                _ => 0,
            };

            // col: col (1-based in dict) → 0-based; default 0. Same clamp.
            let col = match map_get(map, "col") {
                Some(Value::Integer(n)) => {
                    (n.as_i64().unwrap_or(0).max(0) as usize).saturating_sub(1)
                }
                _ => 0,
            };

            // kind: "type" field — "W"->Warning, "I"->Info, "N"->Note, else Error
            let kind = match map_get(map, "type") {
                Some(Value::String(s)) => match s.as_str().unwrap_or("") {
                    "W" => QfKind::Warning,
                    "I" => QfKind::Info,
                    "N" => QfKind::Note,
                    _ => QfKind::Error,
                },
                _ => QfKind::Error,
            };

            // message: "text" field
            let message = match map_get(map, "text") {
                Some(Value::String(s)) => s.as_str().unwrap_or("").to_owned(),
                _ => String::new(),
            };

            Some(QfEntry {
                path,
                row,
                col,
                kind,
                message,
            })
        })
        .collect()
}

/// Expand a vimscript `%`-style filename expression against the current buffer.
fn expand_expr(app: &crate::app::App, expr: &str) -> String {
    // Resolve the current filename (use the stored path as-is first, then
    // fall back to the canonical name string used elsewhere).
    let filename = app.active().filename.clone();

    // Alternate file "#" — not tracked yet.
    if expr == "#" {
        return String::new();
    }

    let path: std::path::PathBuf = match &filename {
        Some(p) => p.clone(),
        None => {
            // Try via nvim_buffer_name which may have been set explicitly.
            let cur_id = app.nvim_current_buffer_id();
            match app.nvim_buffer_name(cur_id) {
                Some(s) if !s.is_empty() => PathBuf::from(s),
                _ => return String::new(),
            }
        }
    };

    match expr {
        "%" => path.to_string_lossy().into_owned(),
        "%:p" => {
            // Absolute path
            std::fs::canonicalize(&path)
                .unwrap_or_else(|_| {
                    if path.is_absolute() {
                        path.clone()
                    } else {
                        std::env::current_dir().map_or_else(|_| path.clone(), |d| d.join(&path))
                    }
                })
                .to_string_lossy()
                .into_owned()
        }
        "%:t" => path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default(),
        "%:h" => path.parent().map_or_else(
            || ".".to_owned(),
            |p| {
                let s = p.to_string_lossy();
                if s.is_empty() {
                    ".".to_owned()
                } else {
                    s.into_owned()
                }
            },
        ),
        "%:e" => path
            .extension()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default(),
        "%:r" => {
            // Remove the final extension — but only from the last path
            // component, and never a leading dot (a dotfile like `.bashrc`
            // has no extension). A dot inside a directory name, e.g.
            // `foo.bar/baz`, must be left untouched.
            let s = path.to_string_lossy();
            let file_start = s.rfind(std::path::is_separator).map_or(0, |i| i + 1);
            match s[file_start..].rfind('.') {
                // Dot strictly after the component start (relative index > 0).
                Some(rel) if rel > 0 => s[..file_start + rel].to_owned(),
                _ => s.into_owned(),
            }
        }
        _ => String::new(),
    }
}
