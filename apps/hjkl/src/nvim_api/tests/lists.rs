//! Quickfix, location list, bufnr, expand, and line/col function tests.

use super::*;
use rmpv::Value;

// ── setqflist / getqflist roundtrip ───────────────────────────────────────

#[test]
fn test_setqflist_getqflist_roundtrip() {
    let mut app = build_app(None).unwrap();

    // Build two qf dicts.
    let entry1 = Value::Map(vec![
        (Value::from("filename"), Value::from("/tmp/a.rs")),
        (Value::from("lnum"), Value::from(3i64)),
        (Value::from("col"), Value::from(7i64)),
        (Value::from("text"), Value::from("error one")),
        (Value::from("type"), Value::from("E")),
    ]);
    let entry2 = Value::Map(vec![
        (Value::from("filename"), Value::from("/tmp/b.rs")),
        (Value::from("lnum"), Value::from(10i64)),
        (Value::from("col"), Value::from(1i64)),
        (Value::from("text"), Value::from("warning two")),
        (Value::from("type"), Value::from("W")),
    ]);

    // setqflist([entry1, entry2])
    {
        let resp = call(
            &mut app,
            "nvim_call_function",
            vec![
                Value::from("setqflist"),
                Value::Array(vec![Value::Array(vec![entry1, entry2])]),
            ],
        );
        let r = assert_ok(resp);
        assert_eq!(r, Value::from(0i64), "setqflist should return 0");
    }

    // getqflist() should return 2 entries with correct 1-based lnum/col.
    let entries = {
        let resp = call(
            &mut app,
            "nvim_call_function",
            vec![Value::from("getqflist"), Value::Array(vec![])],
        );
        match assert_ok(resp) {
            Value::Array(v) => v,
            other => panic!("expected array, got {other:?}"),
        }
    };

    assert_eq!(entries.len(), 2, "should have 2 entries");

    // Check entry 1: lnum=3, col=7, text="error one"
    let e1 = match &entries[0] {
        Value::Map(m) => m.clone(),
        other => panic!("expected map, got {other:?}"),
    };
    let get = |m: &[(Value, Value)], k: &str| -> Value {
        m.iter()
            .find_map(|(key, v)| {
                if let Value::String(s) = key
                    && s.as_str() == Some(k)
                {
                    return Some(v.clone());
                }
                None
            })
            .unwrap_or(Value::Nil)
    };
    assert_eq!(get(&e1, "lnum"), Value::from(3i64));
    assert_eq!(get(&e1, "col"), Value::from(7i64));
    assert_eq!(get(&e1, "text"), Value::from("error one"));
    assert_eq!(get(&e1, "valid"), Value::from(1i64));

    // Check entry 2: lnum=10, col=1
    let e2 = match &entries[1] {
        Value::Map(m) => m.clone(),
        other => panic!("expected map, got {other:?}"),
    };
    assert_eq!(get(&e2, "lnum"), Value::from(10i64));
    assert_eq!(get(&e2, "col"), Value::from(1i64));
    assert_eq!(get(&e2, "text"), Value::from("warning two"));
}

// ── getloclist empty, setloclist roundtrip ────────────────────────────────

#[test]
fn test_getloclist_empty_then_setloclist() {
    let mut app = build_app(None).unwrap();

    // Initially empty.
    let initial = {
        let resp = call(
            &mut app,
            "nvim_call_function",
            vec![
                Value::from("getloclist"),
                Value::Array(vec![Value::from(0i64)]),
            ],
        );
        match assert_ok(resp) {
            Value::Array(v) => v,
            other => panic!("expected array, got {other:?}"),
        }
    };
    assert!(initial.is_empty(), "loclist should start empty");

    // setloclist(0, [entry])
    let loc_entry = Value::Map(vec![
        (Value::from("filename"), Value::from("/tmp/loc.rs")),
        (Value::from("lnum"), Value::from(5i64)),
        (Value::from("col"), Value::from(2i64)),
        (Value::from("text"), Value::from("loc msg")),
    ]);
    {
        let resp = call(
            &mut app,
            "nvim_call_function",
            vec![
                Value::from("setloclist"),
                Value::Array(vec![
                    Value::from(0i64), // window arg (ignored)
                    Value::Array(vec![loc_entry]),
                ]),
            ],
        );
        let r = assert_ok(resp);
        assert_eq!(r, Value::from(0i64));
    }

    // getloclist should now have 1 entry.
    let after = {
        let resp = call(
            &mut app,
            "nvim_call_function",
            vec![
                Value::from("getloclist"),
                Value::Array(vec![Value::from(0i64)]),
            ],
        );
        match assert_ok(resp) {
            Value::Array(v) => v,
            other => panic!("expected array, got {other:?}"),
        }
    };
    assert_eq!(
        after.len(),
        1,
        "loclist should have 1 entry after setloclist"
    );
    if let Value::Map(ref m) = after[0] {
        let get = |m: &[(Value, Value)], k: &str| -> Value {
            m.iter()
                .find_map(|(key, v)| {
                    if let Value::String(s) = key
                        && s.as_str() == Some(k)
                    {
                        return Some(v.clone());
                    }
                    None
                })
                .unwrap_or(Value::Nil)
        };
        assert_eq!(get(m, "lnum"), Value::from(5i64));
        assert_eq!(get(m, "col"), Value::from(2i64));
        assert_eq!(get(m, "text"), Value::from("loc msg"));
    } else {
        panic!("expected map entry");
    }
}

// ── bufnr("%") matches nvim_get_current_buf id ────────────────────────────

#[test]
fn test_bufnr_percent_matches_current_buf() {
    let mut app = build_app(None).unwrap();

    // Get the current buffer id via nvim_get_current_buf.
    let cur_handle = {
        let resp = call(&mut app, "nvim_get_current_buf", vec![]);
        assert_ok(resp)
    };
    // Decode the ext handle to a u64 id.
    let cur_id = match &cur_handle {
        Value::Ext(_, bytes) => {
            let mut c = std::io::Cursor::new(bytes.as_slice());
            rmpv::decode::read_value(&mut c)
                .unwrap()
                .as_u64()
                .expect("id")
        }
        other => panic!("expected Ext handle, got {other:?}"),
    };

    // bufnr("%") should return the same id.
    let resp = call(
        &mut app,
        "nvim_call_function",
        vec![Value::from("bufnr"), Value::Array(vec![Value::from("%")])],
    );
    let result = assert_ok(resp);
    assert_eq!(
        result,
        Value::from(cur_id as i64),
        "bufnr('%') should match current buffer id"
    );
}

// ── expand("%:t") / expand("%:e") roundtrip via nvim_buf_set_name ─────────

#[test]
fn test_expand_modifiers_roundtrip() {
    let mut app = build_app(None).unwrap();

    // Set the current buffer name to a known path.
    let cur_handle = {
        let resp = call(&mut app, "nvim_get_current_buf", vec![]);
        assert_ok(resp)
    };
    {
        let resp = call(
            &mut app,
            "nvim_buf_set_name",
            vec![cur_handle, Value::from("/home/user/project/main.rs")],
        );
        assert_ok(resp);
    }

    // expand("%:t") should return "main.rs"
    let tail = {
        let resp = call(
            &mut app,
            "nvim_call_function",
            vec![
                Value::from("expand"),
                Value::Array(vec![Value::from("%:t")]),
            ],
        );
        match assert_ok(resp) {
            Value::String(s) => s.as_str().unwrap_or("").to_owned(),
            other => panic!("expected string, got {other:?}"),
        }
    };
    assert_eq!(tail, "main.rs", "expand('%:t') should be the filename tail");

    // expand("%:e") should return "rs"
    let ext = {
        let resp = call(
            &mut app,
            "nvim_call_function",
            vec![
                Value::from("expand"),
                Value::Array(vec![Value::from("%:e")]),
            ],
        );
        match assert_ok(resp) {
            Value::String(s) => s.as_str().unwrap_or("").to_owned(),
            other => panic!("expected string, got {other:?}"),
        }
    };
    assert_eq!(ext, "rs", "expand('%:e') should be the extension");
}

// ── expand("%:r") strips only the final-component extension ───────────────

#[test]
fn test_expand_root_modifier_respects_path_components() {
    let mut app = build_app(None).unwrap();
    let cur_handle = assert_ok(call(&mut app, "nvim_get_current_buf", vec![]));

    let root_of = |app: &mut crate::app::App, path: &str| -> String {
        assert_ok(call(
            app,
            "nvim_buf_set_name",
            vec![cur_handle.clone(), Value::from(path)],
        ));
        match assert_ok(call(
            app,
            "nvim_call_function",
            vec![
                Value::from("expand"),
                Value::Array(vec![Value::from("%:r")]),
            ],
        )) {
            Value::String(s) => s.as_str().unwrap_or("").to_owned(),
            other => panic!("expected string, got {other:?}"),
        }
    };

    // Normal extension strip.
    assert_eq!(root_of(&mut app, "/home/user/main.rs"), "/home/user/main");
    // A dot in a *directory* name must NOT be treated as an extension.
    assert_eq!(
        root_of(&mut app, "/home/user/proj.v2/main"),
        "/home/user/proj.v2/main"
    );
    // A dotfile has no extension.
    assert_eq!(
        root_of(&mut app, "/home/user/.bashrc"),
        "/home/user/.bashrc"
    );
    // The same with the platform's own separator — `\` on Windows.
    let native = if cfg!(windows) {
        r"C:\home\proj.v2\main"
    } else {
        "/home/proj.v2/main"
    };
    assert_eq!(root_of(&mut app, native), native);
}

// ── line(".") and col(".") are 1-based ────────────────────────────────────

#[test]
fn test_line_col_are_one_based() {
    let mut app = build_app(None).unwrap();

    // Seed content.
    {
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
                Value::Array(vec![
                    Value::from("hello world"),
                    Value::from("second line"),
                    Value::from("third"),
                ]),
            ],
        );
        assert_ok(resp);
    }

    // Move cursor to row=2 (1-based), col=5 via nvim_win_set_cursor.
    {
        let win = {
            let resp = call(&mut app, "nvim_get_current_win", vec![]);
            assert_ok(resp)
        };
        let resp = call(
            &mut app,
            "nvim_win_set_cursor",
            vec![
                win,
                Value::Array(vec![Value::from(2i64), Value::from(4i64)]),
            ],
        );
        assert_ok(resp);
    }

    // line(".") should be 2 (1-based row).
    let line_dot = {
        let resp = call(
            &mut app,
            "nvim_call_function",
            vec![Value::from("line"), Value::Array(vec![Value::from(".")])],
        );
        match assert_ok(resp) {
            Value::Integer(n) => n.as_i64().unwrap(),
            other => panic!("expected integer, got {other:?}"),
        }
    };
    assert_eq!(line_dot, 2, "line('.') should be 2 (1-based)");

    // col(".") should be 5 (char-col 4 + 1).
    let col_dot = {
        let resp = call(
            &mut app,
            "nvim_call_function",
            vec![Value::from("col"), Value::Array(vec![Value::from(".")])],
        );
        match assert_ok(resp) {
            Value::Integer(n) => n.as_i64().unwrap(),
            other => panic!("expected integer, got {other:?}"),
        }
    };
    assert_eq!(col_dot, 5, "col('.') should be 5 (1-based char col)");

    // line("$") should be 3 (total lines).
    let line_dollar = {
        let resp = call(
            &mut app,
            "nvim_call_function",
            vec![Value::from("line"), Value::Array(vec![Value::from("$")])],
        );
        match assert_ok(resp) {
            Value::Integer(n) => n.as_i64().unwrap(),
            other => panic!("expected integer, got {other:?}"),
        }
    };
    assert_eq!(line_dollar, 3, "line('$') should be 3 (total line count)");
}
