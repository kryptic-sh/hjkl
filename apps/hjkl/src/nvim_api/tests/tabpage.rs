//! Tabpage listing, switching, validity, and window-list tests.

use super::super::wire::{
    TABPAGE_EXT,
    WINDOW_EXT,
};
use super::*;
use rmpv::Value;

// ── tabpage helpers ───────────────────────────────────────────────────

fn make_tab_param(id: u64) -> Value {
    tab_handle(id)
}

fn decode_tab_id(v: &Value) -> u64 {
    match v {
        Value::Ext(tag, bytes) => {
            assert_eq!(*tag, TABPAGE_EXT);
            let mut c = std::io::Cursor::new(bytes.as_slice());
            rmpv::decode::read_value(&mut c)
                .unwrap()
                .as_u64()
                .expect("tab id")
        }
        other => panic!("expected tabpage Ext handle, got {other:?}"),
    }
}

// ── tabpage tests ─────────────────────────────────────────────────────

#[test]
fn test_nvim_list_tabpages_starts_with_one() {
    let mut app = build_app(None).unwrap();
    let resp = call(&mut app, "nvim_list_tabpages", vec![]);
    let tabs = match assert_ok(resp) {
        Value::Array(v) => v,
        other => panic!("expected array, got {other:?}"),
    };
    assert_eq!(tabs.len(), 1, "fresh app should have 1 tab");
    // Entries must be TABPAGE_EXT handles.
    for t in &tabs {
        decode_tab_id(t);
    }
}

#[test]
fn test_nvim_list_tabpages_grows_after_tabnew() {
    let mut app = build_app(None).unwrap();

    // Before tabnew.
    let before = {
        let resp = call(&mut app, "nvim_list_tabpages", vec![]);
        match assert_ok(resp) {
            Value::Array(v) => v.len(),
            other => panic!("expected array, got {other:?}"),
        }
    };

    // Open a second tab.
    {
        let resp = call(&mut app, "nvim_command", vec![Value::from("tabnew")]);
        assert_ok(resp);
    }

    let after = {
        let resp = call(&mut app, "nvim_list_tabpages", vec![]);
        match assert_ok(resp) {
            Value::Array(v) => v.len(),
            other => panic!("expected array, got {other:?}"),
        }
    };
    assert_eq!(
        after,
        before + 1,
        "list_tabpages should grow by 1 after tabnew"
    );
    assert_eq!(after, 2, "should have exactly 2 tabs");
}

#[test]
fn test_nvim_get_current_tabpage_and_set_switches() {
    let mut app = build_app(None).unwrap();

    // Open a second tab so we have two.
    {
        let resp = call(&mut app, "nvim_command", vec![Value::from("tabnew")]);
        assert_ok(resp);
    }

    // We should now be on tab 1 (0-indexed).
    let cur = {
        let resp = call(&mut app, "nvim_get_current_tabpage", vec![]);
        assert_ok(resp)
    };
    let cur_id = decode_tab_id(&cur);
    assert_eq!(cur_id, 1, "after tabnew the active tab index should be 1");

    // Switch back to tab 0.
    {
        let resp = call(
            &mut app,
            "nvim_set_current_tabpage",
            vec![make_tab_param(0)],
        );
        assert_ok(resp);
    }

    let new_cur = {
        let resp = call(&mut app, "nvim_get_current_tabpage", vec![]);
        assert_ok(resp)
    };
    assert_eq!(decode_tab_id(&new_cur), 0, "should be back on tab 0");
}

#[test]
fn test_nvim_set_current_tabpage_invalid_returns_err() {
    let mut app = build_app(None).unwrap();
    // Only 1 tab; index 99 is invalid.
    let resp = call(
        &mut app,
        "nvim_set_current_tabpage",
        vec![make_tab_param(99)],
    );
    assert!(
        resp[2] != Value::Nil,
        "invalid tabpage should return an error"
    );
}

#[test]
fn test_nvim_tabpage_list_wins_returns_at_least_one() {
    let mut app = build_app(None).unwrap();

    // Tab 0 — the initial tab — should have exactly one window.
    let wins = {
        let resp = call(&mut app, "nvim_tabpage_list_wins", vec![make_tab_param(0)]);
        match assert_ok(resp) {
            Value::Array(v) => v,
            other => panic!("expected array, got {other:?}"),
        }
    };
    assert!(!wins.is_empty(), "tab 0 must have at least 1 window");
    // Each entry must be a WINDOW_EXT handle.
    for w in &wins {
        match w {
            Value::Ext(tag, _) => assert_eq!(*tag, WINDOW_EXT),
            other => panic!("expected window Ext handle, got {other:?}"),
        }
    }
}

#[test]
fn test_nvim_tabpage_is_valid() {
    let mut app = build_app(None).unwrap();

    let valid = {
        let resp = call(&mut app, "nvim_tabpage_is_valid", vec![make_tab_param(0)]);
        match assert_ok(resp) {
            Value::Boolean(b) => b,
            other => panic!("expected boolean, got {other:?}"),
        }
    };
    assert!(valid, "tab 0 should be valid");

    let invalid = {
        let resp = call(&mut app, "nvim_tabpage_is_valid", vec![make_tab_param(99)]);
        match assert_ok(resp) {
            Value::Boolean(b) => b,
            other => panic!("expected boolean, got {other:?}"),
        }
    };
    assert!(!invalid, "tab 99 should be invalid");
}
