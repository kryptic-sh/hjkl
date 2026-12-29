//! Serving X11 `SelectionRequest` events and INCR send transfers.

use std::ffi::c_void;
use std::time::{
    Duration,
    Instant,
};

use super::events::SelectionRequestEvent;
use super::{
    IncrSend,
    X11State,
    XCB_ATOM_ATOM,
    XCB_CW_EVENT_MASK,
    XCB_EVENT_MASK_PROPERTY_CHANGE,
    XCB_NONE,
    XCB_PROP_MODE_REPLACE,
    XCB_REQUEST_HEADER_OVERHEAD,
    XCB_SELECTION_NOTIFY,
};

/// Per-INCR-transfer timeout (send side): 30 seconds total.
const INCR_SEND_TOTAL_TIMEOUT_SECS: u64 = 30;
/// Pause before each INCR chunk written. ICCCM lets the next chunk follow the
/// requestor's PROPERTY_DELETE at once, but Hyprland 0.56's XWayland bridge
/// loses chunks that arrive back to back: an 8 MiB copy read from Wayland came
/// out as 2-3 MB, and whole with this pause
/// (<https://github.com/hyprwm/Hyprland/discussions/16612>).
const INCR_CHUNK_PACE: Duration = Duration::from_millis(2);

pub(super) fn handle_selection_request(state: &mut X11State, ev: &SelectionRequestEvent) {
    let fns = state.conn.fns();
    let raw = state.conn.raw();
    let atoms = state.conn.atoms();
    let max_payload = state
        .conn
        .screen()
        .max_request_len_bytes
        .saturating_sub(XCB_REQUEST_HEADER_OVERHEAD as u32) as usize;

    // If requestor didn't name a property, fall back to the target atom (old
    // ICCCM compatibility).
    let property = if ev.property == XCB_NONE {
        ev.target
    } else {
        ev.property
    };

    let owned = state.owned.get(&ev.selection);

    let reply_property = if ev.target == atoms.targets {
        // TARGETS request — reply with our list of offered atoms.
        if let Some(data) = owned {
            let mut list: Vec<u32> = Vec::with_capacity(data.targets.len() + 1);
            // Advertise only TARGETS plus the targets we actually serve. A
            // MULTIPLE request has no handler arm and would be refused, and
            // ICCCM 2.6.2 says advertising an unsupported target is worse than
            // omitting it.
            list.push(atoms.targets);
            list.extend_from_slice(&data.targets);

            // SAFETY: list.as_ptr() is valid for list.len() u32 values.
            // format=32 means each item is a 32-bit atom.
            unsafe {
                (fns.xcb_change_property)(
                    raw,
                    XCB_PROP_MODE_REPLACE,
                    ev.requestor,
                    property,
                    XCB_ATOM_ATOM,
                    32,
                    list.len() as u32,
                    list.as_ptr().cast::<c_void>(),
                );
            }
            property
        } else {
            XCB_NONE
        }
    } else if let Some(data) = owned {
        if let Some(payload) = data.payloads.get(&ev.target) {
            if payload.len() <= max_payload {
                // Small payload — write it directly.
                // SAFETY: payload.as_ptr() is valid for payload.len() bytes.
                // format=8 means raw bytes.
                unsafe {
                    (fns.xcb_change_property)(
                        raw,
                        XCB_PROP_MODE_REPLACE,
                        ev.requestor,
                        property,
                        ev.target,
                        8,
                        payload.len() as u32,
                        payload.as_ptr().cast::<c_void>(),
                    );
                }
                property
            } else {
                // Oversized payload — use INCR sub-protocol.
                // Clone the bytes so we can release the borrow on `state.owned`
                // before registering the non-blocking INCR transfer.
                let bytes = payload.clone();
                let target_atom = ev.target;
                // Write the INCR size-hint property *before* notifying: a
                // requestor that issues GetProperty on receiving
                // SELECTION_NOTIFY (ICCCM §2.5) must find the hint already
                // present, not a stale/empty property.
                start_incr_send(
                    state,
                    ev.requestor,
                    property,
                    target_atom,
                    bytes,
                    max_payload,
                );
                send_selection_notify(state, ev, property);
                return;
            }
        } else {
            // We own the selection but not this specific target.
            XCB_NONE
        }
    } else {
        // We don't own this selection at all.
        XCB_NONE
    };

    send_selection_notify(state, ev, reply_property);
}

/// Start an INCR send transfer (approach b-lite: non-blocking state machine).
///
/// We write the INCR size-hint property, subscribe to PROPERTY_DELETE events
/// on the requestor, flush, and return immediately. The caller sends
/// SELECTION_NOTIFY (with `property != NONE`) *after* this returns, so the
/// hint is already on the server when the requestor reads it. Subsequent
/// chunks are written by `advance_incr_sends` each time a matching
/// PROPERTY_DELETE event arrives in `drain_events`.
///
/// Trade-off: multiple simultaneous INCR sends are handled correctly (each
/// advances independently as events arrive). The self-loop case (set then
/// immediate get on the same backend) also works because `drain_events` calls
/// `advance_incr_sends` on every PROPERTY_DELETE regardless of the current
/// goal — so INCR send advances even while `do_get` waits for SELECTION_NOTIFY.
fn start_incr_send(
    state: &mut X11State,
    requestor: u32,
    property: u32,
    target_atom: u32,
    bytes: Vec<u8>,
    chunk_size: usize,
) {
    let fns = state.conn.fns();
    let raw = state.conn.raw();
    let atoms = state.conn.atoms();

    // Write INCR property: type=INCR, format=32, one u32 total size hint.
    let size_hint: u32 = bytes.len().min(u32::MAX as usize) as u32;
    // SAFETY: size_hint is a valid u32; INCR type + format=32.
    unsafe {
        (fns.xcb_change_property)(
            raw,
            XCB_PROP_MODE_REPLACE,
            requestor,
            property,
            atoms.incr,
            32,
            1,
            std::ptr::addr_of!(size_hint).cast::<c_void>(),
        );
    }

    // Subscribe to PROPERTY_NOTIFY on the requestor's window so PROPERTY_DELETE
    // events are delivered to us when the requestor consumes each chunk.
    let event_mask_val: u32 = XCB_EVENT_MASK_PROPERTY_CHANGE;
    // SAFETY: requestor is a valid X window; value_list is a single u32
    // indexed by the single set bit in XCB_CW_EVENT_MASK.
    unsafe {
        (fns.xcb_change_window_attributes)(
            raw,
            requestor,
            XCB_CW_EVENT_MASK,
            std::ptr::addr_of!(event_mask_val).cast::<c_void>(),
        );
    }
    // SAFETY: conn live.
    unsafe { (fns.xcb_flush)(raw) };

    // SELECTION_NOTIFY is sent by the caller *after* we return, once the INCR
    // size-hint property is on the server. Register the transfer so drain_events
    // can advance it via advance_incr_sends.
    state.incr_sends.push(IncrSend {
        requestor,
        property,
        target_atom,
        bytes,
        offset: 0,
        chunk_size,
        deadline: Instant::now() + Duration::from_secs(INCR_SEND_TOTAL_TIMEOUT_SECS),
        done: false,
    });
}

/// Drop INCR send entries that have exceeded their deadline without completing.
///
/// Called at the top of every run_loop tick so entries are reclaimed even
/// when the requestor dies and no PROPERTY_DELETE events ever arrive.
/// A zero-length terminator is sent best-effort before dropping so the X
/// server does not leave the requestor's property in an inconsistent state.
pub(super) fn prune_expired_incr_sends(state: &mut X11State) {
    let now = Instant::now();
    let fns = state.conn.fns();
    let raw = state.conn.raw();

    for xfer in &mut state.incr_sends {
        if xfer.done || now < xfer.deadline {
            continue;
        }
        // Best-effort zero-length terminator before dropping.
        // SAFETY: sending zero bytes is always valid.
        unsafe {
            (fns.xcb_change_property)(
                raw,
                XCB_PROP_MODE_REPLACE,
                xfer.requestor,
                xfer.property,
                xfer.target_atom,
                8,
                0,
                std::ptr::null(),
            );
            (fns.xcb_flush)(raw);
        }
        xfer.done = true;
    }

    state.incr_sends.retain(|x| !x.done);
}

/// Advance any in-flight INCR send whose requestor deleted the given property.
///
/// Called from `drain_events` on every PROPERTY_DELETE event, regardless of
/// the current `DrainGoal`. This drives all registered transfers without
/// requiring a dedicated blocking loop, and resolves the self-loop deadlock.
pub(super) fn advance_incr_sends(state: &mut X11State, window: u32, atom: u32) {
    let fns = state.conn.fns();
    let raw = state.conn.raw();

    let now = Instant::now();

    for xfer in &mut state.incr_sends {
        if xfer.done || xfer.requestor != window || xfer.property != atom {
            continue;
        }

        // Check for timeout — send zero-length terminator and mark done.
        if now >= xfer.deadline {
            // SAFETY: sending zero bytes is always valid.
            unsafe {
                (fns.xcb_change_property)(
                    raw,
                    XCB_PROP_MODE_REPLACE,
                    xfer.requestor,
                    xfer.property,
                    xfer.target_atom,
                    8,
                    0,
                    std::ptr::null(),
                );
                (fns.xcb_flush)(raw);
            }
            xfer.done = true;
            continue;
        }

        std::thread::sleep(INCR_CHUNK_PACE);
        let end = (xfer.offset + xfer.chunk_size).min(xfer.bytes.len());
        let chunk = &xfer.bytes[xfer.offset..end];

        // SAFETY: chunk is valid for chunk.len() bytes; null data ptr on
        // zero-length write is safe (XCB does not dereference it).
        unsafe {
            (fns.xcb_change_property)(
                raw,
                XCB_PROP_MODE_REPLACE,
                xfer.requestor,
                xfer.property,
                xfer.target_atom,
                8,
                chunk.len() as u32,
                if chunk.is_empty() {
                    std::ptr::null()
                } else {
                    chunk.as_ptr().cast::<c_void>()
                },
            );
            (fns.xcb_flush)(raw);
        }

        if chunk.is_empty() {
            // Zero-length chunk signals end of INCR to the receiver.
            xfer.done = true;
        } else {
            xfer.offset = end;
        }
    }

    // Prune completed transfers to keep the Vec small.
    state.incr_sends.retain(|x| !x.done);
}

/// Send XCB_SELECTION_NOTIFY to the requestor.
fn send_selection_notify(state: &mut X11State, req: &SelectionRequestEvent, property: u32) {
    let fns = state.conn.fns();
    let raw = state.conn.raw();

    // xcb_selection_notify_event_t layout (32 bytes):
    //   [0]      response_type (31)
    //   [1]      pad0
    //   [2..4]   sequence (XCB fills this)
    //   [4..8]   time
    //   [8..12]  requestor
    //   [12..16] selection
    //   [16..20] target
    //   [20..24] property (XCB_NONE = refused)
    //   [24..32] padding
    let mut buf = [0u8; 32];
    buf[0] = XCB_SELECTION_NOTIFY;
    buf[4..8].copy_from_slice(&req.time.to_ne_bytes());
    buf[8..12].copy_from_slice(&req.requestor.to_ne_bytes());
    buf[12..16].copy_from_slice(&req.selection.to_ne_bytes());
    buf[16..20].copy_from_slice(&req.target.to_ne_bytes());
    buf[20..24].copy_from_slice(&property.to_ne_bytes());

    // SAFETY: buf is a valid 32-byte event buffer; propagate=0, mask=0 is the
    // correct way to send SelectionNotify directly to the requestor window.
    unsafe {
        (fns.xcb_send_event)(
            raw,
            0, // propagate = false
            req.requestor,
            0, // event_mask = 0
            buf.as_ptr().cast(),
        );
    }

    // Flush immediately so the notify reaches the requestor.
    // SAFETY: conn is live on this thread.
    unsafe { (fns.xcb_flush)(raw) };
}
