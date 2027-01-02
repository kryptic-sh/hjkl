//! `hjkl --nvim-api` — msgpack-rpc server over stdin/stdout speaking the nvim
//! wire protocol. Phase 3 of issue #26.
//!
//! Wire format (msgpack-rpc spec):
//! - Request:      `[0, msgid: u32, method: String, params: Array]`
//! - Response:     `[1, msgid: u32, error: Value|Nil, result: Value|Nil]`
//! - Notification: `[2, method: String, params: Array]`
//!
//! Messages are framed as msgpack values with no additional length-prefix.
//! The server reads requests off stdin in a loop; responses are written to
//! stdout and flushed after each one.
//!
//! ## Buffer/window/tabpage ext-type handles
//!
//! nvim-rs expects handles as `Value::Ext(tag, bytes)` — [`BUFFER_EXT`],
//! [`WINDOW_EXT`], and [`TABPAGE_EXT`]. The payload is the msgpack encoding of
//! the id integer itself, so id 1 is a positive fixint (0x01).
//!
//! [`BUFFER_EXT`]: wire::BUFFER_EXT
//! [`WINDOW_EXT`]: wire::WINDOW_EXT
//! [`TABPAGE_EXT`]: wire::TABPAGE_EXT
//!
//! Buffer ids start at 1 and increment; a Nil, missing, or 0 handle means the
//! current buffer. Window and tabpage ids are 0-based indices into the window
//! table and tab list respectively, so 0 is a real id there and only
//! Nil/missing selects the current one.
//!
//! ## Supported methods
//!
//! The arms of the dispatch `match`. `docs/embed-rpc.md` has the conventions
//! and where they differ from nvim.

mod buffer;
mod coords;
mod functions;
mod input;
mod keymap;
mod options;
mod params;
mod server;
mod tabpage;
mod vars;
mod window;
mod wire;

use std::io::Write;

use anyhow::Result;
use hjkl_vim::VimEditorExt;
use rmpv::Value;

use crate::non_tty::settle;

pub use server::run;

use functions::{
    expand_expr,
    parse_qf_list,
    qf_entry_to_value,
};
use options::coerce_option_display;
use params::{
    as_array,
    param_str,
};
use wire::{
    buf_handle,
    err,
    ok,
    tab_handle,
    win_handle,
};

// ── method dispatch ───────────────────────────────────────────────────────────

fn dispatch(
    app: &mut crate::app::App,
    should_quit: &mut bool,
    method: &str,
    params: &Value,
    stdout: &mut impl Write,
    msgid: u32,
) -> Result<()> {
    match method {
        // ── buffer/window handle accessors ────────────────────────────────────
        "nvim_get_current_buf" => ok(stdout, msgid, buf_handle(app.nvim_current_buffer_id())),
        "nvim_list_bufs" => buffer::list_bufs(app, stdout, msgid),
        "nvim_set_current_buf" => buffer::set_current_buf(app, params, stdout, msgid),
        "nvim_create_buf" => buffer::create_buf(app, stdout, msgid),
        "nvim_buf_get_name" => buffer::get_name(app, params, stdout, msgid),
        "nvim_buf_set_name" => buffer::set_name(app, params, stdout, msgid),
        "nvim_get_current_win" => ok(stdout, msgid, win_handle(app.nvim_current_window_id())),
        "nvim_list_wins" => window::list_wins(app, stdout, msgid),
        "nvim_set_current_win" => window::set_current_win(app, params, stdout, msgid),
        "nvim_win_get_buf" => window::get_buf(app, params, stdout, msgid),
        "nvim_win_set_buf" => window::set_buf(app, params, stdout, msgid),
        "nvim_win_close" => window::close(app, params, stdout, msgid),

        // ── buffer line mutations ─────────────────────────────────────────────
        "nvim_buf_set_lines" => buffer::set_lines(app, params, stdout, msgid),
        "nvim_buf_get_lines" => buffer::get_lines(app, params, stdout, msgid),

        // ── cursor ────────────────────────────────────────────────────────────
        "nvim_win_set_cursor" => window::set_cursor(app, params, stdout, msgid),
        "nvim_win_get_cursor" => window::get_cursor(app, params, stdout, msgid),

        // ── input ─────────────────────────────────────────────────────────────
        "nvim_input" => input::input(app, should_quit, params, stdout, msgid),

        // ── ex command ────────────────────────────────────────────────────────
        "nvim_command" => input::command(app, should_quit, params, stdout, msgid),

        // ── mode ──────────────────────────────────────────────────────────────
        "nvim_get_mode" => input::get_mode(app, stdout, msgid),

        // ── vimscript functions via nvim_call_function ────────────────────────
        "nvim_call_function" => {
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
                // ── getreg ────────────────────────────────────────────────────
                "getreg" => {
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

                // ── getqflist ─────────────────────────────────────────────────
                "getqflist" => {
                    let entries: Vec<Value> = app
                        .quickfix
                        .entries()
                        .iter()
                        .map(|e| qf_entry_to_value(app, e))
                        .collect();
                    ok(stdout, msgid, Value::Array(entries))
                }

                // ── getloclist ────────────────────────────────────────────────
                "getloclist" => {
                    // args[0] = window (ignored)
                    let entries: Vec<Value> = app
                        .loclist
                        .entries()
                        .iter()
                        .map(|e| qf_entry_to_value(app, e))
                        .collect();
                    ok(stdout, msgid, Value::Array(entries))
                }

                // ── setqflist ─────────────────────────────────────────────────
                "setqflist" => {
                    // args[0] = list of dicts; optional args[1]=action, args[2]=what ignored
                    let qf_entries = parse_qf_list(fn_args, 0, app);
                    app.qf_push_history(crate::app::quickfix::QfWhich::Quickfix);
                    app.quickfix.set(qf_entries);
                    ok(stdout, msgid, Value::from(0i64))
                }

                // ── setloclist ────────────────────────────────────────────────
                "setloclist" => {
                    // args[0] = window (ignored); args[1] = list of dicts
                    let qf_entries = parse_qf_list(fn_args, 1, app);
                    app.qf_push_history(crate::app::quickfix::QfWhich::Location);
                    app.loclist.set(qf_entries);
                    ok(stdout, msgid, Value::from(0i64))
                }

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

        // ── tabpage API ───────────────────────────────────────────────────────
        "nvim_list_tabpages" => tabpage::list_tabpages(app, stdout, msgid),
        "nvim_get_current_tabpage" => ok(stdout, msgid, tab_handle(app.active_tab as u64)),
        "nvim_set_current_tabpage" => tabpage::set_current_tabpage(app, params, stdout, msgid),
        "nvim_tabpage_list_wins" => tabpage::list_wins(app, params, stdout, msgid),
        "nvim_tabpage_is_valid" => tabpage::is_valid(app, params, stdout, msgid),

        // ── buffer line count / current line / byte-range text ────────────────
        "nvim_buf_line_count" => buffer::line_count(app, params, stdout, msgid),
        "nvim_get_current_line" => buffer::get_current_line(app, stdout, msgid),
        "nvim_set_current_line" => buffer::set_current_line(app, params, stdout, msgid),
        "nvim_buf_get_text" => buffer::get_text(app, params, stdout, msgid),
        "nvim_buf_set_text" => buffer::set_text(app, params, stdout, msgid),

        // ── window size accessors / mutators ──────────────────────────────────
        "nvim_win_get_height" => window::get_height(app, params, stdout, msgid),
        "nvim_win_get_width" => window::get_width(app, params, stdout, msgid),
        "nvim_win_set_height" => window::set_height(app, params, stdout, msgid),
        "nvim_win_set_width" => window::set_width(app, params, stdout, msgid),

        // ── option get / set ──────────────────────────────────────────────────
        "nvim_get_option_value" => {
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

        "nvim_set_option_value" => {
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

        // ── global variable store (g:) ────────────────────────────────────────
        "nvim_set_var" => vars::set_var(app, params, stdout, msgid),
        "nvim_get_var" => vars::get_var(app, params, stdout, msgid),
        "nvim_del_var" => vars::del_var(app, params, stdout, msgid),

        // ── buffer-local variable store (b:) ──────────────────────────────────
        "nvim_buf_set_var" => vars::buf_set_var(app, params, stdout, msgid),
        "nvim_buf_get_var" => vars::buf_get_var(app, params, stdout, msgid),
        "nvim_buf_del_var" => vars::buf_del_var(app, params, stdout, msgid),

        // ── window-local variable store (w:) ──────────────────────────────────
        "nvim_win_set_var" => vars::win_set_var(app, params, stdout, msgid),
        "nvim_win_get_var" => vars::win_get_var(app, params, stdout, msgid),
        "nvim_win_del_var" => vars::win_del_var(app, params, stdout, msgid),

        // ── keymap API ────────────────────────────────────────────────────────
        "nvim_set_keymap" => keymap::set_keymap(app, params, stdout, msgid),
        "nvim_del_keymap" => keymap::del_keymap(app, params, stdout, msgid),
        "nvim_replace_termcodes" => input::nvim_replace_termcodes(params, stdout, msgid),
        "nvim_feedkeys" => input::feedkeys(app, should_quit, params, stdout, msgid),
        "nvim_exec2" => input::exec2(app, should_quit, params, stdout, msgid),

        // ── synchronisation barrier ───────────────────────────────────────────
        // The oracle calls `nvim.command("echo 1")` as a barrier. Handle it.
        _ => err(stdout, msgid, &format!("method not implemented: {method}")),
    }
}

#[cfg(test)]
mod tests;
