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
use rmpv::Value;

pub use server::run;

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
        "nvim_call_function" => functions::call_function(app, params, stdout, msgid),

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
        "nvim_get_option_value" => options::get_option_value(app, params, stdout, msgid),
        "nvim_set_option_value" => options::set_option_value(app, params, stdout, msgid),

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
