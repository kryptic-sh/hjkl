//! The server's lifetime: building the `App` and running the message loop.

use std::io::{
    Read,
    Write,
};
use std::path::PathBuf;

use anyhow::Result;
use rmpv::Value;

use crate::non_tty::teardown;

use super::dispatch;
use super::wire::err;

/// Maximum bytes the msgpack-RPC reader will accept in a single message.
/// Matching the JSON-RPC line cap, oversized messages close the RPC session.
const MAX_MSG_SIZE: u64 = 64 * 1024 * 1024; // 64 MiB

// ── App construction ──────────────────────────────────────────────────────────

pub(super) fn build_app(first_file: Option<PathBuf>) -> anyhow::Result<crate::app::App> {
    let mut app = crate::app::App::new_non_interactive(first_file)?;
    crate::non_tty::seed_viewport(&mut app);
    Ok(app)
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
pub(super) fn run_with_io<R: std::io::Read>(
    app: &mut crate::app::App,
    reader: &mut R,
    stdout: &mut impl Write,
) -> Result<()> {
    let result = run_loop(app, reader, stdout);
    teardown(app);
    result
}

/// A `Read` wrapper that counts bytes consumed and returns an error when a
/// per-message budget is exceeded.
pub(super) struct LimitedReader<'a, R: Read> {
    pub(super) inner: &'a mut R,
    bytes_read: u64,
    max: u64,
    /// Set to true when the budget is exceeded — the caller can check this to
    /// distinguish a size-limit error from a genuine I/O error.
    pub(super) exceeded: bool,
}

impl<'a, R: Read> LimitedReader<'a, R> {
    pub(super) fn new(inner: &'a mut R, max: u64) -> Self {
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
