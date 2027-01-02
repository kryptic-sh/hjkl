//! Shared helpers and submodules for the Neovim msgpack-RPC API tests.

use super::server::build_app;
use super::wire::BUFFER_EXT;
use super::*;
use rmpv::Value;

mod buffer;
mod hardening;
mod keys_input;
mod lists;
mod origin;
mod run_loop;
mod tabpage;
mod vars_options;
mod window;

/// Decode a buffer ext handle back to its u64 id.
fn decode_buf_id(v: &Value) -> u64 {
    match v {
        Value::Ext(tag, bytes) => {
            assert_eq!(*tag, BUFFER_EXT, "expected a buffer ext handle");
            let mut c = std::io::Cursor::new(bytes.as_slice());
            rmpv::decode::read_value(&mut c)
                .expect("decode ext id")
                .as_u64()
                .expect("buffer id must be an unsigned integer")
        }
        other => panic!("expected Ext buffer handle, got {other:?}"),
    }
}

/// Decode the msgpack-rpc response written to `out` and return
/// `[type, msgid, error, result]` as a `Vec<Value>`.
fn decode_response(out: &[u8]) -> Vec<Value> {
    let mut cursor = std::io::Cursor::new(out);
    match rmpv::decode::read_value(&mut cursor).expect("decode_response") {
        Value::Array(arr) => arr,
        other => panic!("expected array response, got {other:?}"),
    }
}

fn call(app: &mut crate::app::App, method: &str, params: Vec<Value>) -> Vec<Value> {
    let mut out: Vec<u8> = Vec::new();
    let mut quit = false;
    dispatch(app, &mut quit, method, &Value::Array(params), &mut out, 1).expect("dispatch error");
    decode_response(&out)
}

/// Assert a response is a success (error slot is Nil) and return the result.
fn assert_ok(resp: Vec<Value>) -> Value {
    assert_eq!(resp[2], Value::Nil, "expected no error, got {:?}", resp[2]);
    resp[3].clone()
}

/// Encode a window handle `Value::Ext(WINDOW_EXT, encode_id(id))` suitable
/// for passing as a param to dispatch.
fn make_win_param(id: u64) -> Value {
    win_handle(id)
}
