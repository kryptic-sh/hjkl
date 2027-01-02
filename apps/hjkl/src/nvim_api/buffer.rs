//! The nvim API methods on buffers: their list, names and text.

use std::io::Write;

use anyhow::Result;
use rmpv::Value;

use crate::non_tty::settle;

use super::coords::{
    resolve_line_range,
    resolve_text_col,
    resolve_text_row,
    splice_rows,
};
use super::params::{
    as_array,
    param_bool,
    param_buf,
    param_i64,
    param_str,
    param_string_array,
};
use super::wire::{
    buf_handle,
    err,
    ok,
    validation_err,
};

pub(super) fn list_bufs(app: &crate::app::App, stdout: &mut impl Write, msgid: u32) -> Result<()> {
    let handles: Vec<Value> = app.nvim_buffer_ids().into_iter().map(buf_handle).collect();
    ok(stdout, msgid, Value::Array(handles))
}

pub(super) fn set_current_buf(
    app: &mut crate::app::App,
    params: &Value,
    stdout: &mut impl Write,
    msgid: u32,
) -> Result<()> {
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

pub(super) fn create_buf(
    app: &mut crate::app::App,
    stdout: &mut impl Write,
    msgid: u32,
) -> Result<()> {
    // nvim_create_buf(listed: bool, scratch: bool) — both ignored for now.
    let new_id = app.nvim_create_buffer();
    ok(stdout, msgid, buf_handle(new_id))
}

pub(super) fn get_name(
    app: &crate::app::App,
    params: &Value,
    stdout: &mut impl Write,
    msgid: u32,
) -> Result<()> {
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

pub(super) fn set_name(
    app: &mut crate::app::App,
    params: &Value,
    stdout: &mut impl Write,
    msgid: u32,
) -> Result<()> {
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

pub(super) fn set_lines(
    app: &mut crate::app::App,
    params: &Value,
    stdout: &mut impl Write,
    msgid: u32,
) -> Result<()> {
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
                hjkl_app::modeline::overlay_modeline_for_content(&mut opts, &content, scan_depth);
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

pub(super) fn get_lines(
    app: &crate::app::App,
    params: &Value,
    stdout: &mut impl Write,
    msgid: u32,
) -> Result<()> {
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

pub(super) fn line_count(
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

pub(super) fn get_current_line(
    app: &crate::app::App,
    stdout: &mut impl Write,
    msgid: u32,
) -> Result<()> {
    let (row, _) = app.active_editor().cursor();
    let rope = app.active_editor().buffer().rope();
    let line = if row < rope.len_lines() {
        hjkl_buffer::rope_line_str(&rope, row)
    } else {
        String::new()
    };
    ok(stdout, msgid, Value::from(line.as_str()))
}

pub(super) fn set_current_line(
    app: &mut crate::app::App,
    params: &Value,
    stdout: &mut impl Write,
    msgid: u32,
) -> Result<()> {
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

pub(super) fn get_text(
    app: &crate::app::App,
    params: &Value,
    stdout: &mut impl Write,
    msgid: u32,
) -> Result<()> {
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

pub(super) fn set_text(
    app: &mut crate::app::App,
    params: &Value,
    stdout: &mut impl Write,
    msgid: u32,
) -> Result<()> {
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
