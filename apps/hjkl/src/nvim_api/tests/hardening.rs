//! Untrusted RPC input hardening, strict indexing, and reader budget tests.

use super::super::coords::{
    byte_col_to_char_col,
    resolve_line_range,
    resolve_text_col,
    resolve_text_row,
};
use super::super::params::map_get;
use super::super::server::LimitedReader;
use super::*;
use rmpv::Value;
use std::io::Read;

#[test]
fn limited_reader_never_requests_more_than_remaining_budget() {
    struct RecordingReader {
        reads: Vec<usize>,
    }

    impl Read for RecordingReader {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.reads.push(buf.len());
            buf.fill(b'x');
            Ok(buf.len())
        }
    }

    let mut inner = RecordingReader { reads: Vec::new() };
    let reads = {
        let mut reader = LimitedReader::new(&mut inner, 3);
        let mut buf = [0; 16];
        assert_eq!(reader.read(&mut buf).unwrap(), 3);
        assert!(reader.read(&mut buf).is_err());
        assert!(reader.exceeded);
        reader.inner.reads.clone()
    };
    assert_eq!(reads, vec![3]);
}

// ── malformed-input hardening (untrusted RPC) ─────────────────────────

/// A byte-col landing in the middle of a multibyte character must not
/// panic — it snaps down to the previous char boundary.
#[test]
fn test_win_set_cursor_mid_multibyte_col_does_not_panic() {
    let mut app = build_app(None).unwrap();
    // "héllo" — 'é' occupies bytes 1..3, so byte-col 2 is mid-character.
    let resp = call(
        &mut app,
        "nvim_buf_set_lines",
        vec![
            Value::Nil,
            Value::from(0i64),
            Value::from(-1i64),
            Value::Boolean(false),
            Value::Array(vec![Value::from("héllo")]),
        ],
    );
    assert_ok(resp);

    let resp = call(
        &mut app,
        "nvim_win_set_cursor",
        vec![
            Value::Nil,
            Value::Array(vec![Value::from(1i64), Value::from(2i64)]),
        ],
    );
    assert_ok(resp);

    // Cursor snapped down to the char boundary before 'é' → char-col 1
    // → byte-col 1 in nvim_win_get_cursor coordinates.
    let resp = call(&mut app, "nvim_win_get_cursor", vec![Value::Nil]);
    let got = assert_ok(resp);
    assert_eq!(
        got,
        Value::Array(vec![Value::from(1i64), Value::from(1i64)]),
        "mid-char byte-col must snap down to the previous boundary"
    );
}

/// Extreme negative row / line-range values from a hostile client must
/// clamp, not overflow (debug builds would panic on `i64::MIN - 1`).
#[test]
fn test_extreme_negative_values_do_not_overflow() {
    // resolve_line_range with i64::MIN must not overflow, non-strict
    // (clamps) or strict (must still return cleanly, as an `Err`, not
    // panic).
    assert!(resolve_line_range(3, i64::MIN, -1, false).is_ok());
    assert!(resolve_line_range(0, i64::MIN, i64::MIN, false).is_ok());
    assert!(resolve_line_range(3, i64::MIN, -1, true).is_err());
    assert!(resolve_line_range(0, i64::MIN, i64::MIN, true).is_err());

    // nvim_win_set_cursor with row = i64::MIN must not overflow.
    let mut app = build_app(None).unwrap();
    let resp = call(
        &mut app,
        "nvim_win_set_cursor",
        vec![
            Value::Nil,
            Value::Array(vec![Value::from(i64::MIN), Value::from(0i64)]),
        ],
    );
    assert_ok(resp);
}

/// setqflist with a negative lnum/col must clamp to line 1 / col 1
/// instead of wrapping to a huge row.
#[test]
fn test_setqflist_negative_lnum_clamps() {
    let mut app = build_app(None).unwrap();
    let entry = Value::Map(vec![
        (Value::from("filename"), Value::from("f.txt")),
        (Value::from("lnum"), Value::from(-5i64)),
        (Value::from("col"), Value::from(-9i64)),
        (Value::from("text"), Value::from("boom")),
    ]);
    let resp = call(
        &mut app,
        "nvim_call_function",
        vec![
            Value::from("setqflist"),
            Value::Array(vec![Value::Array(vec![entry])]),
        ],
    );
    assert_ok(resp);

    let resp = call(
        &mut app,
        "nvim_call_function",
        vec![Value::from("getqflist"), Value::Array(vec![])],
    );
    let got = assert_ok(resp);
    let Value::Array(list) = got else {
        panic!("getqflist must return an array");
    };
    let Value::Map(m) = &list[0] else {
        panic!("qf entry must be a map");
    };
    assert_eq!(
        map_get(m, "lnum"),
        Some(&Value::from(1i64)),
        "negative lnum must clamp to 1"
    );
    assert_eq!(
        map_get(m, "col"),
        Some(&Value::from(1i64)),
        "negative col must clamp to 1"
    );
}

/// nvim_buf_set_text with start after end must error, not silently
/// duplicate the bytes between the two positions.
#[test]
fn test_buf_set_text_inverted_range_errors() {
    let mut app = build_app(None).unwrap();
    let resp = call(
        &mut app,
        "nvim_buf_set_lines",
        vec![
            Value::Nil,
            Value::from(0i64),
            Value::from(-1i64),
            Value::Boolean(false),
            Value::Array(vec![Value::from("abc"), Value::from("def")]),
        ],
    );
    assert_ok(resp);

    let resp = call(
        &mut app,
        "nvim_buf_set_text",
        vec![
            Value::Nil,
            Value::from(1i64), // start_row AFTER end_row
            Value::from(0i64),
            Value::from(0i64), // end_row
            Value::from(0i64),
            Value::Array(vec![Value::from("X")]),
        ],
    );
    assert_ne!(resp[2], Value::Nil, "inverted range must be an error");

    // View must be untouched.
    let resp = call(
        &mut app,
        "nvim_buf_get_lines",
        vec![
            Value::Nil,
            Value::from(0i64),
            Value::from(-1i64),
            Value::Boolean(false),
        ],
    );
    let got = assert_ok(resp);
    assert_eq!(
        got,
        Value::Array(vec![Value::from("abc"), Value::from("def")]),
        "buffer must be unchanged after a rejected inverted-range edit"
    );
}

/// nvim_buf_get_text with start after end must error (like nvim's
/// E1206), not silently return an empty array — mirroring the
/// inverted-range rejection in nvim_buf_set_text.
#[test]
fn test_buf_get_text_inverted_range_errors() {
    let mut app = build_app(None).unwrap();
    assert_ok(call(
        &mut app,
        "nvim_buf_set_lines",
        vec![
            Value::Nil,
            Value::from(0i64),
            Value::from(-1i64),
            Value::Boolean(false),
            Value::Array(vec![Value::from("abc"), Value::from("def")]),
        ],
    ));

    // start_row AFTER end_row.
    let resp = call(
        &mut app,
        "nvim_buf_get_text",
        vec![
            Value::Nil,
            Value::from(1i64), // start_row
            Value::from(0i64),
            Value::from(0i64), // end_row
            Value::from(0i64),
            Value::Map(vec![]),
        ],
    );
    let msg = match &resp[2] {
        Value::Array(a) => a[1].as_str().unwrap_or_default().to_string(),
        other => panic!("expected an error array, got {other:?}"),
    };
    assert_eq!(msg, "'start' is higher than 'end'");

    // Same row: start_col AFTER end_col must also error.
    let resp = call(
        &mut app,
        "nvim_buf_get_text",
        vec![
            Value::Nil,
            Value::from(0i64), // start_row
            Value::from(2i64), // start_col AFTER end_col
            Value::from(0i64), // end_row
            Value::from(0i64), // end_col
            Value::Map(vec![]),
        ],
    );
    let msg = match &resp[2] {
        Value::Array(a) => a[1].as_str().unwrap_or_default().to_string(),
        other => panic!("expected an error array, got {other:?}"),
    };
    assert_eq!(msg, "start_col must be less than or equal to end_col");
}

#[test]
fn test_nvim_text_coordinate_resolvers_extremes() {
    assert_eq!(resolve_line_range(2, -3, -1, true), Ok((0, 2)));
    assert!(resolve_line_range(2, -4, -1, true).is_err());
    assert_eq!(resolve_line_range(2, -1, -1, true), Ok((2, 2)));
    assert_eq!(resolve_line_range(2, i64::MIN, i64::MAX, false), Ok((0, 2)));
    assert!(resolve_line_range(2, i64::MIN, i64::MAX, true).is_err());

    assert_eq!(resolve_text_row(2, -2), Some(0));
    assert_eq!(resolve_text_row(2, -1), Some(1));
    assert_eq!(resolve_text_row(2, -3), None);
    assert_eq!(resolve_text_row(2, 2), None);
    assert_eq!(resolve_text_row(2, i64::MIN), None);
    assert_eq!(resolve_text_row(2, i64::MAX), None);

    assert_eq!(resolve_text_col(3, -1, false), Some(3));
    assert_eq!(resolve_text_col(3, -4, false), Some(0));
    assert_eq!(resolve_text_col(3, -5, false), None);
    assert_eq!(resolve_text_col(3, i64::MIN, true), Some(0));
    assert_eq!(resolve_text_col(3, i64::MAX, true), Some(3));
    assert_eq!(resolve_text_col(3, i64::MIN, false), None);
    assert_eq!(resolve_text_col(3, i64::MAX, false), None);
}

#[test]
fn test_nvim_buf_get_text_oob_row_is_validation_error() {
    let mut app = build_app(None).unwrap();
    assert_ok(call(
        &mut app,
        "nvim_buf_set_lines",
        vec![
            Value::Nil,
            Value::from(0i64),
            Value::from(-1i64),
            Value::Boolean(false),
            Value::Array(vec![Value::from("abc"), Value::from("def")]),
        ],
    ));
    let resp = call(
        &mut app,
        "nvim_buf_get_text",
        vec![
            Value::Nil,
            Value::from(2i64),
            Value::from(0i64),
            Value::from(2i64),
            Value::from(0i64),
            Value::Map(vec![]),
        ],
    );
    assert_eq!(
        resp[2],
        Value::Array(vec![Value::from(1i64), Value::from("Index out of bounds")])
    );
}

// ── strict_indexing (audit R2, fix 3) ──────────────────────────────────

/// `nvim_buf_get_lines` with `strict_indexing=true` and a `start` beyond
/// the line count must error `"Index out of bounds"`, matching nvim's
/// documented `nvim_buf_get_lines`/`nvim_buf_set_lines` semantics.
#[test]
fn test_nvim_buf_get_lines_strict_oob_errors() {
    let mut app = build_app(None).unwrap();
    call(
        &mut app,
        "nvim_buf_set_lines",
        vec![
            Value::Nil,
            Value::from(0i64),
            Value::from(-1i64),
            Value::Boolean(false),
            Value::Array(vec![Value::from("a"), Value::from("b"), Value::from("c")]),
        ],
    );

    let resp = call(
        &mut app,
        "nvim_buf_get_lines",
        vec![
            Value::Nil,
            Value::from(100i64), // start way past line_count=3
            Value::from(-1i64),
            Value::Boolean(true), // strict_indexing
        ],
    );
    let msg = match &resp[2] {
        Value::Array(a) => a[1].as_str().unwrap_or_default().to_string(),
        other => panic!("expected an error array, got {other:?}"),
    };
    assert_eq!(
        msg, "Index out of bounds",
        "strict OOB must use nvim's exact error text, not a generic \
         'line range out of order' (which non-strict OOB used to trigger \
         too, masking the strict/non-strict distinction)"
    );
}

/// The same out-of-bounds `start` with `strict_indexing=false` must
/// clamp to an empty result instead of erroring — the bug this fix
/// addresses (`resolve_line_range` used to reject `start > line_count`
/// as "line range out of order" unconditionally).
#[test]
fn test_nvim_buf_get_lines_nonstrict_oob_clamps_to_empty() {
    let mut app = build_app(None).unwrap();
    call(
        &mut app,
        "nvim_buf_set_lines",
        vec![
            Value::Nil,
            Value::from(0i64),
            Value::from(-1i64),
            Value::Boolean(false),
            Value::Array(vec![Value::from("a"), Value::from("b"), Value::from("c")]),
        ],
    );

    let resp = call(
        &mut app,
        "nvim_buf_get_lines",
        vec![
            Value::Nil,
            Value::from(100i64),
            Value::from(-1i64),
            Value::Boolean(false), // non-strict
        ],
    );
    let got = assert_ok(resp);
    assert_eq!(
        got,
        Value::Array(vec![]),
        "non-strict OOB start must clamp to an empty range, not error"
    );
}

/// `nvim_buf_set_lines` with `strict_indexing=true` and an OOB `start`
/// must error and must NOT touch the buffer.
#[test]
fn test_nvim_buf_set_lines_strict_oob_errors() {
    let mut app = build_app(None).unwrap();
    call(
        &mut app,
        "nvim_buf_set_lines",
        vec![
            Value::Nil,
            Value::from(0i64),
            Value::from(-1i64),
            Value::Boolean(false),
            Value::Array(vec![Value::from("a"), Value::from("b")]),
        ],
    );

    let resp = call(
        &mut app,
        "nvim_buf_set_lines",
        vec![
            Value::Nil,
            Value::from(100i64),
            Value::from(-1i64),
            Value::Boolean(true), // strict_indexing
            Value::Array(vec![Value::from("X")]),
        ],
    );
    let msg = match &resp[2] {
        Value::Array(a) => a[1].as_str().unwrap_or_default().to_string(),
        other => panic!("expected an error array, got {other:?}"),
    };
    assert_eq!(
        msg, "Index out of bounds",
        "strict OOB must use nvim's exact error text"
    );

    let resp = call(
        &mut app,
        "nvim_buf_get_lines",
        vec![
            Value::Nil,
            Value::from(0i64),
            Value::from(-1i64),
            Value::Boolean(false),
        ],
    );
    assert_eq!(
        assert_ok(resp),
        Value::Array(vec![Value::from("a"), Value::from("b")]),
        "buffer must be unchanged after a rejected strict OOB set_lines"
    );
}

/// `nvim_buf_set_lines` with `strict_indexing=false` and an OOB `start`
/// must clamp to an append at the end of the buffer, matching nvim
/// (previously errored "line range out of order" instead).
#[test]
fn test_nvim_buf_set_lines_nonstrict_oob_appends() {
    let mut app = build_app(None).unwrap();
    call(
        &mut app,
        "nvim_buf_set_lines",
        vec![
            Value::Nil,
            Value::from(0i64),
            Value::from(-1i64),
            Value::Boolean(false),
            Value::Array(vec![Value::from("a"), Value::from("b")]),
        ],
    );

    let resp = call(
        &mut app,
        "nvim_buf_set_lines",
        vec![
            Value::Nil,
            Value::from(100i64),
            Value::from(-1i64),
            Value::Boolean(false), // non-strict
            Value::Array(vec![Value::from("appended")]),
        ],
    );
    assert_ok(resp);

    let resp = call(
        &mut app,
        "nvim_buf_get_lines",
        vec![
            Value::Nil,
            Value::from(0i64),
            Value::from(-1i64),
            Value::Boolean(false),
        ],
    );
    assert_eq!(
        assert_ok(resp),
        Value::Array(vec![
            Value::from("a"),
            Value::from("b"),
            Value::from("appended"),
        ]),
        "non-strict OOB start must clamp to an append, not error"
    );
}

/// In-range calls must be unaffected by the strict/non-strict plumbing,
/// under either flag value.
#[test]
fn test_nvim_buf_get_lines_in_range_unaffected_by_strict() {
    let mut app = build_app(None).unwrap();
    call(
        &mut app,
        "nvim_buf_set_lines",
        vec![
            Value::Nil,
            Value::from(0i64),
            Value::from(-1i64),
            Value::Boolean(false),
            Value::Array(vec![Value::from("a"), Value::from("b"), Value::from("c")]),
        ],
    );

    for strict in [true, false] {
        let resp = call(
            &mut app,
            "nvim_buf_get_lines",
            vec![
                Value::Nil,
                Value::from(0i64),
                Value::from(-1i64),
                Value::Boolean(strict),
            ],
        );
        assert_eq!(
            assert_ok(resp),
            Value::Array(vec![Value::from("a"), Value::from("b"), Value::from("c"),]),
            "in-range get_lines(0,-1) must return all lines regardless of strict={strict}"
        );
    }
}

/// byte_col_to_char_col: boundary snapping and clamping semantics.
#[test]
fn test_byte_col_to_char_col_snapping() {
    // "héllo": h=0, é=1..3, l=3, l=4, o=5.
    assert_eq!(byte_col_to_char_col("héllo", 0), 0);
    assert_eq!(byte_col_to_char_col("héllo", 1), 1);
    assert_eq!(byte_col_to_char_col("héllo", 2), 1, "mid-é snaps down");
    assert_eq!(byte_col_to_char_col("héllo", 3), 2);
    assert_eq!(byte_col_to_char_col("héllo", 999), 5, "clamps to line end");
}
