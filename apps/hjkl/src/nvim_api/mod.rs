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
//! Buffer ids start at 1 and increment; a Nil, missing, or 0 handle means the
//! current buffer. Window and tabpage ids are 0-based indices into the window
//! table and tab list respectively, so 0 is a real id there and only
//! Nil/missing selects the current one.
//!
//! ## Supported methods
//!
//! The arms of the dispatch `match`. `docs/embed-rpc.md` has the conventions
//! and where they differ from nvim.

use std::io::{
    Read,
    Write,
};
use std::path::PathBuf;

use anyhow::Result;
use hjkl_buffer::View;
use hjkl_engine::{
    Host,
    VimMode,
};
use hjkl_quickfix::{
    QfEntry,
    QfKind,
};
use hjkl_vim::VimEditorExt;
use rmpv::Value;

use crate::host::TuiHost;

// ── ext-type tags (nvim wire protocol) ────────────────────────────────────────
const BUFFER_EXT: i8 = 0;
const WINDOW_EXT: i8 = 1;
const TABPAGE_EXT: i8 = 2;

/// Maximum bytes the msgpack-RPC reader will accept in a single message.
/// Matching the JSON-RPC line cap, oversized messages close the RPC session.
const MAX_MSG_SIZE: u64 = 64 * 1024 * 1024; // 64 MiB

/// Encode a u64 id as the minimal msgpack bytes for the ext payload.
/// nvim uses a fixint 1 (0x01) as the buffer/window id in practice.
fn encode_id(id: u64) -> Vec<u8> {
    let mut buf = Vec::new();
    rmpv::encode::write_value(&mut buf, &Value::from(id)).expect("encode ext id");
    buf
}

fn buf_handle(id: u64) -> Value {
    Value::Ext(BUFFER_EXT, encode_id(id))
}

/// Decode a `Value::Ext(BUFFER_EXT, bytes)` back to a buffer id.
/// If the param is missing, Nil, or decodes to 0, returns `None` (caller
/// substitutes the current buffer id).
fn param_buf(params: &[Value], idx: usize) -> std::result::Result<Option<u64>, String> {
    match params.get(idx) {
        None | Some(Value::Nil) => Ok(None),
        Some(Value::Ext(tag, bytes)) if *tag == BUFFER_EXT => {
            let mut cursor = std::io::Cursor::new(bytes.as_slice());
            match rmpv::decode::read_value(&mut cursor) {
                Ok(inner) => {
                    let id = inner.as_u64().unwrap_or(0);
                    Ok(if id == 0 { None } else { Some(id) })
                }
                Err(e) => Err(format!("invalid buffer handle encoding: {e}")),
            }
        }
        Some(Value::Integer(n)) => {
            // Some clients send a raw integer 0 meaning "current".
            let id = n.as_u64().unwrap_or(0);
            Ok(if id == 0 { None } else { Some(id) })
        }
        Some(other) => Err(format!(
            "params[{idx}] must be buffer handle, got {other:?}"
        )),
    }
}

fn win_handle(id: u64) -> Value {
    Value::Ext(WINDOW_EXT, encode_id(id))
}

/// Decode a `Value::Ext(WINDOW_EXT, bytes)` back to a window id.
/// Missing or Nil => returns `None` (caller substitutes the current window).
/// Unlike buffers, window id=0 is a valid real window (first window), so we
/// do NOT remap 0 to None.
fn param_win(params: &[Value], idx: usize) -> std::result::Result<Option<u64>, String> {
    match params.get(idx) {
        None | Some(Value::Nil) => Ok(None),
        Some(Value::Ext(tag, bytes)) if *tag == WINDOW_EXT => {
            let mut cursor = std::io::Cursor::new(bytes.as_slice());
            match rmpv::decode::read_value(&mut cursor) {
                Ok(inner) => Ok(Some(inner.as_u64().unwrap_or(0))),
                Err(e) => Err(format!("invalid window handle encoding: {e}")),
            }
        }
        Some(Value::Integer(n)) => {
            // Raw integer window id (some clients send these).
            Ok(Some(n.as_u64().unwrap_or(0)))
        }
        Some(other) => Err(format!(
            "params[{idx}] must be window handle, got {other:?}"
        )),
    }
}

fn tab_handle(id: u64) -> Value {
    Value::Ext(TABPAGE_EXT, encode_id(id))
}

/// Decode a `Value::Ext(TABPAGE_EXT, bytes)` back to a tabpage index.
/// Missing or Nil => returns `None` (caller substitutes `app.active_tab`).
fn param_tabpage(params: &[Value], idx: usize) -> std::result::Result<Option<u64>, String> {
    match params.get(idx) {
        None | Some(Value::Nil) => Ok(None),
        Some(Value::Ext(tag, bytes)) if *tag == TABPAGE_EXT => {
            let mut cursor = std::io::Cursor::new(bytes.as_slice());
            match rmpv::decode::read_value(&mut cursor) {
                Ok(inner) => Ok(Some(inner.as_u64().unwrap_or(0))),
                Err(e) => Err(format!("invalid tabpage handle encoding: {e}")),
            }
        }
        Some(Value::Integer(n)) => Ok(Some(n.as_u64().unwrap_or(0))),
        Some(other) => Err(format!(
            "params[{idx}] must be tabpage handle, got {other:?}"
        )),
    }
}

// ── I/O helpers ───────────────────────────────────────────────────────────────

fn write_response(stdout: &mut impl Write, msgid: u32, error: Value, result: Value) -> Result<()> {
    let msg = Value::Array(vec![
        Value::from(1u64), // response type
        Value::from(msgid as u64),
        error,
        result,
    ]);
    rmpv::encode::write_value(stdout, &msg)?;
    stdout.flush()?;
    Ok(())
}

fn ok(stdout: &mut impl Write, msgid: u32, result: Value) -> Result<()> {
    write_response(stdout, msgid, Value::Nil, result)
}

fn err(stdout: &mut impl Write, msgid: u32, msg: &str) -> Result<()> {
    write_response(
        stdout,
        msgid,
        Value::Array(vec![
            Value::from(0i64), // nvim error type: generic
            Value::from(msg),
        ]),
        Value::Nil,
    )
}

// ── App construction ──────────────────────────────────────────────────────────

fn build_app(first_file: Option<PathBuf>) -> anyhow::Result<crate::app::App> {
    use crate::app::STATUS_LINE_HEIGHT;
    // View-pane height = total terminal height minus the 1-row status line.
    const HEADLESS_W: u16 = 80;
    const HEADLESS_TERMINAL_H: u16 = 24;
    let buf_h = HEADLESS_TERMINAL_H.saturating_sub(STATUS_LINE_HEIGHT);

    let mut app = crate::app::App::new_non_interactive(first_file)?;
    {
        // Set the initial window editor's viewport (created by App::new's
        // reconcile_window_editors() call above). `make_view_editor` (#151
        // Stage 2b) seeds every LATER window from the focused window's
        // current dims rather than the real terminal size — there is none
        // in headless mode — so setting it here once is enough to propagate
        // to every subsequent split.
        let vp = app.active_editor_mut().host_mut().viewport_mut();
        vp.width = HEADLESS_W;
        vp.height = buf_h;
    }
    Ok(app)
}

// ── headless window-geometry helpers ──────────────────────────────────────────

use hjkl_layout::{
    LayoutRect,
    SplitDir,
};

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

// ── settle helper ─────────────────────────────────────────────────────────────

fn settle(app: &mut crate::app::App) {
    app.reconcile_window_editors();
    if app.pending_recompute {
        app.pending_recompute = false;
        app.recompute_and_install();
    }
}

// ── Parameter extractors ──────────────────────────────────────────────────────

/// Get params as a slice.
fn as_array(params: &Value) -> std::result::Result<&[Value], String> {
    match params {
        Value::Array(v) => Ok(v.as_slice()),
        _ => Err("params must be an array".to_string()),
    }
}

fn param_i64(params: &[Value], idx: usize) -> std::result::Result<i64, String> {
    match params.get(idx) {
        Some(Value::Integer(n)) => n
            .as_i64()
            .ok_or_else(|| format!("params[{idx}] out of i64 range")),
        Some(other) => Err(format!("params[{idx}] must be integer, got {other:?}")),
        None => Err(format!("params[{idx}] missing")),
    }
}

fn param_bool(params: &[Value], idx: usize) -> std::result::Result<bool, String> {
    match params.get(idx) {
        Some(Value::Boolean(b)) => Ok(*b),
        Some(_) | None => Ok(false), // nvim-rs often sends Nil for the strict flag
    }
}

fn param_str(params: &[Value], idx: usize) -> std::result::Result<String, String> {
    match params.get(idx) {
        Some(Value::String(s)) => s
            .as_str()
            .map(|s| s.to_owned())
            .ok_or_else(|| format!("params[{idx}] not valid UTF-8")),
        Some(other) => Err(format!("params[{idx}] must be string, got {other:?}")),
        None => Err(format!("params[{idx}] missing")),
    }
}

fn param_string_array(params: &[Value], idx: usize) -> std::result::Result<Vec<String>, String> {
    match params.get(idx) {
        Some(Value::Array(arr)) => arr
            .iter()
            .enumerate()
            .map(|(i, v)| match v {
                Value::String(s) => s
                    .as_str()
                    .map(|s| s.to_owned())
                    .ok_or_else(|| format!("params[{idx}][{i}] not valid UTF-8")),
                other => Err(format!("params[{idx}][{i}] must be string, got {other:?}")),
            })
            .collect(),
        Some(other) => Err(format!("params[{idx}] must be array, got {other:?}")),
        None => Err(format!("params[{idx}] missing")),
    }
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

fn validation_err(stdout: &mut impl Write, msgid: u32, msg: &str) -> Result<()> {
    write_response(
        stdout,
        msgid,
        Value::Array(vec![Value::from(1i64), Value::from(msg)]),
        Value::Nil,
    )
}

// ── buffer coordinate helpers ─────────────────────────────────────────────────

/// Resolve nvim-style [start, end) line indices. Unlike text rows, line
/// endpoints may equal `line_count`; negative indices use `line_count + index + 1`.
fn resolve_line_range(
    line_count: usize,
    start: i64,
    end: i64,
    strict: bool,
) -> std::result::Result<(usize, usize), String> {
    let n = i64::try_from(line_count).unwrap_or(i64::MAX);
    let resolve = |index: i64| {
        if index < 0 {
            n.saturating_add(index).saturating_add(1)
        } else {
            index
        }
    };
    let s_resolved = resolve(start);
    let e_resolved = resolve(end);
    let s_oob = s_resolved < 0 || s_resolved > n;
    let e_oob = e_resolved < 0 || e_resolved > n;
    if strict && (s_oob || e_oob) {
        return Err("Index out of bounds".to_string());
    }

    let s = s_resolved.clamp(0, n) as usize;
    let e = e_resolved.clamp(0, n) as usize;
    if s > e {
        return Err(format!(
            "line range out of order: start={start} end={end} (resolved {s}..{e})"
        ));
    }
    Ok((s, e))
}

/// Resolve a text row. Text rows select concrete lines, so their valid range is
/// `[0, line_count - 1]` and their negative form is `line_count + row`.
fn resolve_text_row(line_count: usize, row: i64) -> Option<usize> {
    let n = i64::try_from(line_count).unwrap_or(i64::MAX);
    let resolved = if row < 0 { n.saturating_add(row) } else { row };
    (0..n).contains(&resolved).then_some(resolved as usize)
}

/// Resolve a text byte column. Negative columns count from the line end, where
/// `-1` is EOL. Getters clamp; setters reject the `None` result.
fn resolve_text_col(line_len: usize, col: i64, clamp: bool) -> Option<usize> {
    let len = i64::try_from(line_len).unwrap_or(i64::MAX);
    let resolved = if col < 0 {
        len.saturating_add(col).saturating_add(1)
    } else {
        col
    };
    if clamp {
        Some(resolved.clamp(0, len) as usize)
    } else {
        (0..=len).contains(&resolved).then_some(resolved as usize)
    }
}

/// Convert an nvim byte-col into a char-col for `line`.
///
/// Clamps to the line's byte length, then snaps DOWN to the nearest UTF-8
/// char boundary — a client-supplied col landing mid-character must not
/// panic the slice below (RPC input is untrusted).
fn byte_col_to_char_col(line: &str, col: i64) -> usize {
    let mut byte_offset = (col as usize).min(line.len());
    while byte_offset > 0 && !line.is_char_boundary(byte_offset) {
        byte_offset -= 1;
    }
    line[..byte_offset].chars().count()
}

/// Splice rows `[s, e)` out of `rope` and replace them with `new_lines`,
/// preserving the exact bytes of every row outside the range (CRLF-safe).
///
/// The span is computed from ropey's native `line_to_byte(s)` /
/// `line_to_byte(e)` offsets — never from `rope_line_str` lengths — so a CRLF
/// row's trailing `\r` is not round-tripped through `rope_line_str` +
/// `join("\n")` and reparsed as a line break. New lines are joined with `\n`
/// (LF): hjkl tracks no fileformat, so LF separators for the inserted rows are
/// the accepted behaviour while the `\r\n` of untouched rows survives
/// byte-for-byte.
fn splice_rows(rope: &ropey::Rope, s: usize, e: usize, new_lines: &[String]) -> String {
    let line_count = rope.len_lines();
    let joined = new_lines.join("\n");
    // The byte span `[line_to_byte(s), line_to_byte(e))` covers rows `s..e`
    // *and* their separators, so the junction separators must be re-added
    // explicitly (or not, for a pure delete).
    let start_byte = rope.line_to_byte(s);
    let end_byte = rope.line_to_byte(e);
    // `s == line_count` means the prefix is the whole buffer (whose final row
    // has no trailing separator), so inserting there needs a leading `\n`.
    // `e < line_count` means rows remain after the range, so the last new row
    // needs a trailing `\n` to separate it from row `e`.
    let need_leading = !joined.is_empty() && s == line_count;
    let need_trailing = !joined.is_empty() && e < line_count;
    let with = format!(
        "{}{}{}",
        if need_leading { "\n" } else { "" },
        joined,
        if need_trailing { "\n" } else { "" },
    );
    let full = rope.to_string();
    format!("{}{}{}", &full[..start_byte], with, &full[end_byte..])
}

// ── nvim_call_function helpers ────────────────────────────────────────────────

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

/// Extract a value from a `Value::Map` by string key.
fn map_get<'a>(map: &'a [(Value, Value)], key: &str) -> Option<&'a Value> {
    map.iter().find_map(|(k, v)| {
        if let Value::String(s) = k
            && s.as_str() == Some(key)
        {
            return Some(v);
        }
        None
    })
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

// ── option coercion ───────────────────────────────────────────────────────────

/// Coerce a `:set`-style display string to the native nvim `Value` type.
///
/// Rules:
/// - `"on"`  → `Value::Boolean(true)`
/// - `"off"` → `Value::Boolean(false)`
/// - All-digit string (optionally with a leading `-`) → `Value::Integer`
/// - Starts and ends with `"` → strip the outer quotes → `Value::String`
/// - Otherwise → `Value::String` (the string as-is)
fn coerce_option_display(display: &str) -> Value {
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
fn replace_termcodes(src: &str) -> String {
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

        "nvim_list_bufs" => {
            let handles: Vec<Value> = app.nvim_buffer_ids().into_iter().map(buf_handle).collect();
            ok(stdout, msgid, Value::Array(handles))
        }

        "nvim_set_current_buf" => {
            let p = match as_array(params) {
                Ok(p) => p,
                Err(e) => return err(stdout, msgid, &e),
            };
            match param_buf(p, 0) {
                // The current buffer is current already, a dock's included.
                Ok(None) => ok(stdout, msgid, Value::Nil),
                // A dock's or the command-line window's buffer is shown nowhere
                // else.
                Ok(Some(id)) => match app
                    .nvim_slot_index_for_buffer(id)
                    .filter(|&i| !app.slot_is_special(i))
                {
                    Some(i) => {
                        app.switch_to(i);
                        app.sync_after_engine_mutation();
                        settle(app);
                        ok(stdout, msgid, Value::Nil)
                    }
                    None => err(stdout, msgid, "invalid buffer id"),
                },
                Err(e) => err(stdout, msgid, &e),
            }
        }

        "nvim_create_buf" => {
            // nvim_create_buf(listed: bool, scratch: bool) — both ignored for now.
            let new_id = app.nvim_create_buffer();
            ok(stdout, msgid, buf_handle(new_id))
        }

        "nvim_buf_get_name" => {
            let p = match as_array(params) {
                Ok(p) => p,
                Err(e) => return err(stdout, msgid, &e),
            };
            let id = match param_buf(p, 0) {
                Ok(Some(id)) => id,
                Ok(None) => app.nvim_current_buffer_id(),
                Err(e) => return err(stdout, msgid, &e),
            };
            let name = app.nvim_buffer_name(id).unwrap_or_default();
            ok(stdout, msgid, Value::from(name.as_str()))
        }

        "nvim_buf_set_name" => {
            let p = match as_array(params) {
                Ok(p) => p,
                Err(e) => return err(stdout, msgid, &e),
            };
            let id = match param_buf(p, 0) {
                Ok(Some(id)) => id,
                Ok(None) => app.nvim_current_buffer_id(),
                Err(e) => return err(stdout, msgid, &e),
            };
            let name = match param_str(p, 1) {
                Ok(s) => s,
                Err(e) => return err(stdout, msgid, &e),
            };
            app.nvim_set_buffer_name(id, &name);
            ok(stdout, msgid, Value::Nil)
        }

        "nvim_get_current_win" => ok(stdout, msgid, win_handle(app.nvim_current_window_id())),

        "nvim_list_wins" => {
            let handles: Vec<Value> = app.nvim_window_ids().into_iter().map(win_handle).collect();
            ok(stdout, msgid, Value::Array(handles))
        }

        "nvim_set_current_win" => {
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

        "nvim_win_get_buf" => {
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

        "nvim_win_set_buf" => {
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

        "nvim_win_close" => {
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

        // ── buffer line mutations ─────────────────────────────────────────────
        "nvim_buf_set_lines" => {
            // nvim_buf_set_lines(buf, start, end, strict, lines)
            // params[0]=buf handle, [1]=start, [2]=end, [3]=strict, [4]=replacement lines
            let p = match as_array(params) {
                Ok(p) => p,
                Err(e) => return err(stdout, msgid, &e),
            };
            let buf_id = match param_buf(p, 0) {
                Ok(Some(id)) => id,
                Ok(None) => app.nvim_current_buffer_id(),
                Err(e) => return err(stdout, msgid, &e),
            };
            // param index: buf=0, start=1, end=2, strict=3, lines=4
            let start = match param_i64(p, 1) {
                Ok(v) => v,
                Err(e) => return err(stdout, msgid, &e),
            };
            let end = match param_i64(p, 2) {
                Ok(v) => v,
                Err(e) => return err(stdout, msgid, &e),
            };
            let strict = param_bool(p, 3).unwrap_or(false);
            let new_lines = match param_string_array(p, 4) {
                Ok(v) => v,
                Err(e) => return err(stdout, msgid, &e),
            };

            let current_id = app.nvim_current_buffer_id();
            if buf_id == current_id {
                // Fast path: operate on the active editor (oracle-parity path).
                let rope = app.active_editor().buffer().rope();
                let line_count = rope.len_lines();
                let (s, e) = match resolve_line_range(line_count, start, end, strict) {
                    Ok(r) => r,
                    Err(msg) if msg == "Index out of bounds" => {
                        return validation_err(stdout, msgid, &msg);
                    }
                    Err(msg) => return err(stdout, msgid, &msg),
                };

                // Splice the row range at the ROPE byte level, not through
                // `rope_line_str` + `join("\n")`: that round-trip reparses a
                // CRLF row's trailing `\r` as a line break (dropping the `\r`
                // and spawning a phantom empty row). `splice_rows` keeps the
                // untouched rows byte-exact.
                let content = splice_rows(&rope, s, e, &new_lines);
                app.active_editor_mut().set_content(&content);
                // Apply modeline overrides so oracle cases that embed a `vim:`
                // marker see the same options that a real file-open would apply.
                {
                    let mut opts = app.active_editor().current_options();
                    if opts.modeline {
                        let scan_depth = opts.modelines as usize;
                        hjkl_app::modeline::overlay_modeline_for_content(
                            &mut opts, &content, scan_depth,
                        );
                        app.active_editor_mut().apply_options(&opts);
                    }
                }
            } else {
                // Non-current buffer: operate on the slot's own editor.
                let rope = match app.nvim_slot(buf_id) {
                    Some(ed) => ed.buffer().rope(),
                    None => return err(stdout, msgid, "invalid buffer id"),
                };
                let line_count = rope.len_lines();
                let (s, e) = match resolve_line_range(line_count, start, end, strict) {
                    Ok(r) => r,
                    Err(msg) if msg == "Index out of bounds" => {
                        return validation_err(stdout, msgid, &msg);
                    }
                    Err(msg) => return err(stdout, msgid, &msg),
                };

                let content = splice_rows(&rope, s, e, &new_lines);
                match app.nvim_slot_mut(buf_id) {
                    Some(ed) => ed.set_content(&content),
                    None => return err(stdout, msgid, "invalid buffer id"),
                }
            }
            // Settle drains `set_content`'s content-reset queue into the syntax
            // layer, tells the LSP and clears the dirty flag — the same
            // per-slot pipeline every other edit path uses (audit R2, fix 1).
            app.settle();
            settle(app);
            ok(stdout, msgid, Value::Nil)
        }

        "nvim_buf_get_lines" => {
            // nvim_buf_get_lines(buf, start, end, strict)
            let p = match as_array(params) {
                Ok(p) => p,
                Err(e) => return err(stdout, msgid, &e),
            };
            let buf_id = match param_buf(p, 0) {
                Ok(Some(id)) => id,
                Ok(None) => app.nvim_current_buffer_id(),
                Err(e) => return err(stdout, msgid, &e),
            };
            let start = match param_i64(p, 1) {
                Ok(v) => v,
                Err(e) => return err(stdout, msgid, &e),
            };
            let end = match param_i64(p, 2) {
                Ok(v) => v,
                Err(e) => return err(stdout, msgid, &e),
            };
            let strict = param_bool(p, 3).unwrap_or(false);

            let current_id = app.nvim_current_buffer_id();
            let rope = if buf_id == current_id {
                app.active_editor().buffer().rope()
            } else {
                match app.nvim_slot(buf_id) {
                    Some(ed) => ed.buffer().rope(),
                    None => return err(stdout, msgid, "invalid buffer id"),
                }
            };
            let line_count = rope.len_lines();
            let (s, e) = match resolve_line_range(line_count, start, end, strict) {
                Ok(r) => r,
                Err(msg) if msg == "Index out of bounds" => {
                    return validation_err(stdout, msgid, &msg);
                }
                Err(msg) => return err(stdout, msgid, &msg),
            };
            let result: Vec<Value> = (s..e)
                .map(|i| Value::from(hjkl_buffer::rope_line_str(&rope, i)))
                .collect();
            ok(stdout, msgid, Value::Array(result))
        }

        // ── cursor ────────────────────────────────────────────────────────────
        "nvim_win_set_cursor" => {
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

        "nvim_win_get_cursor" => {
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
            let len = keys.len() as i64;
            let inputs = hjkl_engine::decode_macro(&keys);
            for input in inputs {
                hjkl_vim::dispatch_input(app.active_editor_mut(), input);
            }
            // Use the canonical post-edit sync, NOT settle (#262): settle's
            // reconcile_window_editors rebuilds the focused window editor from
            // its slot when the content Arc diverges, resetting the cursor to
            // the slot's stale position (the edit landed on the window editor).
            // sync_after_engine_mutation mirrors the TUI keypress path —
            // scrolloff / viewport / syntax sync without a window rebuild.
            app.sync_after_engine_mutation();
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
        "nvim_buf_line_count" => {
            let p = match as_array(params) {
                Ok(p) => p,
                Err(e) => return err(stdout, msgid, &e),
            };
            let buf_id = match param_buf(p, 0) {
                Ok(Some(id)) => id,
                Ok(None) => app.nvim_current_buffer_id(),
                Err(e) => return err(stdout, msgid, &e),
            };
            let current_id = app.nvim_current_buffer_id();
            let rope = if buf_id == current_id {
                app.active_editor().buffer().rope()
            } else {
                match app.nvim_slot(buf_id) {
                    Some(ed) => ed.buffer().rope(),
                    None => return err(stdout, msgid, "invalid buffer id"),
                }
            };
            // Match nvim semantics: an empty buffer has 1 line.
            // ropey's len_lines() returns 1 for an empty rope, and for
            // "a\nb" it returns 2, matching nvim_buf_get_lines(0,-1).len().
            let count = rope.len_lines().max(1) as i64;
            ok(stdout, msgid, Value::from(count))
        }

        "nvim_get_current_line" => {
            let (row, _) = app.active_editor().cursor();
            let rope = app.active_editor().buffer().rope();
            let line = if row < rope.len_lines() {
                hjkl_buffer::rope_line_str(&rope, row)
            } else {
                String::new()
            };
            ok(stdout, msgid, Value::from(line.as_str()))
        }

        "nvim_set_current_line" => {
            let p = match as_array(params) {
                Ok(p) => p,
                Err(e) => return err(stdout, msgid, &e),
            };
            let new_line = match param_str(p, 0) {
                Ok(s) => s,
                Err(e) => return err(stdout, msgid, &e),
            };
            let (row, _) = app.active_editor().cursor();
            let rope = app.active_editor().buffer().rope();
            let line_count = rope.len_lines();

            // Rebuild full content with the current row replaced.
            let mut result: Vec<String> = Vec::with_capacity(line_count);
            for i in 0..line_count {
                if i == row {
                    result.push(new_line.clone());
                } else {
                    result.push(hjkl_buffer::rope_line_str(&rope, i));
                }
            }
            let content = result.join("\n");
            app.active_editor_mut().set_content(&content);
            app.settle();
            ok(stdout, msgid, Value::Nil)
        }

        "nvim_buf_get_text" => {
            // nvim_buf_get_text(buf, start_row, start_col, end_row, end_col, opts)
            // Rows 0-based; cols are BYTE offsets within the line.
            // Returns Array of strings, one per spanned line (first/last clipped).
            let p = match as_array(params) {
                Ok(p) => p,
                Err(e) => return err(stdout, msgid, &e),
            };
            let buf_id = match param_buf(p, 0) {
                Ok(Some(id)) => id,
                Ok(None) => app.nvim_current_buffer_id(),
                Err(e) => return err(stdout, msgid, &e),
            };
            let start_row = match param_i64(p, 1) {
                Ok(v) => v,
                Err(e) => return err(stdout, msgid, &e),
            };
            let start_col = match param_i64(p, 2) {
                Ok(v) => v,
                Err(e) => return err(stdout, msgid, &e),
            };
            let end_row = match param_i64(p, 3) {
                Ok(v) => v,
                Err(e) => return err(stdout, msgid, &e),
            };
            let end_col = match param_i64(p, 4) {
                Ok(v) => v,
                Err(e) => return err(stdout, msgid, &e),
            };
            // params[5] = opts dict — ignored

            let current_id = app.nvim_current_buffer_id();
            let rope = if buf_id == current_id {
                app.active_editor().buffer().rope()
            } else {
                match app.nvim_slot(buf_id) {
                    Some(ed) => ed.buffer().rope(),
                    None => return err(stdout, msgid, "invalid buffer id"),
                }
            };
            let line_count = rope.len_lines();
            let Some(start_row) = resolve_text_row(line_count, start_row) else {
                return validation_err(stdout, msgid, "Index out of bounds");
            };
            let Some(end_row) = resolve_text_row(line_count, end_row) else {
                return validation_err(stdout, msgid, "Index out of bounds");
            };
            if start_row > end_row {
                return validation_err(stdout, msgid, "'start' is higher than 'end'");
            }
            let start_line = hjkl_buffer::rope_line_str(&rope, start_row);
            let end_line = hjkl_buffer::rope_line_str(&rope, end_row);
            let start_col = resolve_text_col(start_line.len(), start_col, true).unwrap();
            let end_col = resolve_text_col(end_line.len(), end_col, true).unwrap();
            if start_row == end_row && start_col > end_col {
                return validation_err(
                    stdout,
                    msgid,
                    "start_col must be less than or equal to end_col",
                );
            }

            let mut result: Vec<Value> = Vec::new();
            for row in start_row..=end_row {
                let line = hjkl_buffer::rope_line_str(&rope, row);
                let bytes = line.as_bytes();
                let (lo, hi) = if start_row == end_row {
                    // Single-row range: clip both ends
                    (start_col.min(bytes.len()), end_col.min(bytes.len()))
                } else if row == start_row {
                    (start_col.min(bytes.len()), bytes.len())
                } else if row == end_row {
                    (0, end_col.min(bytes.len()))
                } else {
                    (0, bytes.len())
                };
                // Ensure lo/hi are on valid UTF-8 char boundaries.
                let lo = (0..=lo.min(bytes.len()))
                    .rev()
                    .find(|&i| line.is_char_boundary(i))
                    .unwrap_or(0);
                let hi = (hi.min(bytes.len())..=bytes.len())
                    .find(|&i| line.is_char_boundary(i))
                    .unwrap_or(bytes.len());
                result.push(Value::from(&line[lo..hi]));
            }
            ok(stdout, msgid, Value::Array(result))
        }

        "nvim_buf_set_text" => {
            // nvim_buf_set_text(buf, start_row, start_col, end_row, end_col, replacement)
            // Rows 0-based; cols are BYTE offsets. replacement is String[].
            //
            // NOTE: This implementation materialises the whole buffer to a String,
            // splices the replacement, then writes it back via set_content. This
            // resets undo history — acceptable for headless API v1.
            let p = match as_array(params) {
                Ok(p) => p,
                Err(e) => return err(stdout, msgid, &e),
            };
            let buf_id = match param_buf(p, 0) {
                Ok(Some(id)) => id,
                Ok(None) => app.nvim_current_buffer_id(),
                Err(e) => return err(stdout, msgid, &e),
            };
            let start_row = match param_i64(p, 1) {
                Ok(v) => v,
                Err(e) => return err(stdout, msgid, &e),
            };
            let start_col = match param_i64(p, 2) {
                Ok(v) => v,
                Err(e) => return err(stdout, msgid, &e),
            };
            let end_row = match param_i64(p, 3) {
                Ok(v) => v,
                Err(e) => return err(stdout, msgid, &e),
            };
            let end_col = match param_i64(p, 4) {
                Ok(v) => v,
                Err(e) => return err(stdout, msgid, &e),
            };
            let replacement = match param_string_array(p, 5) {
                Ok(v) => v,
                Err(e) => return err(stdout, msgid, &e),
            };

            let current_id = app.nvim_current_buffer_id();
            let is_current = buf_id == current_id;

            let rope = if is_current {
                app.active_editor().buffer().rope()
            } else {
                match app.nvim_slot(buf_id) {
                    Some(ed) => ed.buffer().rope(),
                    None => return err(stdout, msgid, "invalid buffer id"),
                }
            };
            let Some(start_row) = resolve_text_row(rope.len_lines(), start_row) else {
                return validation_err(stdout, msgid, "Invalid 'start_row': out of range");
            };
            let Some(end_row) = resolve_text_row(rope.len_lines(), end_row) else {
                return validation_err(stdout, msgid, "Invalid 'end_row': out of range");
            };
            let start_line = hjkl_buffer::rope_line_str(&rope, start_row);
            let end_line = hjkl_buffer::rope_line_str(&rope, end_row);
            let Some(start_col) = resolve_text_col(start_line.len(), start_col, false) else {
                return validation_err(stdout, msgid, "Invalid 'start_col': out of range");
            };
            let Some(end_col) = resolve_text_col(end_line.len(), end_col, false) else {
                return validation_err(stdout, msgid, "Invalid 'end_col': out of range");
            };
            if start_row > end_row || (start_row == end_row && start_col > end_col) {
                return validation_err(stdout, msgid, "'start' is higher than 'end'");
            }

            // Compute absolute byte positions from the rope, not by walking
            // `rope_line_str` lengths. `rope_line_str` over-reads a CRLF row's
            // trailing `\r` (keeps it in the row string), and the old walk
            // summed `l.len() + 1` per row — assuming a 1-byte separator where
            // ropey's `\r\n` break is 2 bytes — so each CRLF row shifted later
            // offsets by one and the `\r` was reparsed as a line break.
            // `line_to_byte(row)` is ropey's native start-of-row offset and
            // `col` is already a byte column (see `resolve_text_col`), so the
            // sum is the raw byte position in the rope.
            let full = rope.to_string();
            let abs_start_raw = rope.line_to_byte(start_row) + start_col;
            let abs_end_raw = rope.line_to_byte(end_row) + end_col;
            // Snap to valid UTF-8 boundaries (RPC cols are untrusted byte
            // columns and may land mid-character).
            let abs_start = (0..=abs_start_raw.min(full.len()))
                .rev()
                .find(|&i| full.is_char_boundary(i))
                .unwrap_or(0);
            let abs_end = (abs_end_raw.min(full.len())..=full.len())
                .find(|&i| full.is_char_boundary(i))
                .unwrap_or(full.len());

            // Reject an inverted range (start after end) like nvim does —
            // splicing with abs_start > abs_end would silently duplicate the
            // bytes between the two positions.
            if abs_start > abs_end {
                return err(stdout, msgid, "start is higher than end");
            }

            let new_text = replacement.join("\n");
            let new_content = format!("{}{}{}", &full[..abs_start], new_text, &full[abs_end..]);

            if is_current {
                app.active_editor_mut().set_content(&new_content);
            } else {
                match app.nvim_slot_mut(buf_id) {
                    Some(ed) => ed.set_content(&new_content),
                    None => return err(stdout, msgid, "invalid buffer id"),
                }
            }
            // See the matching comment in nvim_buf_set_lines: settle drains the
            // content-reset queue `set_content` just filled.
            app.settle();
            settle(app);
            ok(stdout, msgid, Value::Nil)
        }

        // ── window size accessors / mutators ──────────────────────────────────
        "nvim_win_get_height" => {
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

        "nvim_win_get_width" => {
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

        "nvim_win_set_height" => {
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

        "nvim_win_set_width" => {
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
            // v1: replays `keys` through the same engine path as nvim_input —
            // decode_macro parses vim notation and dispatch_input feeds each
            // key to the active editor. The `mode` flags (remap/typeahead/etc.)
            // and `escape_ks` are NOT honoured in v1; all keys are dispatched
            // immediately in the current editor mode.
            let p = match as_array(params) {
                Ok(p) => p,
                Err(e) => return err(stdout, msgid, &e),
            };
            let keys = match param_str(p, 0) {
                Ok(s) => s,
                Err(e) => return err(stdout, msgid, &e),
            };
            // params[1]=mode, params[2]=escape_ks — both ignored in v1.
            let inputs = hjkl_engine::decode_macro(&keys);
            for input in inputs {
                hjkl_vim::dispatch_input(app.active_editor_mut(), input);
            }
            // Canonical post-edit sync, NOT settle — see nvim_input (#262).
            app.sync_after_engine_mutation();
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

// ── public entry point ────────────────────────────────────────────────────────

/// Run in nvim-api mode: msgpack-rpc server over stdin/stdout.
///
/// `files` — files to open. Only the first is loaded at startup; further
/// buffers can be created over the wire (`nvim_create_buf`, `:e`).
pub fn run(files: Vec<PathBuf>) -> Result<i32> {
    // Stdout is the rpc channel here — keep the clipboard off so an OSC 52
    // fallback can't write escapes into the protocol stream (#264).
    crate::host::disable_clipboard_for_rpc();
    let mut app = build_app(files.into_iter().next())?;

    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut stdin_lock = stdin.lock();
    let mut stdout_lock = stdout.lock();

    // We need a buffered reader to pull bytes as they arrive.
    let mut reader = std::io::BufReader::new(&mut stdin_lock);

    run_with_io(&mut app, &mut reader, &mut stdout_lock).map(|()| 0)
}

/// Body of [`run`], parameterized over the transport so it's testable
/// in-process without real stdin/stdout — `run` is a thin wrapper that
/// supplies the real stdio handles.
///
/// Runs [`run_loop`] to completion, THEN tears down `app` on every exit
/// path — client closed stdin, a malformed-stream `?`-propagated error, or
/// a `should_quit` request, not just the "loop broke cleanly" case. Mirrors
/// the TUI's teardown pair (main.rs's `app.shutdown()` + `App::run_event_loop`'s
/// `cleanup_swaps_on_exit()`): without this, an attached LSP server
/// (rust-analyzer, gopls, …) is orphaned — the exact bug fixed for the TUI
/// in b00cbf11 — and stale swap files trigger false recovery prompts on the
/// next launch (audit R2, fix 2).
fn run_with_io<R: std::io::Read>(
    app: &mut crate::app::App,
    reader: &mut R,
    stdout: &mut impl Write,
) -> Result<()> {
    let result = run_loop(app, reader, stdout);
    app.cleanup_swaps_on_exit();
    app.shutdown();
    result
}

/// A `Read` wrapper that counts bytes consumed and returns an error when a
/// per-message budget is exceeded.
struct LimitedReader<'a, R: Read> {
    inner: &'a mut R,
    bytes_read: u64,
    max: u64,
    /// Set to true when the budget is exceeded — the caller can check this to
    /// distinguish a size-limit error from a genuine I/O error.
    exceeded: bool,
}

impl<'a, R: Read> LimitedReader<'a, R> {
    fn new(inner: &'a mut R, max: u64) -> Self {
        LimitedReader {
            inner,
            bytes_read: 0,
            max,
            exceeded: false,
        }
    }
}

impl<R: Read> Read for LimitedReader<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let remaining = self.max.saturating_sub(self.bytes_read);
        if remaining == 0 {
            self.exceeded = true;
            return Err(std::io::Error::other(format!(
                "msgpack message size exceeds limit {}",
                self.max,
            )));
        }
        let len = buf.len().min(remaining as usize);
        let n = self.inner.read(&mut buf[..len])?;
        self.bytes_read += n as u64;
        Ok(n)
    }
}

/// The msgpack-rpc read/dispatch loop, broken out of [`run_with_io`] so
/// teardown (`cleanup_swaps_on_exit` + `shutdown`) runs on every exit path —
/// including an `Err` propagated via `?` from `dispatch`, which previously
/// skipped `run`'s post-loop cleanup entirely because it returned out of
/// `run` itself.
fn run_loop<R: std::io::Read>(
    app: &mut crate::app::App,
    reader: &mut R,
    stdout: &mut impl Write,
) -> Result<()> {
    let mut should_quit = false;
    loop {
        // Read one msgpack value with a byte budget. When the budget is
        // exceeded the stream is at an unknown position — log and close
        // the session.
        let mut limited = LimitedReader::new(reader, MAX_MSG_SIZE);
        let msg = match rmpv::decode::read_value(&mut limited) {
            Ok(v) => v,
            Err(e) => {
                if limited.exceeded {
                    eprintln!("hjkl --nvim-api: msgpack message exceeds {MAX_MSG_SIZE} byte limit");
                    break;
                }
                use rmpv::decode::Error;
                match e {
                    // ANY failure to read bytes off stdin — EOF, broken pipe,
                    // connection reset, closed handle — means the peer is gone.
                    // Exit cleanly. Previously only `UnexpectedEof` broke and
                    // every other io kind `continue`d, so a pipe-close that
                    // returned a different kind (observed on the ubuntu CI
                    // runner) span-looped at 100% CPU forever — hanging the
                    // parent's `child.wait()` and starving sibling tests (#264).
                    Error::InvalidMarkerRead(_) | Error::InvalidDataRead(_) => break,
                    _ => {
                        // Structurally malformed value on a still-live stream
                        // (bytes were consumed) — log and skip to the next.
                        eprintln!("hjkl --nvim-api: decode error: {e}");
                        continue;
                    }
                }
            }
        };

        // Expect Array [type, msgid, method, params]
        let arr = match &msg {
            Value::Array(a) => a.as_slice(),
            _ => {
                eprintln!("hjkl --nvim-api: expected array, got {msg:?}");
                continue;
            }
        };

        // type: 0=request, 2=notification
        let msg_type = match arr.first() {
            Some(Value::Integer(n)) => n.as_u64().unwrap_or(99),
            _ => {
                eprintln!("hjkl --nvim-api: bad message type");
                continue;
            }
        };

        match msg_type {
            0 => {
                // Request: [0, msgid, method, params]
                let msgid = match arr.get(1) {
                    Some(Value::Integer(n)) => n.as_u64().unwrap_or(0) as u32,
                    _ => {
                        eprintln!("hjkl --nvim-api: missing msgid");
                        continue;
                    }
                };
                let method = match arr.get(2) {
                    Some(Value::String(s)) => s.as_str().unwrap_or("").to_owned(),
                    _ => {
                        let _ = err(stdout, msgid, "missing method");
                        continue;
                    }
                };
                let params = arr.get(3).cloned().unwrap_or(Value::Array(vec![]));
                dispatch(app, &mut should_quit, &method, &params, stdout, msgid)?;
                if should_quit {
                    break;
                }
            }
            2 => {
                // Notification: [2, method, params] — dispatch, no response.
                let method = match arr.get(1) {
                    Some(Value::String(s)) => s.as_str().unwrap_or("").to_owned(),
                    _ => continue,
                };
                let params = arr.get(2).cloned().unwrap_or(Value::Array(vec![]));
                // Use a dummy msgid=0; response is suppressed.
                let mut dev_null = std::io::sink();
                dispatch(app, &mut should_quit, &method, &params, &mut dev_null, 0)?;
                if should_quit {
                    break;
                }
            }
            _ => {
                eprintln!("hjkl --nvim-api: unexpected message type {msg_type}");
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests;
