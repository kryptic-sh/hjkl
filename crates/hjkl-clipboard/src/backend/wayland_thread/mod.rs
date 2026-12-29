//! Wayland clipboard bg thread — data-control bind, set, clear, get, available,
//! and PRIMARY selection support.
//!
//! Phase 6c extends 6b with:
//!  - Read path: track data_control_offer events, issue offer.receive(mime, fd)
//!    and read from the pipe until EOF.
//!  - Available: inspect current offer's advertised MIME types.
//!  - PRIMARY: bind zwp_primary_selection_device_manager_v1 (optional; absent on
//!    compositors that don't support it, e.g. older sway).
//!
//! No libwayland-client — all wire protocol is hand-rolled via wayland_wire.rs
//! and wayland_socket.rs from phase 6a.
//!
//! Event loop: poll(2) on the socket fd and a wake pipe, with no timeout unless
//! a pending write has a deadline, + non-blocking drain of the mpsc inbox each
//! iteration. Each queued request writes a byte to the wake pipe, so the
//! thread sleeps until there is something to do rather than polling: a held
//! selection costs no wakeups.

mod events;
mod init;
mod io;
mod ops;
mod protocol;
mod state;
#[cfg(test)]
pub mod tests;

use std::ffi::c_int;
use std::sync::{
    Arc,
    Condvar,
    Mutex,
    OnceLock,
    mpsc,
};
use std::time::{
    Duration,
    Instant,
};

use crate::{
    ClipboardError,
    MimeType,
    Selection,
};

use super::wake::{
    self,
    WakeReader,
    Waker,
};
use super::wayland::WaylandConnection;
use events::dispatch_events;
use io::{
    drain_pending_writes,
    poll_fds,
};
use ops::handle_op;
pub use ops::{
    available_clipboard,
    clear_clipboard,
    get_clipboard,
    set_clipboard,
};
use protocol::{
    EXT_DATA_CONTROL_MANAGER,
    WL_SEAT,
};
use state::WaylandState;

// ---------------------------------------------------------------------------
// Op / Request types
// ---------------------------------------------------------------------------

pub enum WaylandOp {
    Set {
        sel: Selection,
        mime: MimeType,
        bytes: Vec<u8>,
    },
    Clear {
        sel: Selection,
    },
    Get {
        sel: Selection,
        mime: MimeType,
    },
    Available {
        sel: Selection,
    },
}

pub enum WaylandOpResult {
    Set(Result<(), ClipboardError>),
    Clear(Result<(), ClipboardError>),
    Get(Result<Vec<u8>, ClipboardError>),
    Available(Result<Vec<MimeType>, ClipboardError>),
}

pub struct WaylandRequest {
    pub op: WaylandOp,
    pub reply: crate::reply::Reply<WaylandOpResult>,
}

// ---------------------------------------------------------------------------
// WaylandFuture — wraps Oneshot<WaylandOpResult> as a Future
// ---------------------------------------------------------------------------

/// Future returned by [`WaylandThread::send_async`].
pub struct WaylandFuture {
    oneshot: Arc<crate::oneshot::Oneshot<WaylandOpResult>>,
}

impl std::future::Future for WaylandFuture {
    type Output = WaylandOpResult;

    fn poll(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        self.oneshot.poll(cx)
    }
}

// ---------------------------------------------------------------------------
// WaylandThread public handle
// ---------------------------------------------------------------------------

pub struct WaylandThread {
    tx: mpsc::Sender<WaylandRequest>,
    /// A byte after each request ends the bg thread's poll(2).
    wake: Waker,
}

impl WaylandThread {
    fn new() -> Result<Self, ClipboardError> {
        // Open connection and probe globals on the calling thread so we can
        // return ClipboardError immediately on failure.
        let conn = WaylandConnection::open()?;

        // Check for required globals before handing off to the thread.
        if conn.find_global(EXT_DATA_CONTROL_MANAGER).is_none() {
            // GNOME case: no data-control protocol available.
            // 6c will wire OSC52 fallback here.
            return Err(ClipboardError::FocusRequired);
        }
        if conn.find_global(WL_SEAT).is_none() {
            return Err(ClipboardError::FocusRequired);
        }

        let (tx, rx) = mpsc::channel::<WaylandRequest>();
        let (wake, wake_read) = wake::pipe()?;

        std::thread::Builder::new()
            .name("hjkl-clipboard-wayland".into())
            .spawn(move || {
                let mut state = match WaylandState::init(conn) {
                    Ok(s) => s,
                    Err(e) => {
                        eprintln!("hjkl-clipboard wayland thread: init failed: {e}");
                        // Keep serving the inbox with errors so callers that
                        // already enqueued (or will enqueue) requests get an
                        // error instead of hanging on a never-resolved reply.
                        serve_inbox_with_errors(rx);
                        return;
                    }
                };
                run_loop(&mut state, rx, &wake_read);
            })
            .expect("failed to spawn Wayland bg thread");

        Ok(Self { tx, wake })
    }

    /// Enqueue an op and return a `Future` that resolves when the bg thread replies.
    pub(crate) fn send_async(&self, op: WaylandOp) -> WaylandFuture {
        let oneshot = crate::oneshot::Oneshot::new();
        let reply = crate::reply::Reply::Async(Arc::clone(&oneshot));

        if let Err(mpsc::SendError(req)) = self.tx.send(WaylandRequest { op, reply }) {
            // Bg thread is gone (compositor connection lost) — resolve the
            // future with an error instead of panicking the caller.
            fail_request(req);
        } else {
            self.wake.wake("wayland");
        }

        WaylandFuture { oneshot }
    }

    /// Send an op and block until the bg thread replies.
    pub(crate) fn send_sync(&self, op: WaylandOp) -> Result<WaylandOpResult, ClipboardError> {
        let pair = Arc::new((Mutex::new(None::<WaylandOpResult>), Condvar::new()));
        let reply = crate::reply::Reply::Sync(Arc::clone(&pair));

        self.tx
            .send(WaylandRequest { op, reply })
            .map_err(|_| ClipboardError::io_other("wayland thread inbox closed"))?;
        self.wake.wake("wayland");

        let (lock, cvar) = &*pair;
        let mut guard = lock.lock().unwrap();
        while guard.is_none() {
            guard = cvar.wait(guard).unwrap();
        }
        Ok(guard.take().unwrap())
    }
}

// ---------------------------------------------------------------------------
// Singleton accessor
// ---------------------------------------------------------------------------

// ClipboardError is Clone so we can store the typed error directly.
// Preserves FocusRequired/LibNotFound/NoDisplay across calls so
// Clipboard::new() fallthrough logic sees the correct variant every time.
static WAYLAND_THREAD: OnceLock<Result<WaylandThread, ClipboardError>> = OnceLock::new();

/// Return the process-global Wayland thread, or an error if unavailable.
pub fn wayland_thread() -> Result<&'static WaylandThread, ClipboardError> {
    WAYLAND_THREAD
        .get_or_init(WaylandThread::new)
        .as_ref()
        .map_err(ClipboardError::clone)
}

// ---------------------------------------------------------------------------
// Main event loop
// ---------------------------------------------------------------------------

fn run_loop(state: &mut WaylandState, rx: mpsc::Receiver<WaylandRequest>, wake: &WakeReader) {
    loop {
        // Build the poll set: Wayland socket and wake pipe (POLLIN) + all
        // pending-write fds (POLLOUT). Wait for one of them, or for the
        // soonest pending write's deadline, with no timeout otherwise.
        let timeout_ms = state
            .pending_writes
            .iter()
            .map(|pw| pw.deadline.saturating_duration_since(Instant::now()))
            .min()
            .map_or(-1, |d| {
                c_int::try_from(d.as_millis() + 1).unwrap_or(c_int::MAX)
            });
        let (socket_readable, writable_fds) = poll_fds(state, wake, timeout_ms);

        // Expire any pending writes whose deadline has passed.
        let now = Instant::now();
        state.pending_writes.retain(|pw| {
            if now > pw.deadline {
                // SAFETY: fd is ours (via SCM_RIGHTS); close to avoid leak.
                unsafe { libc::close(pw.fd) };
                false
            } else {
                true
            }
        });

        // Drain writable pending writes.
        if !writable_fds.is_empty() {
            drain_pending_writes(state, &writable_fds);
        }

        if socket_readable {
            // Drain all available compositor events.
            if let Err(e) = state.socket.recv(false) {
                eprintln!("hjkl-clipboard wayland: recv error: {e}");
                break;
            }
            dispatch_events(state);
            // A `wl_display.error` during dispatch is fatal — the connection is
            // dead, so stop looping and fall through to serve the inbox with
            // errors instead of polling a broken socket forever.
            if state.fatal_error {
                break;
            }
        }

        // Drain the inbox (non-blocking).
        loop {
            match rx.recv_timeout(Duration::from_millis(0)) {
                Ok(req) => handle_op(state, req),
                Err(mpsc::RecvTimeoutError::Timeout) => break,
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    // Compositor connection lost. Keep serving the inbox with errors so
    // callers blocked in send_sync (condvar) or awaiting a future never hang
    // on a request that would otherwise be silently dropped.
    serve_inbox_with_errors(rx);
}

/// Resolve a request with an "inbox closed" error — used when the bg thread
/// can no longer talk to the compositor.
fn fail_request(req: WaylandRequest) {
    let err = || ClipboardError::io_other("wayland thread unavailable");
    let result = match req.op {
        WaylandOp::Set { .. } => WaylandOpResult::Set(Err(err())),
        WaylandOp::Clear { .. } => WaylandOpResult::Clear(Err(err())),
        WaylandOp::Get { .. } => WaylandOpResult::Get(Err(err())),
        WaylandOp::Available { .. } => WaylandOpResult::Available(Err(err())),
    };
    req.reply.resolve(result);
}

/// Answer every remaining/future inbox request with an error. Returns when
/// all senders are gone (process teardown).
fn serve_inbox_with_errors(rx: mpsc::Receiver<WaylandRequest>) {
    while let Ok(req) = rx.recv() {
        fail_request(req);
    }
}

// ---------------------------------------------------------------------------
// WaylandConnection::into_parts()
// (Defined in wayland.rs via a helper; we add it here as a method extension
//  in wayland.rs — we need socket + next_id from the connection.)
// ---------------------------------------------------------------------------
// NOTE: `into_parts()` is implemented in wayland.rs (added in this phase).
