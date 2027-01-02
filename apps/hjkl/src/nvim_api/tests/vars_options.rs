//! Option value coercion and g:/b:/w: variable tests.

use super::super::options::coerce_option_display;
use super::*;
use rmpv::Value;

// ── nvim_get_option_value / nvim_set_option_value ─────────────────────────

/// Helper: call nvim_set_option_value(name, value, nil).
fn set_opt(app: &mut crate::app::App, name: &str, value: Value) -> Vec<Value> {
    call(
        app,
        "nvim_set_option_value",
        vec![Value::from(name), value, Value::Nil],
    )
}

/// Helper: call nvim_get_option_value(name, nil).
fn get_opt(app: &mut crate::app::App, name: &str) -> Vec<Value> {
    call(
        app,
        "nvim_get_option_value",
        vec![Value::from(name), Value::Nil],
    )
}

#[test]
fn test_set_bool_option_true_then_get_returns_boolean_true() {
    let mut app = build_app(None).unwrap();

    // Ensure `number` is off first.
    assert_ok(set_opt(&mut app, "number", Value::Boolean(false)));

    // Set to true.
    assert_ok(set_opt(&mut app, "number", Value::Boolean(true)));

    let result = assert_ok(get_opt(&mut app, "number"));
    assert_eq!(
        result,
        Value::Boolean(true),
        "nvim_get_option_value('number') should be Boolean(true)"
    );
}

#[test]
fn test_set_bool_option_false_then_get_returns_boolean_false() {
    let mut app = build_app(None).unwrap();

    // Set number on first, then off.
    assert_ok(set_opt(&mut app, "number", Value::Boolean(true)));
    assert_ok(set_opt(&mut app, "number", Value::Boolean(false)));

    let result = assert_ok(get_opt(&mut app, "number"));
    assert_eq!(
        result,
        Value::Boolean(false),
        "nvim_get_option_value('number') should be Boolean(false)"
    );
}

#[test]
fn test_set_int_option_then_get_returns_integer() {
    let mut app = build_app(None).unwrap();

    assert_ok(set_opt(
        &mut app,
        "shiftwidth",
        Value::Integer(rmpv::Integer::from(8i64)),
    ));

    let result = assert_ok(get_opt(&mut app, "shiftwidth"));
    assert_eq!(
        result,
        Value::Integer(rmpv::Integer::from(8i64)),
        "nvim_get_option_value('shiftwidth') should be Integer(8)"
    );
}

#[test]
fn test_set_string_option_then_get_returns_unquoted_string() {
    let mut app = build_app(None).unwrap();

    assert_ok(set_opt(&mut app, "makeprg", Value::from("cargo build")));

    let result = assert_ok(get_opt(&mut app, "makeprg"));
    assert_eq!(
        result,
        Value::from("cargo build"),
        "nvim_get_option_value('makeprg') should return 'cargo build' (unquoted)"
    );
}

#[test]
fn test_get_unknown_option_returns_error() {
    let mut app = build_app(None).unwrap();

    let resp = get_opt(&mut app, "totally_unknown_option_xyz");
    // resp[2] must NOT be Nil (it should be an error array).
    assert_ne!(
        resp[2],
        Value::Nil,
        "nvim_get_option_value of unknown option must return an error"
    );
}

#[test]
fn test_set_unknown_option_returns_error() {
    let mut app = build_app(None).unwrap();

    let resp = set_opt(&mut app, "totally_unknown_option_xyz", Value::Boolean(true));
    assert_ne!(
        resp[2],
        Value::Nil,
        "nvim_set_option_value of unknown option must return an error"
    );
}

#[test]
fn test_coerce_option_display_on_off() {
    assert_eq!(coerce_option_display("on"), Value::Boolean(true));
    assert_eq!(coerce_option_display("off"), Value::Boolean(false));
}

#[test]
fn test_coerce_option_display_integer() {
    assert_eq!(
        coerce_option_display("8"),
        Value::Integer(rmpv::Integer::from(8i64))
    );
    assert_eq!(
        coerce_option_display("0"),
        Value::Integer(rmpv::Integer::from(0i64))
    );
}

#[test]
fn test_coerce_option_display_quoted_string() {
    // query_option_value returns `"cargo build"` (with outer quotes) for makeprg.
    assert_eq!(
        coerce_option_display("\"cargo build\""),
        Value::from("cargo build")
    );
    // Empty quoted string.
    assert_eq!(coerce_option_display("\"\""), Value::from(""));
}

#[test]
fn test_coerce_option_display_unquoted_string_passthrough() {
    // Non-boolean, non-integer, not quoted → pass through.
    assert_eq!(coerce_option_display("auto"), Value::from("auto"));
    assert_eq!(coerce_option_display("manual"), Value::from("manual"));
}

// ── nvim_set_var / nvim_get_var / nvim_del_var (global g:) ───────────────

#[test]
fn test_nvim_gvar_string_roundtrip() {
    let mut app = build_app(None).unwrap();

    // set "mykey" = "hello"
    {
        let resp = call(
            &mut app,
            "nvim_set_var",
            vec![Value::from("mykey"), Value::from("hello")],
        );
        assert_ok(resp);
    }

    // get "mykey" should return "hello"
    let result = {
        let resp = call(&mut app, "nvim_get_var", vec![Value::from("mykey")]);
        assert_ok(resp)
    };
    assert_eq!(result, Value::from("hello"), "gvar string round-trip");
}

#[test]
fn test_nvim_gvar_integer_roundtrip() {
    let mut app = build_app(None).unwrap();

    {
        let resp = call(
            &mut app,
            "nvim_set_var",
            vec![
                Value::from("counter"),
                Value::Integer(rmpv::Integer::from(42i64)),
            ],
        );
        assert_ok(resp);
    }

    let result = {
        let resp = call(&mut app, "nvim_get_var", vec![Value::from("counter")]);
        assert_ok(resp)
    };
    assert_eq!(
        result,
        Value::Integer(rmpv::Integer::from(42i64)),
        "gvar integer round-trip"
    );
}

#[test]
fn test_nvim_gvar_get_missing_returns_error() {
    let mut app = build_app(None).unwrap();

    let resp = call(&mut app, "nvim_get_var", vec![Value::from("no_such_key")]);
    assert_ne!(resp[2], Value::Nil, "get missing gvar should return error");
}

#[test]
fn test_nvim_gvar_del_then_get_returns_error() {
    let mut app = build_app(None).unwrap();

    // set, del, get → error
    assert_ok(call(
        &mut app,
        "nvim_set_var",
        vec![Value::from("tmp"), Value::from("x")],
    ));
    assert_ok(call(&mut app, "nvim_del_var", vec![Value::from("tmp")]));
    let resp = call(&mut app, "nvim_get_var", vec![Value::from("tmp")]);
    assert_ne!(resp[2], Value::Nil, "get after del should return error");
}

// ── nvim_buf_set_var / nvim_buf_get_var / nvim_buf_del_var (b:) ─────────

#[test]
fn test_nvim_bvar_roundtrip_on_current_buf() {
    let mut app = build_app(None).unwrap();

    let cur_buf = {
        let resp = call(&mut app, "nvim_get_current_buf", vec![]);
        assert_ok(resp)
    };

    // set var on current buffer
    {
        let resp = call(
            &mut app,
            "nvim_buf_set_var",
            vec![
                cur_buf.clone(),
                Value::from("bufkey"),
                Value::from("bufval"),
            ],
        );
        assert_ok(resp);
    }

    // get var back
    let result = {
        let resp = call(
            &mut app,
            "nvim_buf_get_var",
            vec![cur_buf, Value::from("bufkey")],
        );
        assert_ok(resp)
    };
    assert_eq!(
        result,
        Value::from("bufval"),
        "bvar round-trip on current buf"
    );
}

#[test]
fn test_nvim_bvar_isolation_across_buffers() {
    let mut app = build_app(None).unwrap();

    // Get current (buf A) handle.
    let buf_a = {
        let resp = call(&mut app, "nvim_get_current_buf", vec![]);
        assert_ok(resp)
    };

    // Create a second buffer (buf B).
    let buf_b = {
        let resp = call(
            &mut app,
            "nvim_create_buf",
            vec![Value::Boolean(true), Value::Boolean(false)],
        );
        assert_ok(resp)
    };

    // Set a var on buf A.
    assert_ok(call(
        &mut app,
        "nvim_buf_set_var",
        vec![
            buf_a.clone(),
            Value::from("shared_name"),
            Value::from("value_a"),
        ],
    ));

    // Set a DIFFERENT value for the same name on buf B.
    assert_ok(call(
        &mut app,
        "nvim_buf_set_var",
        vec![
            buf_b.clone(),
            Value::from("shared_name"),
            Value::from("value_b"),
        ],
    ));

    // buf A's var should still be "value_a".
    let val_a = assert_ok(call(
        &mut app,
        "nvim_buf_get_var",
        vec![buf_a, Value::from("shared_name")],
    ));
    assert_eq!(val_a, Value::from("value_a"), "buf A var should be value_a");

    // buf B's var should be "value_b".
    let val_b = assert_ok(call(
        &mut app,
        "nvim_buf_get_var",
        vec![buf_b, Value::from("shared_name")],
    ));
    assert_eq!(val_b, Value::from("value_b"), "buf B var should be value_b");
}

#[test]
fn test_nvim_bvar_get_missing_returns_error() {
    let mut app = build_app(None).unwrap();

    let cur_buf = {
        let resp = call(&mut app, "nvim_get_current_buf", vec![]);
        assert_ok(resp)
    };

    let resp = call(
        &mut app,
        "nvim_buf_get_var",
        vec![cur_buf, Value::from("no_such_bvar")],
    );
    assert_ne!(resp[2], Value::Nil, "get missing bvar should return error");
}

// ── nvim_win_set_var / nvim_win_get_var / nvim_win_del_var (w:) ─────────

#[test]
fn test_nvim_wvar_roundtrip_on_current_win() {
    let mut app = build_app(None).unwrap();

    let cur_win = {
        let resp = call(&mut app, "nvim_get_current_win", vec![]);
        assert_ok(resp)
    };

    // set var on current window
    {
        let resp = call(
            &mut app,
            "nvim_win_set_var",
            vec![
                cur_win.clone(),
                Value::from("winkey"),
                Value::from("winval"),
            ],
        );
        assert_ok(resp);
    }

    // get var back
    let result = {
        let resp = call(
            &mut app,
            "nvim_win_get_var",
            vec![cur_win, Value::from("winkey")],
        );
        assert_ok(resp)
    };
    assert_eq!(
        result,
        Value::from("winval"),
        "wvar round-trip on current win"
    );
}

#[test]
fn test_nvim_wvar_get_missing_returns_error() {
    let mut app = build_app(None).unwrap();

    let cur_win = {
        let resp = call(&mut app, "nvim_get_current_win", vec![]);
        assert_ok(resp)
    };

    let resp = call(
        &mut app,
        "nvim_win_get_var",
        vec![cur_win, Value::from("no_such_wvar")],
    );
    assert_ne!(resp[2], Value::Nil, "get missing wvar should return error");
}
