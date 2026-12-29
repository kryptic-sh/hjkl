//! X11 clipboard bg thread — selection ownership, set, clear, get, available.
//!
//! Phase 5c: adds Get + Available on top of 5b's Set + Clear.
//!
//! One invisible INPUT_OUTPUT window is created per process. The thread
//! services two kinds of work:
//!   1. Inbox messages  (Set / Clear / Get / Available) via mpsc.
//!   2. X server events (SELECTION_REQUEST / SELECTION_CLEAR / PROPERTY_NOTIFY)
//!      via xcb_poll.
//!
//! The event loop waits in poll(2) on the X connection's socket and a wake
//! pipe, with no timeout unless an INCR send has a deadline coming. Each
//! queued request writes a byte to the wake pipe, so the thread sleeps until
//! there is something to do: a held selection costs no wakeups.
//!
//! For Get operations the handler drives an inner poll loop (bounded by
//! timeout) that dispatches SELECTION_REQUEST events while waiting for
//! SELECTION_NOTIFY, avoiding deadlock when we own the selection we are
//! reading.

mod events;
mod get;
mod mime;
mod serve;
mod set;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::ffi::{
    c_int,
    c_void,
};
use std::sync::{
    Arc,
    Condvar,
    Mutex,
    OnceLock,
    mpsc,
};
use std::time::Instant;

use crate::ClipboardError;

use super::wake::{
    self,
    WakeReader,
    Waker,
};
use super::x11::{
    Atoms,
    X11Connection,
};

use events::{
    DrainGoal,
    drain_events,
};
pub use get::{
    available_clipboard,
    get_clipboard,
};
use get::{
    do_available,
    do_get,
};
#[expect(
    unused_imports,
    reason = "re-exported to preserve x11_thread::mime_to_atom_static path"
)]
pub use mime::mime_to_atom_static;
use mime::resolve_mime_atom;
pub use mime::{
    atom_to_mime,
    mime_to_atom_or_name,
    sel_to_atom,
};
use serve::prune_expired_incr_sends;
pub use set::{
    clear_clipboard,
    set_clipboard,
};
use set::{
    do_clear,
    do_set,
};

// ---------------------------------------------------------------------------
// XCB protocol constants
// ---------------------------------------------------------------------------

pub(super) const XCB_WINDOW_CLASS_INPUT_OUTPUT: u16 = 1;
pub(super) const XCB_PROP_MODE_REPLACE: u8 = 0;
pub(super) const XCB_SELECTION_CLEAR: u8 = 29;
pub(super) const XCB_SELECTION_REQUEST: u8 = 30;
pub(super) const XCB_SELECTION_NOTIFY: u8 = 31;
pub(super) const XCB_PROPERTY_NOTIFY: u8 = 28;
pub(super) const XCB_PROPERTY_NEW_VALUE: u8 = 0;
pub(super) const XCB_PROPERTY_DELETE: u8 = 1;
pub(super) const XCB_NONE: u32 = 0;
pub(super) const XCB_CURRENT_TIME: u32 = 0;
/// Predefined atom ATOM (type for a list of atoms) = 4.
pub(super) const XCB_ATOM_ATOM: u32 = 4;
/// CW_EVENT_MASK attribute bit for xcb_create_window value_mask.
pub(super) const XCB_CW_EVENT_MASK: u32 = 0x800;
/// Subscribe to PropertyChange events on our window so INCR receive works.
pub(super) const XCB_EVENT_MASK_PROPERTY_CHANGE: u32 = 0x0040_0000;
/// AnyPropertyType — pass as `type` to xcb_get_property to accept any type.
pub(super) const XCB_GET_PROPERTY_TYPE_ANY: u32 = 0;
/// INCR send chunk size: leave 24 bytes for the XCB request header overhead.
/// This is computed per-connection from max_request_len_bytes; the constant
/// here is only used as the chunk cap — actual value comes from state.conn.
pub(super) const XCB_REQUEST_HEADER_OVERHEAD: usize = 24;

// ---------------------------------------------------------------------------
// Per-selection ownership data
// ---------------------------------------------------------------------------

pub(super) struct OwnedData {
    /// mime atom -> payload bytes; one selection can own multiple mime types.
    pub(super) payloads: HashMap<u32, Vec<u8>>,
    /// ordered list of mime atoms (insertion order preserved for TARGETS reply).
    pub(super) targets: Vec<u32>,
}

// ---------------------------------------------------------------------------
// INCR send state (approach b-lite: state machine in drain_events)
// ---------------------------------------------------------------------------

/// State for an in-flight INCR send to a single requestor.
///
/// When a payload exceeds max_request_len_bytes, we store it here and advance
/// the transfer each time a PROPERTY_DELETE event arrives from the requestor.
/// This avoids blocking the thread in a nested loop, which would deadlock the
/// self-loop (set-then-get on the same backend).
pub(super) struct IncrSend {
    pub(super) requestor: u32,
    pub(super) property: u32,
    pub(super) target_atom: u32,
    /// Full payload being chunked out.
    pub(super) bytes: Vec<u8>,
    /// How many bytes have been sent so far.
    pub(super) offset: usize,
    pub(super) chunk_size: usize,
    pub(super) deadline: Instant,
    /// True after we have written the zero-length terminator.
    pub(super) done: bool,
}

// ---------------------------------------------------------------------------
// Thread-internal state
// ---------------------------------------------------------------------------

pub(super) struct X11State {
    pub(super) conn: X11Connection,
    /// Invisible window that holds selection ownership.
    pub(super) window: u32,
    /// per-selection data: key = selection atom (CLIPBOARD or PRIMARY).
    pub(super) owned: HashMap<u32, OwnedData>,
    /// In-flight INCR send transfers (one per active requestor).
    pub(super) incr_sends: Vec<IncrSend>,
    /// Cache of lazily interned atoms for Custom mime type names.
    /// The bg thread interns them on first use so the X11 connection is
    /// always accessed from the same thread that owns it.
    pub(super) custom_atoms: HashMap<String, u32>,
}

// ---------------------------------------------------------------------------
// Op / Request types
// ---------------------------------------------------------------------------

/// Operations the X11 thread can handle.
pub enum X11Op {
    Set {
        sel_atom: u32,
        /// Pre-interned atom for known mime types; 0 when mime_name is used.
        mime_atom: u32,
        /// Atom name for Custom mimes that need lazy interning on the bg thread.
        /// None when mime_atom is already resolved.
        mime_name: Option<String>,
        bytes: Vec<u8>,
    },
    Clear {
        sel_atom: u32,
    },
    Get {
        sel_atom: u32,
        /// Pre-interned atom for known mime types; 0 when mime_name is used.
        mime_atom: u32,
        /// Atom name for Custom mimes that need lazy interning on the bg thread.
        mime_name: Option<String>,
    },
    Available {
        sel_atom: u32,
    },
}

/// Per-op reply payload.
pub enum X11OpResult {
    Set(Result<(), ClipboardError>),
    Clear(Result<(), ClipboardError>),
    Get(Result<Vec<u8>, ClipboardError>),
    /// Raw atoms; lib.rs maps to MimeType via atom_to_mime.
    Available(Result<Vec<u32>, ClipboardError>),
}

/// Envelope sent to the X11 thread inbox.
pub struct X11Request {
    pub op: X11Op,
    pub reply: crate::reply::Reply<X11OpResult>,
}

// ---------------------------------------------------------------------------
// X11Future — wraps Oneshot<X11OpResult> as a Future
// ---------------------------------------------------------------------------

/// Future returned by [`X11Thread::send_async`].
pub struct X11Future {
    oneshot: Arc<crate::oneshot::Oneshot<X11OpResult>>,
}

impl std::future::Future for X11Future {
    type Output = X11OpResult;

    fn poll(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        self.oneshot.poll(cx)
    }
}

// ---------------------------------------------------------------------------
// X11Thread public handle
// ---------------------------------------------------------------------------

/// Handle to the singleton X11 bg thread.
pub struct X11Thread {
    tx: mpsc::Sender<X11Request>,
    /// A byte after each request ends the bg thread's poll(2).
    wake: Waker,
    /// Pre-interned atoms — stable for process lifetime.
    pub(crate) atoms: Atoms,
}

impl X11Thread {
    fn new() -> Result<Self, ClipboardError> {
        // Open connection on calling thread to report errors synchronously.
        let conn = X11Connection::open()?;

        // Copy atoms (Atoms: Copy) before moving conn into the thread.
        let atoms = *conn.atoms();

        let (tx, rx) = mpsc::channel::<X11Request>();
        let (wake, wake_read) = wake::pipe()?;

        std::thread::Builder::new()
            .name("hjkl-clipboard-x11".into())
            .spawn(move || {
                let window = match create_selection_window(&conn) {
                    Ok(w) => w,
                    Err(e) => {
                        eprintln!("hjkl-clipboard x11 thread: window creation failed: {e}");
                        // Keep serving the inbox with errors so callers that
                        // enqueue requests get an error instead of hanging on
                        // a reply that would never be resolved.
                        while let Ok(req) = rx.recv() {
                            fail_request(req);
                        }
                        return;
                    }
                };
                let mut state = X11State {
                    conn,
                    window,
                    owned: HashMap::new(),
                    incr_sends: Vec::new(),
                    custom_atoms: HashMap::new(),
                };
                run_loop(&mut state, rx, &wake_read);
            })
            .expect("failed to spawn X11 bg thread");

        Ok(Self { tx, wake, atoms })
    }

    /// Enqueue an op and return a `Future` that resolves when the bg thread replies.
    pub(crate) fn send_async(&self, op: X11Op) -> X11Future {
        let oneshot = crate::oneshot::Oneshot::new();
        let reply = crate::reply::Reply::Async(Arc::clone(&oneshot));

        if let Err(mpsc::SendError(req)) = self.tx.send(X11Request { op, reply }) {
            // Bg thread is gone — resolve the future with an error instead of
            // panicking the caller.
            fail_request(req);
        } else {
            self.wake.wake("x11");
        }

        X11Future { oneshot }
    }

    /// Send an op and block until the bg thread replies.
    pub(crate) fn send_sync(&self, op: X11Op) -> Result<X11OpResult, ClipboardError> {
        let pair = Arc::new((Mutex::new(None::<X11OpResult>), Condvar::new()));
        let reply = crate::reply::Reply::Sync(Arc::clone(&pair));

        self.tx
            .send(X11Request { op, reply })
            .map_err(|_| ClipboardError::io_other("x11 thread inbox closed"))?;
        self.wake.wake("x11");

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
// Preserves LibNotFound/NoDisplay across calls so Clipboard::new()
// fallthrough logic sees the correct variant on every call.
static X11_THREAD: OnceLock<Result<X11Thread, ClipboardError>> = OnceLock::new();

/// Return the process-global X11 thread, or an error if X11 is unavailable.
pub fn x11_thread() -> Result<&'static X11Thread, ClipboardError> {
    X11_THREAD
        .get_or_init(X11Thread::new)
        .as_ref()
        .map_err(ClipboardError::clone)
}

// ---------------------------------------------------------------------------
// Window creation
// ---------------------------------------------------------------------------

fn create_selection_window(conn: &X11Connection) -> Result<u32, ClipboardError> {
    let fns = conn.fns();
    let raw = conn.raw();
    let screen = conn.screen();

    // SAFETY: xcb_generate_id returns a fresh XID from the server's pool.
    let wid = unsafe { (fns.xcb_generate_id)(raw) };

    // Create a 1x1 INPUT_OUTPUT window (never mapped — invisible by default).
    // We set XCB_CW_EVENT_MASK with XCB_EVENT_MASK_PROPERTY_CHANGE so that
    // PROPERTY_NOTIFY events are delivered to us during INCR receives.
    // SELECTION_REQUEST/CLEAR events arrive regardless of event mask.
    let value_mask: u32 = XCB_CW_EVENT_MASK;
    let value_list: [u32; 1] = [XCB_EVENT_MASK_PROPERTY_CHANGE];

    // SAFETY: all parameters are valid; conn is live on this thread.
    // value_list is a packed u32 array indexed by set bits in value_mask.
    unsafe {
        (fns.xcb_create_window)(
            raw,
            screen.root_depth,
            wid,
            screen.root,
            0, // x
            0, // y
            1, // width
            1, // height
            0, // border_width
            XCB_WINDOW_CLASS_INPUT_OUTPUT,
            screen.root_visual,
            value_mask,
            value_list.as_ptr().cast::<c_void>(),
        )
    };

    // Flush so the server processes the create before we proceed.
    // SAFETY: conn is live.
    unsafe { (fns.xcb_flush)(raw) };

    Ok(wid)
}

// ---------------------------------------------------------------------------
// Main event loop
// ---------------------------------------------------------------------------

/// Resolve a request with a "thread unavailable" error — used when the bg
/// thread cannot service ops (dead inbox or failed startup).
fn fail_request(req: X11Request) {
    let err = || ClipboardError::io_other("x11 thread unavailable");
    let result = match req.op {
        X11Op::Set { .. } => X11OpResult::Set(Err(err())),
        X11Op::Clear { .. } => X11OpResult::Clear(Err(err())),
        X11Op::Get { .. } => X11OpResult::Get(Err(err())),
        X11Op::Available { .. } => X11OpResult::Available(Err(err())),
    };
    req.reply.resolve(result);
}

fn run_loop(state: &mut X11State, rx: mpsc::Receiver<X11Request>, wake: &WakeReader) {
    loop {
        // Drop INCR sends past their deadline: a requestor that died
        // mid-transfer never sends the PROPERTY_DELETE that would finish one.
        prune_expired_incr_sends(state);

        loop {
            match rx.try_recv() {
                Ok(req) => handle_op(state, req),
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => return,
            }
        }

        // An op's own wait reads events off the socket into xcb's queue,
        // where poll(2) cannot see them, so drain the queue just before it.
        drain_events(state, DrainGoal::AnyEvent);
        let fns = state.conn.fns();
        let raw = state.conn.raw();
        // SAFETY: raw is the live connection this thread owns.
        unsafe { (fns.xcb_flush)(raw) };

        let timeout_ms = state
            .incr_sends
            .iter()
            .filter(|x| !x.done)
            .map(|x| x.deadline.saturating_duration_since(Instant::now()))
            .min()
            .map_or(-1, |d| {
                c_int::try_from(d.as_millis() + 1).unwrap_or(c_int::MAX)
            });
        // A broken connection's socket reports hangup forever; wait on the
        // wake pipe alone then, and let each op report the error.
        // SAFETY: raw is the live connection this thread owns.
        let broken = unsafe { (fns.xcb_connection_has_error)(raw) } != 0;
        // SAFETY: as above; the fd lives as long as the connection.
        let x_fd = unsafe { (fns.xcb_get_file_descriptor)(raw) };
        let mut pfds = [
            libc::pollfd {
                fd: wake.fd(),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: x_fd,
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        let nfds = if broken { 1 } else { 2 };
        // SAFETY: pfds is a live array of at least nfds entries.
        let ret = unsafe { libc::poll(pfds.as_mut_ptr(), nfds, timeout_ms) };
        if ret > 0 && (pfds[0].revents & libc::POLLIN) != 0 {
            wake.drain();
        }
    }
}

// ---------------------------------------------------------------------------
// Op handlers
// ---------------------------------------------------------------------------

fn handle_op(state: &mut X11State, req: X11Request) {
    let result = match req.op {
        X11Op::Set {
            sel_atom,
            mime_atom,
            mime_name,
            bytes,
        } => {
            let atom = resolve_mime_atom(state, mime_atom, mime_name);
            X11OpResult::Set(atom.and_then(|a| do_set(state, sel_atom, a, bytes)))
        }
        X11Op::Clear { sel_atom } => X11OpResult::Clear(do_clear(state, sel_atom)),
        X11Op::Get {
            sel_atom,
            mime_atom,
            mime_name,
        } => {
            let atom = resolve_mime_atom(state, mime_atom, mime_name);
            X11OpResult::Get(atom.and_then(|a| do_get(state, sel_atom, a)))
        }
        X11Op::Available { sel_atom } => X11OpResult::Available(do_available(state, sel_atom)),
    };
    req.reply.resolve(result);
}
