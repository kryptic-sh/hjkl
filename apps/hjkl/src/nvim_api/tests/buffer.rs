//! Buffer creation, listing, content, line, text, and CRLF tests.

use super::*;
use rmpv::Value;

#[test]
fn test_nvim_create_buf_returns_new_handle() {
    let mut app = build_app(None).unwrap();
    let resp = call(
        &mut app,
        "nvim_create_buf",
        vec![Value::Boolean(true), Value::Boolean(false)],
    );
    let result = assert_ok(resp);
    // Must be an Ext with BUFFER_EXT tag and a non-zero id.
    match &result {
        Value::Ext(tag, bytes) => {
            assert_eq!(*tag, BUFFER_EXT);
            let mut cur = std::io::Cursor::new(bytes.as_slice());
            let inner = rmpv::decode::read_value(&mut cur).unwrap();
            let id = inner.as_u64().expect("id should be integer");
            assert!(id > 0, "new buffer id should be > 0");
        }
        other => panic!("expected Ext buffer handle, got {other:?}"),
    }
}

#[test]
fn test_nvim_list_bufs_grows_after_create() {
    let mut app = build_app(None).unwrap();

    let before = {
        let resp = call(&mut app, "nvim_list_bufs", vec![]);
        let result = assert_ok(resp);
        match result {
            Value::Array(v) => v.len(),
            other => panic!("expected array, got {other:?}"),
        }
    };

    // Create a new buffer.
    call(
        &mut app,
        "nvim_create_buf",
        vec![Value::Boolean(true), Value::Boolean(false)],
    );

    let after = {
        let resp = call(&mut app, "nvim_list_bufs", vec![]);
        let result = assert_ok(resp);
        match result {
            Value::Array(v) => v.len(),
            other => panic!("expected array, got {other:?}"),
        }
    };

    assert_eq!(after, before + 1, "list_bufs should grow by 1 after create");
}

/// The initial buffer must get a real id (>= 1), not 0 — a 0 handle
/// means "current buffer" on the wire, so an id-0 initial buffer could
/// never be re-focused by its own handle (every use silently retargets
/// to whatever buffer is current).
#[test]
fn test_initial_buffer_has_nonzero_id_and_refocuses() {
    let mut app = build_app(None).unwrap();

    let initial_handle = assert_ok(call(&mut app, "nvim_get_current_buf", vec![]));
    let initial_id = decode_buf_id(&initial_handle);
    assert!(
        initial_id >= 1,
        "initial buffer id must be >= 1, got {initial_id} \
         (0 collides with the 'current buffer' wildcard)"
    );

    // nvim_list_bufs must list the initial buffer under that id.
    let bufs = match assert_ok(call(&mut app, "nvim_list_bufs", vec![])) {
        Value::Array(v) => v,
        other => panic!("expected array, got {other:?}"),
    };
    assert!(
        bufs.contains(&initial_handle),
        "list_bufs must contain the initial buffer handle"
    );

    // Name the initial buffer, then create and switch to a second one.
    assert_ok(call(
        &mut app,
        "nvim_buf_set_name",
        vec![
            initial_handle.clone(),
            Value::from("/tmp/hjkl_initial_buf.txt"),
        ],
    ));
    let other_handle = assert_ok(call(
        &mut app,
        "nvim_create_buf",
        vec![Value::Boolean(true), Value::Boolean(false)],
    ));
    assert_ok(call(
        &mut app,
        "nvim_buf_set_name",
        vec![other_handle.clone(), Value::from("/tmp/hjkl_other_buf.txt")],
    ));
    assert_ok(call(
        &mut app,
        "nvim_set_current_buf",
        vec![other_handle.clone()],
    ));

    // The initial handle must still name the INITIAL buffer, not the
    // currently-focused one.
    let name = match assert_ok(call(
        &mut app,
        "nvim_buf_get_name",
        vec![initial_handle.clone()],
    )) {
        Value::String(s) => s.as_str().unwrap_or("").to_owned(),
        other => panic!("expected string, got {other:?}"),
    };
    assert!(
        name.contains("hjkl_initial_buf.txt"),
        "get_name on the initial handle must return the initial buffer's name, got {name:?}"
    );

    // Re-focusing by the initial handle must actually land on it.
    assert_ok(call(
        &mut app,
        "nvim_set_current_buf",
        vec![initial_handle.clone()],
    ));
    let current = assert_ok(call(&mut app, "nvim_get_current_buf", vec![]));
    assert_eq!(
        current, initial_handle,
        "set_current_buf must refocus the initial buffer"
    );
}

#[test]
fn test_nvim_set_current_buf_switches() {
    let mut app = build_app(None).unwrap();

    // Remember the initial current buffer id.
    let initial_handle = {
        let resp = call(&mut app, "nvim_get_current_buf", vec![]);
        assert_ok(resp)
    };

    // Create a new buffer.
    let new_handle = {
        let resp = call(
            &mut app,
            "nvim_create_buf",
            vec![Value::Boolean(true), Value::Boolean(false)],
        );
        assert_ok(resp)
    };

    // Switch to the new buffer.
    {
        let resp = call(&mut app, "nvim_set_current_buf", vec![new_handle.clone()]);
        assert_ok(resp);
    }

    // Current buf should now equal the new handle.
    let current_handle = {
        let resp = call(&mut app, "nvim_get_current_buf", vec![]);
        assert_ok(resp)
    };
    assert_eq!(
        current_handle, new_handle,
        "current buf should be the newly switched-to buffer"
    );
    assert_ne!(
        current_handle, initial_handle,
        "current buf should differ from initial"
    );
}

#[test]
fn test_nvim_buf_set_name_get_name_roundtrip() {
    let mut app = build_app(None).unwrap();

    // Get the current buffer handle.
    let cur_handle = {
        let resp = call(&mut app, "nvim_get_current_buf", vec![]);
        assert_ok(resp)
    };

    // Set name.
    {
        let resp = call(
            &mut app,
            "nvim_buf_set_name",
            vec![
                cur_handle.clone(),
                Value::from("/tmp/test_hjkl_nvim_api_roundtrip.txt"),
            ],
        );
        assert_ok(resp);
    }

    // Get name back — should contain the path we set.
    let name = {
        let resp = call(&mut app, "nvim_buf_get_name", vec![cur_handle]);
        match assert_ok(resp) {
            Value::String(s) => s.as_str().unwrap_or("").to_owned(),
            other => panic!("expected string, got {other:?}"),
        }
    };

    // The name should contain the file part we set (canonical may differ on prefix).
    assert!(
        name.contains("test_hjkl_nvim_api_roundtrip.txt"),
        "expected name to contain 'test_hjkl_nvim_api_roundtrip.txt', got {name:?}"
    );
}

#[test]
fn test_nvim_buf_get_lines_non_current_buffer() {
    let mut app = build_app(None).unwrap();

    // Create a second buffer and get its handle.
    let new_handle = {
        let resp = call(
            &mut app,
            "nvim_create_buf",
            vec![Value::Boolean(true), Value::Boolean(false)],
        );
        assert_ok(resp)
    };

    // Write lines into the new (non-current) buffer.
    {
        let resp = call(
            &mut app,
            "nvim_buf_set_lines",
            vec![
                new_handle.clone(),
                Value::from(0i64),
                Value::from(-1i64),
                Value::Boolean(false),
                Value::Array(vec![
                    Value::from("hello from other buf"),
                    Value::from("second line"),
                ]),
            ],
        );
        assert_ok(resp);
    }

    // Read them back — the current buffer should NOT be switched.
    let current_after = {
        let resp = call(&mut app, "nvim_get_current_buf", vec![]);
        assert_ok(resp)
    };
    // Current buf should still be the original (we never called set_current_buf).
    let initial_resp = call(&mut app, "nvim_list_bufs", vec![]);
    let bufs = match assert_ok(initial_resp) {
        Value::Array(v) => v,
        other => panic!("expected array, got {other:?}"),
    };
    assert_eq!(
        current_after, bufs[0],
        "current buf should still be the first (original) buffer"
    );

    // Get lines from the non-current buffer.
    let lines = {
        let resp = call(
            &mut app,
            "nvim_buf_get_lines",
            vec![
                new_handle,
                Value::from(0i64),
                Value::from(-1i64),
                Value::Boolean(false),
            ],
        );
        match assert_ok(resp) {
            Value::Array(v) => v,
            other => panic!("expected array, got {other:?}"),
        }
    };

    assert_eq!(lines.len(), 2, "should have 2 lines in non-current buffer");
    assert_eq!(lines[0], Value::from("hello from other buf"));
    assert_eq!(lines[1], Value::from("second line"));
}

// ── nvim_buf_line_count tests ─────────────────────────────────────────

#[test]
fn test_nvim_buf_line_count_matches_get_lines_len() {
    let mut app = build_app(None).unwrap();

    // Seed multi-line content.
    let buf = {
        let resp = call(&mut app, "nvim_get_current_buf", vec![]);
        assert_ok(resp)
    };
    {
        let resp = call(
            &mut app,
            "nvim_buf_set_lines",
            vec![
                buf.clone(),
                Value::from(0i64),
                Value::from(-1i64),
                Value::Boolean(false),
                Value::Array(vec![
                    Value::from("alpha"),
                    Value::from("beta"),
                    Value::from("gamma"),
                ]),
            ],
        );
        assert_ok(resp);
    }

    // line_count via new method.
    let count = {
        let resp = call(&mut app, "nvim_buf_line_count", vec![buf.clone()]);
        match assert_ok(resp) {
            Value::Integer(n) => n.as_i64().unwrap(),
            other => panic!("expected integer, got {other:?}"),
        }
    };

    // Line count via get_lines(0,-1).len().
    let get_lines_len = {
        let resp = call(
            &mut app,
            "nvim_buf_get_lines",
            vec![
                buf,
                Value::from(0i64),
                Value::from(-1i64),
                Value::Boolean(false),
            ],
        );
        match assert_ok(resp) {
            Value::Array(v) => v.len() as i64,
            other => panic!("expected array, got {other:?}"),
        }
    };

    assert_eq!(
        count, get_lines_len,
        "nvim_buf_line_count must equal nvim_buf_get_lines(0,-1).len()"
    );
    assert_eq!(count, 3, "should be 3 lines");
}

#[test]
fn test_nvim_buf_line_count_empty_buffer_is_one() {
    let mut app = build_app(None).unwrap();
    let buf = {
        let resp = call(&mut app, "nvim_get_current_buf", vec![]);
        assert_ok(resp)
    };
    let count = {
        let resp = call(&mut app, "nvim_buf_line_count", vec![buf]);
        match assert_ok(resp) {
            Value::Integer(n) => n.as_i64().unwrap(),
            other => panic!("expected integer, got {other:?}"),
        }
    };
    assert_eq!(count, 1, "empty buffer has 1 line (nvim compat)");
}

// ── nvim_get_current_line / nvim_set_current_line ─────────────────────

#[test]
fn test_nvim_get_set_current_line_roundtrip() {
    let mut app = build_app(None).unwrap();

    // Seed content.
    let buf = {
        let resp = call(&mut app, "nvim_get_current_buf", vec![]);
        assert_ok(resp)
    };
    {
        let resp = call(
            &mut app,
            "nvim_buf_set_lines",
            vec![
                buf,
                Value::from(0i64),
                Value::from(-1i64),
                Value::Boolean(false),
                Value::Array(vec![
                    Value::from("line one"),
                    Value::from("line two"),
                    Value::from("line three"),
                ]),
            ],
        );
        assert_ok(resp);
    }

    // Move cursor to row 2 (1-based) via nvim_win_set_cursor.
    let win = {
        let resp = call(&mut app, "nvim_get_current_win", vec![]);
        assert_ok(resp)
    };
    {
        let resp = call(
            &mut app,
            "nvim_win_set_cursor",
            vec![
                win,
                Value::Array(vec![Value::from(2i64), Value::from(0i64)]),
            ],
        );
        assert_ok(resp);
    }

    // get_current_line should be "line two" (0-based row 1).
    let line = {
        let resp = call(&mut app, "nvim_get_current_line", vec![]);
        match assert_ok(resp) {
            Value::String(s) => s.as_str().unwrap_or("").to_owned(),
            other => panic!("expected string, got {other:?}"),
        }
    };
    assert_eq!(line, "line two");

    // Replace the current line.
    {
        let resp = call(
            &mut app,
            "nvim_set_current_line",
            vec![Value::from("REPLACED")],
        );
        assert_ok(resp);
    }

    // Read it back.
    let after = {
        let resp = call(&mut app, "nvim_get_current_line", vec![]);
        match assert_ok(resp) {
            Value::String(s) => s.as_str().unwrap_or("").to_owned(),
            other => panic!("expected string, got {other:?}"),
        }
    };
    assert_eq!(after, "REPLACED");

    // Other lines must be untouched.
    let buf2 = {
        let resp = call(&mut app, "nvim_get_current_buf", vec![]);
        assert_ok(resp)
    };
    let all_lines = {
        let resp = call(
            &mut app,
            "nvim_buf_get_lines",
            vec![
                buf2,
                Value::from(0i64),
                Value::from(-1i64),
                Value::Boolean(false),
            ],
        );
        match assert_ok(resp) {
            Value::Array(v) => v,
            other => panic!("expected array, got {other:?}"),
        }
    };
    assert_eq!(all_lines[0], Value::from("line one"));
    assert_eq!(all_lines[1], Value::from("REPLACED"));
    assert_eq!(all_lines[2], Value::from("line three"));
}

// ── nvim_buf_get_text / nvim_buf_set_text ─────────────────────────────

#[test]
fn test_nvim_buf_get_text_sub_range() {
    let mut app = build_app(None).unwrap();

    let buf = {
        let resp = call(&mut app, "nvim_get_current_buf", vec![]);
        assert_ok(resp)
    };
    {
        let resp = call(
            &mut app,
            "nvim_buf_set_lines",
            vec![
                buf.clone(),
                Value::from(0i64),
                Value::from(-1i64),
                Value::Boolean(false),
                Value::Array(vec![
                    Value::from("hello world"),
                    Value::from("rust lang"),
                    Value::from("done"),
                ]),
            ],
        );
        assert_ok(resp);
    }

    // get_text: row 0 col 6 → row 0 col 11 = "world"
    let text = {
        let resp = call(
            &mut app,
            "nvim_buf_get_text",
            vec![
                buf.clone(),
                Value::from(0i64),  // start_row
                Value::from(6i64),  // start_col (byte)
                Value::from(0i64),  // end_row
                Value::from(11i64), // end_col (byte)
                Value::Map(vec![]),
            ],
        );
        match assert_ok(resp) {
            Value::Array(v) => v,
            other => panic!("expected array, got {other:?}"),
        }
    };
    assert_eq!(text.len(), 1);
    assert_eq!(text[0], Value::from("world"));

    // Multi-row: row 0 col 6 → row 1 col 4 = ["world", "rust"]
    let multi = {
        let resp = call(
            &mut app,
            "nvim_buf_get_text",
            vec![
                buf,
                Value::from(0i64), // start_row
                Value::from(6i64), // start_col
                Value::from(1i64), // end_row
                Value::from(4i64), // end_col
                Value::Map(vec![]),
            ],
        );
        match assert_ok(resp) {
            Value::Array(v) => v,
            other => panic!("expected array, got {other:?}"),
        }
    };
    assert_eq!(multi.len(), 2);
    assert_eq!(multi[0], Value::from("world"));
    assert_eq!(multi[1], Value::from("rust"));
}

#[test]
fn test_nvim_buf_set_text_splices_correctly() {
    let mut app = build_app(None).unwrap();

    let buf = {
        let resp = call(&mut app, "nvim_get_current_buf", vec![]);
        assert_ok(resp)
    };
    {
        let resp = call(
            &mut app,
            "nvim_buf_set_lines",
            vec![
                buf.clone(),
                Value::from(0i64),
                Value::from(-1i64),
                Value::Boolean(false),
                Value::Array(vec![Value::from("hello world"), Value::from("rust lang")]),
            ],
        );
        assert_ok(resp);
    }

    // Replace "world" (row 0, bytes 6..11) with "there"
    {
        let resp = call(
            &mut app,
            "nvim_buf_set_text",
            vec![
                buf.clone(),
                Value::from(0i64),  // start_row
                Value::from(6i64),  // start_col
                Value::from(0i64),  // end_row
                Value::from(11i64), // end_col
                Value::Array(vec![Value::from("there")]),
            ],
        );
        assert_ok(resp);
    }

    // Verify via get_lines.
    let lines = {
        let resp = call(
            &mut app,
            "nvim_buf_get_lines",
            vec![
                buf,
                Value::from(0i64),
                Value::from(-1i64),
                Value::Boolean(false),
            ],
        );
        match assert_ok(resp) {
            Value::Array(v) => v,
            other => panic!("expected array, got {other:?}"),
        }
    };
    assert_eq!(lines[0], Value::from("hello there"));
    assert_eq!(lines[1], Value::from("rust lang"));
}

// ── nvim_buf_set_lines / nvim_buf_set_text sync chain (audit R2, fix 1) ───

/// Regression (audit R2, fix 1): `nvim_buf_set_lines` mutates via
/// `Editor::set_content()` + the nvim-api `settle()` helper, which only
/// reconciles window editors and flushes a pending recompute — it never
/// drains `take_content_edits`/`take_content_reset`. Before the fix the
/// LSP never got a `textDocument/didChange` and the content-reset flag
/// was left dangling for some unrelated later call to observe instead.
#[test]
fn test_nvim_buf_set_lines_syncs_lsp_and_drains_content_reset() {
    let mut app = build_app(None).unwrap();
    app.lsp = Some(hjkl_lsp::LspManager::spawn(hjkl_lsp::LspConfig::default()));

    let buf = {
        let resp = call(&mut app, "nvim_get_current_buf", vec![]);
        assert_ok(resp)
    };
    let resp = call(
        &mut app,
        "nvim_buf_set_lines",
        vec![
            buf,
            Value::from(0i64),
            Value::from(-1i64),
            Value::Boolean(false),
            Value::Array(vec![Value::from("hello")]),
        ],
    );
    assert_ok(resp);

    let dg = app.active_editor().buffer().dirty_gen();
    assert_eq!(
        app.active().last_lsp_dirty_gen,
        Some(dg),
        "nvim_buf_set_lines must notify the LSP (didChange) — settle() alone \
         never drains the content-reset queue set_content() fills"
    );
    assert!(
        !app.active_editor_mut().take_content_reset(),
        "the content-reset flag must already be drained by the sync helper, \
         not left pending for whatever call happens to touch this editor next"
    );

    if let Some(mgr) = app.lsp.take() {
        mgr.shutdown();
    }
}

/// `nvim_set_current_line` must run the full settle pipeline, not just the
/// local reconcile helper: the server gets a didChange and the content reset
/// is drained.
#[test]
fn nvim_set_current_line_syncs_lsp_and_drains_content_reset() {
    let mut app = build_app(None).unwrap();
    app.lsp = Some(hjkl_lsp::LspManager::spawn(hjkl_lsp::LspConfig::default()));

    let buf = {
        let resp = call(&mut app, "nvim_get_current_buf", vec![]);
        assert_ok(resp)
    };
    {
        let resp = call(
            &mut app,
            "nvim_buf_set_lines",
            vec![
                buf,
                Value::from(0i64),
                Value::from(-1i64),
                Value::Boolean(false),
                Value::Array(vec![Value::from("hello world")]),
            ],
        );
        assert_ok(resp);
    }
    // Prove THIS call notifies, not the seeding call above.
    app.active_mut().last_lsp_dirty_gen = None;
    // Seeding already ran its own settle, so nothing is pending.
    assert!(!app.active_editor_mut().take_content_reset());

    let resp = call(
        &mut app,
        "nvim_set_current_line",
        vec![Value::from("REPLACED")],
    );
    assert_ok(resp);

    let dg = app.active_editor().buffer().dirty_gen();
    assert_eq!(
        app.active().last_lsp_dirty_gen,
        Some(dg),
        "nvim_set_current_line must notify the LSP (didChange)"
    );
    assert!(
        !app.active_editor_mut().take_content_reset(),
        "nvim_set_current_line must drain the content-reset flag"
    );

    if let Some(mgr) = app.lsp.take() {
        mgr.shutdown();
    }
}

/// Same regression as above, but for `nvim_buf_set_text`.
#[test]
fn test_nvim_buf_set_text_syncs_lsp_and_drains_content_reset() {
    let mut app = build_app(None).unwrap();
    app.lsp = Some(hjkl_lsp::LspManager::spawn(hjkl_lsp::LspConfig::default()));

    let buf = {
        let resp = call(&mut app, "nvim_get_current_buf", vec![]);
        assert_ok(resp)
    };
    call(
        &mut app,
        "nvim_buf_set_lines",
        vec![
            buf.clone(),
            Value::from(0i64),
            Value::from(-1i64),
            Value::Boolean(false),
            Value::Array(vec![Value::from("hello world")]),
        ],
    );
    // Reset the dirty-gen bookkeeping so the assertion below proves
    // THIS nvim_buf_set_text call notified the LSP, not the seeding
    // nvim_buf_set_lines above.
    app.active_mut().last_lsp_dirty_gen = None;

    let resp = call(
        &mut app,
        "nvim_buf_set_text",
        vec![
            buf,
            Value::from(0i64),
            Value::from(6i64),
            Value::from(0i64),
            Value::from(11i64),
            Value::Array(vec![Value::from("there")]),
        ],
    );
    assert_ok(resp);

    let dg = app.active_editor().buffer().dirty_gen();
    assert_eq!(
        app.active().last_lsp_dirty_gen,
        Some(dg),
        "nvim_buf_set_text must notify the LSP (didChange)"
    );
    assert!(
        !app.active_editor_mut().take_content_reset(),
        "the content-reset flag must already be drained by the sync helper"
    );

    if let Some(mgr) = app.lsp.take() {
        mgr.shutdown();
    }
}

/// The sync chain must also run for a buffer that is NOT the focused
/// one — `nvim_buf_set_lines`/`nvim_buf_set_text` can target any open
/// buffer by handle, mirroring `apply_workspace_edit`'s per-slot drain
/// rather than assuming the active editor.
#[test]
fn test_nvim_buf_set_lines_syncs_non_current_buffer() {
    let mut app = build_app(None).unwrap();
    app.lsp = Some(hjkl_lsp::LspManager::spawn(hjkl_lsp::LspConfig::default()));

    // A fresh scratch buffer that is created but never focused.
    let other_buf = {
        let resp = call(
            &mut app,
            "nvim_create_buf",
            vec![Value::Boolean(true), Value::Boolean(false)],
        );
        assert_ok(resp)
    };
    let current_buf = {
        let resp = call(&mut app, "nvim_get_current_buf", vec![]);
        assert_ok(resp)
    };
    assert_ne!(other_buf, current_buf, "sanity: distinct buffers");

    let resp = call(
        &mut app,
        "nvim_buf_set_lines",
        vec![
            other_buf.clone(),
            Value::from(0i64),
            Value::from(-1i64),
            Value::Boolean(false),
            Value::Array(vec![Value::from("side buffer content")]),
        ],
    );
    assert_ok(resp);

    let other_id = match &other_buf {
        Value::Ext(_, bytes) => {
            let mut cursor = std::io::Cursor::new(bytes.as_slice());
            rmpv::decode::read_value(&mut cursor)
                .unwrap()
                .as_u64()
                .unwrap()
        }
        _ => panic!("expected buffer ext handle"),
    };
    let dg = app.nvim_slot(other_id).unwrap().buffer().dirty_gen();
    assert_eq!(
        app.nvim_slot_last_lsp_dirty_gen(other_id),
        Some(dg),
        "the non-focused slot's buffer must ALSO be didChange-notified"
    );
    assert!(
        !app.nvim_slot_mut(other_id).unwrap().take_content_reset(),
        "the non-focused slot's content-reset flag must already be drained"
    );

    if let Some(mgr) = app.lsp.take() {
        mgr.shutdown();
    }
}

// ── CRLF splice regression (nvim_buf_set_lines / nvim_buf_set_text) ──────

/// Helper: raw byte content of the active buffer's rope.
fn active_content(app: &crate::app::App) -> String {
    app.active_editor().buffer().rope().to_string()
}

/// `nvim_buf_set_lines` on a CRLF buffer must not reparses the final `\r`
/// of a row as a line break: a full replace yields exactly one row, with no
/// phantom trailing empty row and no dropped `\r`.
#[test]
fn test_nvim_buf_set_lines_full_replace_crlf_single_row() {
    let mut app = build_app(None).unwrap();
    app.active_editor_mut().set_content("a\r\nb\r\nc\r\n");
    let rope = app.active_editor().buffer().rope();
    assert_eq!(
        rope.len_lines(),
        4,
        "sanity: 3 CRLF rows + trailing empty row"
    );

    let buf = {
        let resp = call(&mut app, "nvim_get_current_buf", vec![]);
        assert_ok(resp)
    };
    let resp = call(
        &mut app,
        "nvim_buf_set_lines",
        vec![
            buf,
            Value::from(0i64),
            Value::from(-1i64),
            Value::Boolean(false),
            Value::Array(vec![Value::from("x")]),
        ],
    );
    assert_ok(resp);

    assert_eq!(active_content(&app), "x");
    assert_eq!(app.active_editor().buffer().rope().len_lines(), 1);
}

/// A partial `nvim_buf_set_lines` must leave the untouched CRLF rows' `\r`
/// byte-exact; only the replaced row's separator becomes LF.
#[test]
fn test_nvim_buf_set_lines_partial_replace_preserves_crlf() {
    let mut app = build_app(None).unwrap();
    app.active_editor_mut().set_content("a\r\nb\r\nc\r\n");

    let buf = {
        let resp = call(&mut app, "nvim_get_current_buf", vec![]);
        assert_ok(resp)
    };
    let resp = call(
        &mut app,
        "nvim_buf_set_lines",
        vec![
            buf,
            Value::from(1i64),
            Value::from(2i64),
            Value::Boolean(false),
            Value::Array(vec![Value::from("X")]),
        ],
    );
    assert_ok(resp);

    assert_eq!(active_content(&app), "a\r\nX\nc\r\n");
    let rope = app.active_editor().buffer().rope();
    assert_eq!(hjkl_buffer::rope_line_str(&rope, 0), "a\r");
    assert_eq!(hjkl_buffer::rope_line_str(&rope, 1), "X");
    assert_eq!(hjkl_buffer::rope_line_str(&rope, 2), "c\r");
}

/// `nvim_buf_set_text` computes byte offsets from the rope, so splicing
/// inside a CRLF row keeps the surrounding `\r\n` separators intact.
#[test]
fn test_nvim_buf_set_text_preserves_crlf() {
    let mut app = build_app(None).unwrap();
    app.active_editor_mut().set_content("a\r\nb\r\nc\r\n");

    let buf = {
        let resp = call(&mut app, "nvim_get_current_buf", vec![]);
        assert_ok(resp)
    };
    let resp = call(
        &mut app,
        "nvim_buf_set_text",
        vec![
            buf,
            Value::from(1i64),
            Value::from(0i64),
            Value::from(1i64),
            Value::from(1i64),
            Value::Array(vec![Value::from("Z")]),
        ],
    );
    assert_ok(resp);

    assert_eq!(active_content(&app), "a\r\nZ\r\nc\r\n");
    let rope = app.active_editor().buffer().rope();
    assert_eq!(hjkl_buffer::rope_line_str(&rope, 0), "a\r");
    assert_eq!(hjkl_buffer::rope_line_str(&rope, 1), "Z\r");
    assert_eq!(hjkl_buffer::rope_line_str(&rope, 2), "c\r");
}

/// Plain-LF buffers are unchanged by the byte-level splice (no regression).
#[test]
fn test_nvim_buf_set_lines_lf_unchanged() {
    let mut app = build_app(None).unwrap();
    app.active_editor_mut().set_content("a\nb\nc");

    let buf = {
        let resp = call(&mut app, "nvim_get_current_buf", vec![]);
        assert_ok(resp)
    };
    let resp = call(
        &mut app,
        "nvim_buf_set_lines",
        vec![
            buf,
            Value::from(1i64),
            Value::from(2i64),
            Value::Boolean(false),
            Value::Array(vec![Value::from("X")]),
        ],
    );
    assert_ok(resp);

    assert_eq!(active_content(&app), "a\nX\nc");
}
