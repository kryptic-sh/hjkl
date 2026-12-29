//! X11 selection read, INCR receive, and available-target handlers.

use std::time::{
    Duration,
    Instant,
};

use crate::{
    ClipboardError,
    MimeType,
    Selection,
};

use super::events::{
    DrainGoal,
    DrainResult,
    drain_events,
};
use super::mime::{
    atom_to_mime,
    mime_to_atom_or_name,
    sel_to_atom,
};
use super::{
    X11Op,
    X11OpResult,
    X11State,
    X11Thread,
    XCB_CURRENT_TIME,
    XCB_GET_PROPERTY_TYPE_ANY,
    XCB_NONE,
};

// ---------------------------------------------------------------------------
// Timeout constants (all internal — not exposed as config)
// ---------------------------------------------------------------------------

/// SELECTION_NOTIFY wait for do_get: how long to wait for the owner to reply.
const SELECTION_NOTIFY_TIMEOUT_SECS: u64 = 5;
/// INCR receive: per-chunk timeout. Sender must write the next chunk within
/// this window or the receive is aborted. 30s tolerates slow CI hosts —
/// the `large_payload_self_loop` test on ubuntu-latest occasionally took
/// the full 10s budget waiting for PROPERTY_NOTIFY between chunks and
/// timed out at exactly 10.095s. Bumped to 30s; production usage on real
/// X servers completes in <1s.
const INCR_RECV_CHUNK_TIMEOUT_SECS: u64 = 30;
/// INCR receive: total timeout across all chunks.
const INCR_RECV_TOTAL_TIMEOUT_SECS: u64 = 60;
/// INCR receive: cap on the accumulated payload over the timeout window — the
/// crate-wide [`super::super::MAX_READ_BYTES`].
const MAX_INCR_TOTAL_BYTES: usize = super::super::MAX_READ_BYTES;

// ---------------------------------------------------------------------------
// Read helpers: xcb_get_property round-trip
// ---------------------------------------------------------------------------

/// Read our private property from our window. Returns (type_atom, bytes).
/// delete=1 so the server frees the property after we read it.
fn read_property(state: &X11State) -> Result<(u32, Vec<u8>), ClipboardError> {
    let fns = state.conn.fns();
    let raw = state.conn.raw();
    let window = state.window;
    let our_property = state.conn.atoms().hjkl_clipboard_get;

    // Loop: long_length = u32::MAX/4 requests the full property in one shot,
    // but the X server caps the reply at max_request_length. When the property
    // is larger than that, the first reply holds only the first chunk and sets
    // bytes_after > 0 — the remainder survives and (with delete=1) the server
    // does NOT delete the property until a read returns bytes_after == 0. Keep
    // reading, advancing long_offset by the value returned each iteration,
    // until bytes_after == 0.
    let mut offset: u32 = 0; // in 4-byte units
    let mut bytes: Vec<u8> = Vec::new();
    let mut first = true;
    let mut type_atom: u32 = 0;

    loop {
        let cookie = unsafe {
            (fns.xcb_get_property)(
                raw,
                1, // delete=1: server frees the property only on the read where
                // bytes_after comes back 0; intermediate reads cannot delete
                window,
                our_property,
                XCB_GET_PROPERTY_TYPE_ANY,
                offset,       // long_offset
                u32::MAX / 4, // long_length
            )
        };

        // SAFETY: cookie from xcb_get_property; null error pointer (null reply ->
        // error).
        let reply = unsafe { (fns.xcb_get_property_reply)(raw, cookie, std::ptr::null_mut()) };
        if reply.is_null() {
            return Err(ClipboardError::io_other(
                "xcb_get_property_reply returned null",
            ));
        }

        // SAFETY: reply is non-null xcb_get_property_reply_t.
        let bytes_after = unsafe { (*reply).bytes_after };
        if first {
            // Type comes from the first reply; subsequent replies report the
            // same type.
            type_atom = unsafe { (*reply).r#type };
            first = false;
        }
        // SAFETY: reply non-null; xcb_get_property_value returns pointer into
        // reply's trailing data buffer.
        let value_ptr = unsafe { (fns.xcb_get_property_value)(reply) };
        // SAFETY: same.
        let value_len = unsafe { (fns.xcb_get_property_value_length)(reply) } as usize;

        let chunk = if value_len == 0 || value_ptr.is_null() {
            Vec::new()
        } else {
            // SAFETY: value_ptr is valid for value_len bytes inside the reply
            // allocation. We copy immediately before freeing reply.
            unsafe { std::slice::from_raw_parts(value_ptr as *const u8, value_len).to_vec() }
        };

        // SAFETY: reply was malloc'd by xcb.
        unsafe { libc::free(reply.cast()) };

        // Defensive: the protocol guarantees that a read with bytes_after > 0
        // returned data (so the offset advances); a server that reports
        // bytes_after > 0 without advancing would loop forever.
        if bytes_after > 0 && chunk.is_empty() {
            return Err(ClipboardError::io_other(
                "xcb_get_property: bytes_after > 0 but no data returned",
            ));
        }

        bytes.extend_from_slice(&chunk);
        // Bound the total like the INCR arm: a hostile selection owner can
        // grow a property to the X server's memory limit, and the non-INCR
        // path is the one route a size cap does not already cover.
        if bytes.len() > MAX_INCR_TOTAL_BYTES {
            return Err(ClipboardError::io_other(
                "xcb_get_property: property exceeded size limit",
            ));
        }
        if bytes_after == 0 {
            break;
        }
        // value-length is in bytes; long_offset is in 4-byte units. Property
        // lengths are stored in whole 4-byte units, so this division is exact.
        offset += chunk.len() as u32 / 4;
    }

    Ok((type_atom, bytes))
}

// ---------------------------------------------------------------------------
// do_get
// ---------------------------------------------------------------------------

pub(super) fn do_get(
    state: &mut X11State,
    sel_atom: u32,
    mime_atom: u32,
) -> Result<Vec<u8>, ClipboardError> {
    let fns = state.conn.fns();
    let raw = state.conn.raw();
    let window = state.window;
    let our_property = state.conn.atoms().hjkl_clipboard_get;
    let incr_atom = state.conn.atoms().incr;

    // Delete any stale data on our private property before issuing the request.
    // SAFETY: standard xcb call; conn live on this thread.
    unsafe { (fns.xcb_delete_property)(raw, window, our_property) };

    // Ask the selection owner to write the desired mime type into our property.
    // SAFETY: all parameters valid; conn live.
    unsafe {
        (fns.xcb_convert_selection)(
            raw,
            window,
            sel_atom,
            mime_atom,
            our_property,
            XCB_CURRENT_TIME,
        );
    }
    // SAFETY: conn live.
    unsafe { (fns.xcb_flush)(raw) };

    // Wait for SELECTION_NOTIFY, dispatching any SELECTION_REQUEST events that
    // arrive while we wait (needed for self-reads where we own the selection).
    let deadline = Instant::now() + Duration::from_secs(SELECTION_NOTIFY_TIMEOUT_SECS);
    let replied_property = loop {
        if let DrainResult::SelectionNotifySeen { property } = drain_events(
            state,
            DrainGoal::SelectionNotify {
                our_property,
                expected_target: mime_atom,
            },
        ) {
            break property;
        }
        if Instant::now() >= deadline {
            return Err(ClipboardError::io_other(
                "xcb_convert_selection timed out waiting for SELECTION_NOTIFY",
            ));
        }
        std::thread::sleep(Duration::from_millis(10));
    };

    if replied_property == XCB_NONE {
        // Owner refused (no owner, or unknown target).
        return Err(ClipboardError::UnsupportedMime);
    }

    // Read the property the owner wrote into.
    let (type_atom, bytes) = read_property(state)?;

    if type_atom != incr_atom {
        // Normal (non-INCR) case: all data arrived in one property.
        return Ok(bytes);
    }

    // ---------------------------------------------------------------------------
    // INCR receive sub-protocol
    // ---------------------------------------------------------------------------
    //
    // The initial property contains a u32 total-size hint (informational).
    // read_property(delete=1) above already deleted the INCR property, which
    // signals readiness to the sender.
    //
    // In the self-loop case (we own the selection we are reading), the INCR
    // size-hint write by start_incr_send generated a stale PROPERTY_NEW_VALUE
    // event that is still queued, and the PROPERTY_DELETE from `read_property`
    // above must trigger `advance_incr_sends` to write chunk 1.
    //
    // We must NOT use `DrainGoal::AnyEvent` here: that drains the WHOLE queue,
    // and if chunk 1's NEW_VALUE happens to be delivered within the same pass
    // (a fast host / lucky scheduling), it gets discarded — and the receive
    // loop below then waits forever for a NEW_VALUE that already came and went
    // (the intermittent `INCR receive timed out` flake). Instead, wait
    // specifically for our property-delete: that discards the stale hint
    // NEW_VALUE on the way, triggers chunk 1, and STOPS immediately, leaving
    // chunk 1's NEW_VALUE for the receive loop. A late delete is also handled
    // by the receive loop itself (it advances INCR sends on every delete), so a
    // timeout here just falls through harmlessly. Non-self-loop transfers have
    // no pending delete and fall through after the budget.
    {
        let init_deadline = Instant::now() + Duration::from_secs(SELECTION_NOTIFY_TIMEOUT_SECS);
        loop {
            if let DrainResult::OwnPropertyDeleteSeen = drain_events(
                state,
                DrainGoal::OwnPropertyDelete {
                    our_property,
                    our_window: window,
                },
            ) {
                break;
            }
            if Instant::now() >= init_deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    let mut accumulator: Vec<u8> = Vec::new();
    let total_deadline = Instant::now() + Duration::from_secs(INCR_RECV_TOTAL_TIMEOUT_SECS);

    loop {
        // Wait for PROPERTY_NOTIFY (new value) on our window/property.
        let chunk_deadline = Instant::now() + Duration::from_secs(INCR_RECV_CHUNK_TIMEOUT_SECS);
        loop {
            if let DrainResult::PropertyNotifySeen = drain_events(
                state,
                DrainGoal::PropertyNotify {
                    our_property,
                    our_window: window,
                },
            ) {
                break;
            }
            if Instant::now() >= chunk_deadline || Instant::now() >= total_deadline {
                return Err(ClipboardError::io_other(
                    "INCR receive timed out waiting for PROPERTY_NOTIFY",
                ));
            }
            std::thread::sleep(Duration::from_millis(10));
        }

        // Read the chunk (delete=1 to ack it to the sender).
        let (_type_atom, chunk) = read_property(state)?;

        if chunk.is_empty() {
            // Zero-length chunk = end of INCR transfer.
            break;
        }

        accumulator.extend_from_slice(&chunk);
        if accumulator.len() > MAX_INCR_TOTAL_BYTES {
            return Err(ClipboardError::io_other("INCR receive exceeded size limit"));
        }

        if Instant::now() >= total_deadline {
            return Err(ClipboardError::io_other(
                "INCR receive exceeded total timeout",
            ));
        }
    }

    Ok(accumulator)
}

// ---------------------------------------------------------------------------
// do_available
// ---------------------------------------------------------------------------

pub(super) fn do_available(
    state: &mut X11State,
    sel_atom: u32,
) -> Result<Vec<u32>, ClipboardError> {
    let targets_atom = state.conn.atoms().targets;

    // Use the same read path as do_get, but request TARGETS.
    let data = do_get(state, sel_atom, targets_atom);

    match data {
        Err(ClipboardError::UnsupportedMime) => {
            // No owner or owner refused — return empty list, not an error.
            Ok(vec![])
        }
        Err(e) => Err(e),
        Ok(bytes) => {
            // TARGETS reply is a list of u32 atoms (format=32).
            // Each atom is 4 bytes in native byte order.
            if bytes.len() % 4 != 0 {
                return Err(ClipboardError::io_other(
                    "TARGETS reply has non-multiple-of-4 byte length",
                ));
            }
            let atoms: Vec<u32> = bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| u32::from_ne_bytes([c[0], c[1], c[2], c[3]]))
                .collect();
            Ok(atoms)
        }
    }
}

/// Get clipboard bytes via the X11 thread.
///
/// `Custom(s)` mime types are interned lazily on the bg thread; all others
/// use pre-interned atoms.
pub fn get_clipboard(
    thread: &X11Thread,
    sel: Selection,
    mime: &MimeType,
) -> Result<Vec<u8>, ClipboardError> {
    let (mime_atom, mime_name) = mime_to_atom_or_name(&thread.atoms, mime);
    let sel_atom = sel_to_atom(&thread.atoms, sel);
    let result = thread.send_sync(X11Op::Get {
        sel_atom,
        mime_atom,
        mime_name,
    })?;
    match result {
        X11OpResult::Get(r) => r,
        _ => unreachable!(),
    }
}

/// Return the available MIME types in a selection via the X11 thread.
pub fn available_clipboard(
    thread: &X11Thread,
    sel: Selection,
) -> Result<Vec<MimeType>, ClipboardError> {
    let sel_atom = sel_to_atom(&thread.atoms, sel);
    let result = thread.send_sync(X11Op::Available { sel_atom })?;
    match result {
        X11OpResult::Available(r) => {
            let raw_atoms = r?;
            // Map raw atoms to MimeType, deduplicating (multiple atoms may map
            // to the same MimeType, e.g. UTF8_STRING and STRING both -> Text).
            let mut mimes: Vec<MimeType> = Vec::new();
            for atom in raw_atoms {
                if let Some(mime) = atom_to_mime(&thread.atoms, atom)
                    && !mimes.contains(&mime)
                {
                    mimes.push(mime);
                }
            }
            Ok(mimes)
        }
        _ => unreachable!(),
    }
}
