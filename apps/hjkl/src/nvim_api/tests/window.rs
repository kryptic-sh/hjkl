//! Window handle, focus, buffer-binding, cursor, and dimension tests.

use super::super::wire::WINDOW_EXT;
use super::*;
use rmpv::Value;

// ── window tests ──────────────────────────────────────────────────────

#[test]
fn test_nvim_list_wins_grows_after_vsplit() {
    let mut app = build_app(None).unwrap();

    // Before split: exactly 1 window.
    let before = {
        let resp = call(&mut app, "nvim_list_wins", vec![]);
        match assert_ok(resp) {
            Value::Array(v) => v.len(),
            other => panic!("expected array, got {other:?}"),
        }
    };
    assert_eq!(before, 1);

    // Create a second window via vsplit.
    {
        let resp = call(&mut app, "nvim_command", vec![Value::from("vsplit")]);
        assert_ok(resp);
    }

    let after = {
        let resp = call(&mut app, "nvim_list_wins", vec![]);
        match assert_ok(resp) {
            Value::Array(v) => v.len(),
            other => panic!("expected array, got {other:?}"),
        }
    };
    assert_eq!(after, before + 1, "list_wins should grow by 1 after vsplit");
}

#[test]
fn test_nvim_get_current_win_in_list() {
    let mut app = build_app(None).unwrap();

    // Create a second window.
    {
        let resp = call(&mut app, "nvim_command", vec![Value::from("vsplit")]);
        assert_ok(resp);
    }

    let cur_win = {
        let resp = call(&mut app, "nvim_get_current_win", vec![]);
        assert_ok(resp)
    };

    let wins = {
        let resp = call(&mut app, "nvim_list_wins", vec![]);
        match assert_ok(resp) {
            Value::Array(v) => v,
            other => panic!("expected array, got {other:?}"),
        }
    };

    assert_eq!(wins.len(), 2);
    assert!(
        wins.contains(&cur_win),
        "current window should be in the list"
    );
}

#[test]
fn test_nvim_set_current_win_switches_focus() {
    let mut app = build_app(None).unwrap();

    // Create a second window.
    {
        let resp = call(&mut app, "nvim_command", vec![Value::from("vsplit")]);
        assert_ok(resp);
    }

    let wins = {
        let resp = call(&mut app, "nvim_list_wins", vec![]);
        match assert_ok(resp) {
            Value::Array(v) => v,
            other => panic!("expected array, got {other:?}"),
        }
    };
    assert_eq!(wins.len(), 2);

    // Find the window that is NOT focused.
    let cur_win = {
        let resp = call(&mut app, "nvim_get_current_win", vec![]);
        assert_ok(resp)
    };
    let other_win = wins.iter().find(|w| **w != cur_win).unwrap().clone();

    // Switch to the other window.
    {
        let resp = call(&mut app, "nvim_set_current_win", vec![other_win.clone()]);
        assert_ok(resp);
    }

    // Current win should now be the other one.
    let new_cur = {
        let resp = call(&mut app, "nvim_get_current_win", vec![]);
        assert_ok(resp)
    };
    assert_eq!(
        new_cur, other_win,
        "focus should have moved to the other window"
    );
    assert_ne!(new_cur, cur_win);
}

#[test]
fn test_nvim_win_get_buf_returns_handle() {
    let mut app = build_app(None).unwrap();

    // Create a second window.
    {
        let resp = call(&mut app, "nvim_command", vec![Value::from("vsplit")]);
        assert_ok(resp);
    }

    // Get the current window and its buffer.
    let cur_win = {
        let resp = call(&mut app, "nvim_get_current_win", vec![]);
        assert_ok(resp)
    };

    let buf_from_win = {
        let resp = call(&mut app, "nvim_win_get_buf", vec![cur_win]);
        assert_ok(resp)
    };

    let cur_buf = {
        let resp = call(&mut app, "nvim_get_current_buf", vec![]);
        assert_ok(resp)
    };

    assert_eq!(
        buf_from_win, cur_buf,
        "nvim_win_get_buf for focused win should equal nvim_get_current_buf"
    );
}

#[test]
fn setting_buffer_zero_current_from_a_dock_changes_nothing() {
    let mut app = build_app(None).unwrap();
    for cmd in ["cgetexpr \"x:1:y\"", "copen"] {
        assert_ok(call(&mut app, "nvim_command", vec![Value::from(cmd)]));
    }
    let win = app.nvim_current_window_id();
    let buf = app.nvim_current_buffer_id();
    assert!(!app.nvim_buffer_ids().contains(&buf), "the dock is focused");

    for zero in [buf_handle(0), Value::from(0)] {
        assert_ok(call(&mut app, "nvim_set_current_buf", vec![zero]));
        assert_eq!(app.nvim_current_window_id(), win);
        assert_eq!(app.nvim_current_buffer_id(), buf);
    }
}

#[test]
fn a_dock_buffer_is_refused_in_every_request_that_shows_a_buffer() {
    let mut app = build_app(None).unwrap();
    let editor = app.nvim_current_window_id();
    for cmd in ["cgetexpr \"x:1:y\"", "copen"] {
        assert_ok(call(&mut app, "nvim_command", vec![Value::from(cmd)]));
    }
    let listed = app.nvim_buffer_ids();
    let dock_buf = app
        .nvim_window_ids()
        .into_iter()
        .filter_map(|win| app.nvim_window_buffer_id(win))
        .find(|buf| !listed.contains(buf))
        .expect("the dock shows a buffer that is not listed");

    let set_win = call(
        &mut app,
        "nvim_win_set_buf",
        vec![make_win_param(editor), buf_handle(dock_buf)],
    );
    assert_ne!(set_win[2], Value::Nil, "nvim_win_set_buf must refuse");
    assert_ok(call(
        &mut app,
        "nvim_set_current_win",
        vec![make_win_param(editor)],
    ));
    let set_cur = call(&mut app, "nvim_set_current_buf", vec![buf_handle(dock_buf)]);
    assert_ne!(set_cur[2], Value::Nil, "nvim_set_current_buf must refuse");
}

#[test]
fn test_nvim_win_set_buf_redirects_window() {
    let mut app = build_app(None).unwrap();

    // Create a new scratch buffer.
    let new_buf = {
        let resp = call(
            &mut app,
            "nvim_create_buf",
            vec![Value::Boolean(true), Value::Boolean(false)],
        );
        assert_ok(resp)
    };

    // Create a second window.
    {
        let resp = call(&mut app, "nvim_command", vec![Value::from("vsplit")]);
        assert_ok(resp);
    }

    let wins = {
        let resp = call(&mut app, "nvim_list_wins", vec![]);
        match assert_ok(resp) {
            Value::Array(v) => v,
            other => panic!("expected array, got {other:?}"),
        }
    };

    // Pick the non-focused window.
    let cur_win = {
        let resp = call(&mut app, "nvim_get_current_win", vec![]);
        assert_ok(resp)
    };
    let other_win = wins.iter().find(|w| **w != cur_win).unwrap().clone();

    // Point the other window at the new buffer.
    {
        let resp = call(
            &mut app,
            "nvim_win_set_buf",
            vec![other_win.clone(), new_buf.clone()],
        );
        assert_ok(resp);
    }

    // Verify: nvim_win_get_buf for that window should return new_buf.
    let win_buf = {
        let resp = call(&mut app, "nvim_win_get_buf", vec![other_win]);
        assert_ok(resp)
    };
    assert_eq!(
        win_buf, new_buf,
        "window should now point at the new buffer"
    );
}

#[test]
fn test_nvim_win_cursor_roundtrip_for_specific_window() {
    let mut app = build_app(None).unwrap();

    // Seed the buffer with some lines so we can set a non-trivial cursor.
    {
        let buf_handle = {
            let resp = call(&mut app, "nvim_get_current_buf", vec![]);
            assert_ok(resp)
        };
        let resp = call(
            &mut app,
            "nvim_buf_set_lines",
            vec![
                buf_handle,
                Value::from(0i64),
                Value::from(-1i64),
                Value::Boolean(false),
                Value::Array(vec![
                    Value::from("first line"),
                    Value::from("second line"),
                    Value::from("third line"),
                ]),
            ],
        );
        assert_ok(resp);
    }

    // Create a second window.
    {
        let resp = call(&mut app, "nvim_command", vec![Value::from("vsplit")]);
        assert_ok(resp);
    }

    let cur_win = {
        let resp = call(&mut app, "nvim_get_current_win", vec![]);
        assert_ok(resp)
    };

    // Set cursor to row 2, col 3 (1-based row, byte-col).
    {
        let resp = call(
            &mut app,
            "nvim_win_set_cursor",
            vec![
                cur_win.clone(),
                Value::Array(vec![Value::from(2i64), Value::from(3i64)]),
            ],
        );
        assert_ok(resp);
    }

    // Get cursor back and verify.
    let cursor = {
        let resp = call(&mut app, "nvim_win_get_cursor", vec![cur_win]);
        match assert_ok(resp) {
            Value::Array(v) => v,
            other => panic!("expected array, got {other:?}"),
        }
    };
    assert_eq!(
        cursor[0],
        Value::from(2i64),
        "cursor row should be 2 (1-based)"
    );
    assert_eq!(
        cursor[1],
        Value::from(3i64),
        "cursor col should be 3 (byte-col)"
    );
}

#[test]
fn test_make_win_param_is_window_ext() {
    let handle = make_win_param(42);
    match &handle {
        Value::Ext(tag, bytes) => {
            assert_eq!(*tag, WINDOW_EXT);
            let mut cur = std::io::Cursor::new(bytes.as_slice());
            let inner = rmpv::decode::read_value(&mut cur).unwrap();
            assert_eq!(inner.as_u64(), Some(42));
        }
        other => panic!("expected Ext window handle, got {other:?}"),
    }
}

// ── nvim_win_get_height / get_width / set_height / set_width ─────────

#[test]
fn test_nvim_win_get_height_single_window() {
    // A single window in an 80×24 headless terminal should report height 23
    // (24 total minus 1 status-line row, matching neovim convention).
    let mut app = build_app(None).unwrap();
    let win = {
        let resp = call(&mut app, "nvim_get_current_win", vec![]);
        assert_ok(resp)
    };
    let h = {
        let resp = call(&mut app, "nvim_win_get_height", vec![win]);
        match assert_ok(resp) {
            Value::Integer(n) => n.as_i64().unwrap(),
            other => panic!("expected integer, got {other:?}"),
        }
    };
    assert_eq!(
        h, 23,
        "single window height should be 23 (24 - 1 status row)"
    );
}

#[test]
fn test_nvim_win_get_width_single_window() {
    // A single window should report the full 80 columns.
    let mut app = build_app(None).unwrap();
    let win = {
        let resp = call(&mut app, "nvim_get_current_win", vec![]);
        assert_ok(resp)
    };
    let w = {
        let resp = call(&mut app, "nvim_win_get_width", vec![win]);
        match assert_ok(resp) {
            Value::Integer(n) => n.as_i64().unwrap(),
            other => panic!("expected integer, got {other:?}"),
        }
    };
    assert_eq!(w, 80, "single window width should be 80");
}

#[test]
fn test_nvim_win_get_width_after_vsplit_sums_to_total() {
    // After vsplit: two windows. Their widths + 1 separator should equal 80.
    let mut app = build_app(None).unwrap();
    {
        let resp = call(&mut app, "nvim_command", vec![Value::from("vsplit")]);
        assert_ok(resp);
    }
    let wins = {
        let resp = call(&mut app, "nvim_list_wins", vec![]);
        match assert_ok(resp) {
            Value::Array(v) => v,
            other => panic!("expected array, got {other:?}"),
        }
    };
    assert_eq!(wins.len(), 2);

    let w0 = {
        let resp = call(&mut app, "nvim_win_get_width", vec![wins[0].clone()]);
        match assert_ok(resp) {
            Value::Integer(n) => n.as_i64().unwrap(),
            other => panic!("expected integer, got {other:?}"),
        }
    };
    let w1 = {
        let resp = call(&mut app, "nvim_win_get_width", vec![wins[1].clone()]);
        match assert_ok(resp) {
            Value::Integer(n) => n.as_i64().unwrap(),
            other => panic!("expected integer, got {other:?}"),
        }
    };
    // w0 + 1 (separator) + w1 == 80
    assert_eq!(
        w0 + 1 + w1,
        80,
        "window widths + separator must sum to 80, got {w0} + 1 + {w1}"
    );
    // Both should be approximately half.
    assert!(
        (30..=50).contains(&w0),
        "left width should be near half, got {w0}"
    );
    assert!(
        (30..=50).contains(&w1),
        "right width should be near half, got {w1}"
    );
}

#[test]
fn test_nvim_win_get_height_after_vsplit_unchanged() {
    // After vsplit: both windows should still have height 23.
    let mut app = build_app(None).unwrap();
    {
        let resp = call(&mut app, "nvim_command", vec![Value::from("vsplit")]);
        assert_ok(resp);
    }
    let wins = {
        let resp = call(&mut app, "nvim_list_wins", vec![]);
        match assert_ok(resp) {
            Value::Array(v) => v,
            other => panic!("expected array, got {other:?}"),
        }
    };
    for win in &wins {
        let h = {
            let resp = call(&mut app, "nvim_win_get_height", vec![win.clone()]);
            match assert_ok(resp) {
                Value::Integer(n) => n.as_i64().unwrap(),
                other => panic!("expected integer, got {other:?}"),
            }
        };
        assert_eq!(h, 23, "after vsplit, height should remain 23, got {h}");
    }
}

#[test]
fn test_nvim_win_get_height_after_split_sums_to_total() {
    // After :split (horizontal): heights + 1 separator == 23.
    let mut app = build_app(None).unwrap();
    {
        let resp = call(&mut app, "nvim_command", vec![Value::from("split")]);
        assert_ok(resp);
    }
    let wins = {
        let resp = call(&mut app, "nvim_list_wins", vec![]);
        match assert_ok(resp) {
            Value::Array(v) => v,
            other => panic!("expected array, got {other:?}"),
        }
    };
    assert_eq!(wins.len(), 2);
    let h0 = {
        let resp = call(&mut app, "nvim_win_get_height", vec![wins[0].clone()]);
        match assert_ok(resp) {
            Value::Integer(n) => n.as_i64().unwrap(),
            other => panic!("expected integer, got {other:?}"),
        }
    };
    let h1 = {
        let resp = call(&mut app, "nvim_win_get_height", vec![wins[1].clone()]);
        match assert_ok(resp) {
            Value::Integer(n) => n.as_i64().unwrap(),
            other => panic!("expected integer, got {other:?}"),
        }
    };
    assert_eq!(
        h0 + 1 + h1,
        23,
        "window heights + separator must sum to 23, got {h0} + 1 + {h1}"
    );
}

#[test]
fn test_nvim_win_set_width_moves_split_toward_target() {
    // After vsplit: request that the focused window become 30 cols wide.
    // The resulting width should be closer to 30 than the original ~40.
    let mut app = build_app(None).unwrap();
    {
        let resp = call(&mut app, "nvim_command", vec![Value::from("vsplit")]);
        assert_ok(resp);
    }
    let cur_win = {
        let resp = call(&mut app, "nvim_get_current_win", vec![]);
        assert_ok(resp)
    };

    // Current width before set.
    let w_before = {
        let resp = call(&mut app, "nvim_win_get_width", vec![cur_win.clone()]);
        match assert_ok(resp) {
            Value::Integer(n) => n.as_i64().unwrap(),
            other => panic!("expected integer, got {other:?}"),
        }
    };

    // Set width to 30.
    {
        let resp = call(
            &mut app,
            "nvim_win_set_width",
            vec![cur_win.clone(), Value::from(30i64)],
        );
        assert_ok(resp);
    }

    let w_after = {
        let resp = call(&mut app, "nvim_win_get_width", vec![cur_win]);
        match assert_ok(resp) {
            Value::Integer(n) => n.as_i64().unwrap(),
            other => panic!("expected integer, got {other:?}"),
        }
    };

    // After set_width(30): width should have moved toward 30 (or stay 30).
    // The ratio math gives us ratio = 30/80 = 0.375; headless rect gives
    // a_w = round(80 * 0.375) = 30, minus separator = 29.
    // Either way, it must be less than the original ~40.
    assert!(
        (w_after as i64 - 30).abs() <= (w_before as i64 - 30).abs(),
        "width should move toward 30: before={w_before}, after={w_after}"
    );
}

#[test]
fn test_nvim_win_set_height_single_window_noop() {
    // Single window has no enclosing horizontal split → set_height is a no-op.
    let mut app = build_app(None).unwrap();
    let win = {
        let resp = call(&mut app, "nvim_get_current_win", vec![]);
        assert_ok(resp)
    };
    // set_height on a single window should return Ok(Nil) without error.
    let resp = call(
        &mut app,
        "nvim_win_set_height",
        vec![win, Value::from(10i64)],
    );
    assert_ok(resp);
}

#[test]
fn test_nvim_win_get_height_invalid_window_returns_err() {
    let mut app = build_app(None).unwrap();
    let resp = call(&mut app, "nvim_win_get_height", vec![make_win_param(9999)]);
    assert!(
        resp[2] != Value::Nil,
        "invalid window id should return an error"
    );
}

#[test]
fn test_nvim_win_get_width_invalid_window_returns_err() {
    let mut app = build_app(None).unwrap();
    let resp = call(&mut app, "nvim_win_get_width", vec![make_win_param(9999)]);
    assert!(
        resp[2] != Value::Nil,
        "invalid window id should return an error"
    );
}
