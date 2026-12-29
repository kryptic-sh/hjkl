//! Wayland background thread state and selection tracking.

use std::collections::HashMap;
use std::ffi::c_int;
use std::time::Instant;

use super::super::wayland_socket::WaylandSocket;

// ---------------------------------------------------------------------------
// Per-source state tracked by the thread
// ---------------------------------------------------------------------------

pub(super) struct OwnedSource {
    /// The client-side object id allocated for this source.
    pub(super) id: u32,
    /// Payloads keyed by MIME type string.
    pub(super) payloads: HashMap<String, Vec<u8>>,
    /// All advertised MIME type strings (including aliases). Recorded for
    /// future diagnostics; not read in v0.4.0 production paths.
    #[allow(dead_code)]
    pub(super) offered_mimes: Vec<String>,
}

// ---------------------------------------------------------------------------
// Non-blocking write state — queued when O_NONBLOCK write returns EAGAIN
// ---------------------------------------------------------------------------

/// A pipe-write operation that could not complete in one shot because the
/// pipe buffer was full.  Kept in `WaylandState::pending_writes` and drained
/// on subsequent `poll(2)` iterations when the fd reports POLLOUT.
pub(super) struct PendingWrite {
    /// Write end of the pipe received via SCM_RIGHTS.
    pub(super) fd: c_int,
    /// Full payload to be written.
    pub(super) payload: Vec<u8>,
    /// Bytes already written into the pipe.
    pub(super) written: usize,
    /// Absolute time after which we give up and close the fd.
    pub(super) deadline: Instant,
}

// ---------------------------------------------------------------------------
// Offer tracking for the read path
// ---------------------------------------------------------------------------

/// Data about a data_control_offer or primary_selection_offer we received.
pub(super) struct OfferData {
    /// The compositor-assigned object id for this offer.
    pub(super) id: u32,
    /// MIME types advertised by offer.offer(mime) events.
    pub(super) mimes: Vec<String>,
}

// ---------------------------------------------------------------------------
// Thread-internal state
// ---------------------------------------------------------------------------

pub(super) struct WaylandState {
    pub(super) socket: WaylandSocket,
    /// Monotonically increasing id allocator (starts at FIRST_CLIENT_ID after
    /// startup objects were allocated).
    pub(super) next_id: u32,
    /// Server-side global id (name) for the seat. Retained for reconnect in v0.5.
    #[allow(dead_code)]
    pub(super) seat_name: u32,
    /// Our bound seat object id. Retained for reconnect in v0.5.
    #[allow(dead_code)]
    pub(super) seat_id: u32,
    /// Server-side global id (name) for the data-control manager. Retained for reconnect.
    #[allow(dead_code)]
    pub(super) manager_name: u32,
    /// Our bound manager object id.
    pub(super) manager_id: u32,
    /// Our data-control device object id.
    pub(super) device_id: u32,
    /// Sync callback object id — used during init; retained for protocol bookkeeping.
    #[allow(dead_code)]
    pub(super) sync_id: u32,
    /// Currently owned clipboard source, if any.
    pub(super) clipboard_source: Option<OwnedSource>,
    /// Currently owned PRIMARY source, if any.
    pub(super) primary_source: Option<OwnedSource>,
    /// Offers introduced by device.data_offer() but not yet made current.
    /// Keyed by the compositor-assigned offer object id.
    pub(super) pending_offers: HashMap<u32, OfferData>,
    /// Current clipboard offer (from device.selection()).
    pub(super) current_clipboard_offer: Option<OfferData>,
    /// Current PRIMARY offer (from device.primary_selection()).
    pub(super) current_primary_offer: Option<OfferData>,
    /// Object id of the PRIMARY selection device, or 0 if not bound.
    pub(super) primary_device_id: u32,
    /// Object id of the PRIMARY selection manager, or 0 if not bound.
    pub(super) primary_manager_id: u32,
    /// Set of object ids we know are data_control_offer objects (for routing
    /// offer.offer(mime) events).
    pub(super) offer_ids: HashMap<u32, bool>, // id -> is_primary
    /// Pipe writes that could not be completed in one shot (EAGAIN on O_NONBLOCK
    /// fd).  Drained by the main event loop via POLLOUT on each fd.
    pub(super) pending_writes: Vec<PendingWrite>,
    /// Set when the compositor sends `wl_display.error`. That error is fatal
    /// per the wayland protocol — the connection is unusable afterwards — so
    /// the main loop exits (and serves the inbox with errors) instead of
    /// spinning on a dead socket.
    pub(super) fatal_error: bool,
}

impl WaylandState {
    pub(super) fn alloc_id(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }
}
