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
mod options;
mod params;
mod server;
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
use input::{
    mode_code,
    replace_termcodes,
};
use options::coerce_option_display;
use params::{
    as_array,
    map_get,
    param_buf,
    param_str,
    param_tabpage,
    param_win,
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
        "nvim_input" => {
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

        // ── ex command ────────────────────────────────────────────────────────
        "nvim_command" => {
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

        // ── mode ──────────────────────────────────────────────────────────────
        "nvim_get_mode" => {
            let code = mode_code(app.active_editor());
            // Returns Map: {mode: str, blocking: false}
            let map = Value::Map(vec![
                (Value::from("mode"), Value::from(code)),
                (Value::from("blocking"), Value::Boolean(false)),
            ]);
            ok(stdout, msgid, map)
        }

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
        "nvim_list_tabpages" => {
            let handles: Vec<Value> = (0..app.tabs.len() as u64).map(tab_handle).collect();
            ok(stdout, msgid, Value::Array(handles))
        }

        "nvim_get_current_tabpage" => ok(stdout, msgid, tab_handle(app.active_tab as u64)),

        "nvim_set_current_tabpage" => {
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

        "nvim_tabpage_list_wins" => {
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

        "nvim_tabpage_is_valid" => {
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
        "nvim_set_var" => {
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

        "nvim_get_var" => {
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

        "nvim_del_var" => {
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

        // ── buffer-local variable store (b:) ──────────────────────────────────
        "nvim_buf_set_var" => {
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

        "nvim_buf_get_var" => {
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

        "nvim_buf_del_var" => {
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

        // ── window-local variable store (w:) ──────────────────────────────────
        "nvim_win_set_var" => {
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

        "nvim_win_get_var" => {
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

        "nvim_win_del_var" => {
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

        // ── keymap API ────────────────────────────────────────────────────────
        "nvim_set_keymap" => {
            // nvim_set_keymap(mode: string, lhs: string, rhs: string, opts: dict|nil)
            //
            // Maps the nvim single-char mode to the hjkl ex-command prefix,
            // then calls dispatch_ex_from("{prefix}{noremap|map} {lhs} {rhs}",
            // Origin::Rpc).
            //
            // Mode character → prefix mapping (confirmed from keymap.rs parse_mode_groups):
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

        "nvim_del_keymap" => {
            // nvim_del_keymap(mode: string, lhs: string)
            // Builds "{prefix}unmap {lhs}" and dispatches it.
            // Mode → unmap prefix mapping (from keymap.rs parse_mode_groups):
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

        "nvim_replace_termcodes" => {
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

        "nvim_feedkeys" => {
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

        "nvim_exec2" => {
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

        // ── synchronisation barrier ───────────────────────────────────────────
        // The oracle calls `nvim.command("echo 1")` as a barrier. Handle it.
        _ => err(stdout, msgid, &format!("method not implemented: {method}")),
    }
}

#[cfg(test)]
mod tests;
