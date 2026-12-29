//! Wayland compositor event dispatch and source handlers.

use std::ffi::c_int;

use super::super::wayland_wire::{
    encode_message,
    parse_string,
    parse_u32,
};
use super::init::parse_display_error;
use super::io::begin_nonblocking_write;
use super::protocol::{
    EXT_DEVICE_DATA_OFFER,
    EXT_DEVICE_FINISHED,
    EXT_DEVICE_PRIMARY_SELECTION,
    EXT_DEVICE_SELECTION,
    EXT_OFFER_DESTROY,
    EXT_OFFER_OFFER,
    EXT_SOURCE_CANCELLED,
    EXT_SOURCE_DESTROY,
    EXT_SOURCE_SEND,
    WL_DISPLAY_DELETE_ID,
    WL_DISPLAY_ERROR,
    WL_DISPLAY_ID,
    ZWP_PRIMARY_DEVICE_DATA_OFFER,
    ZWP_PRIMARY_DEVICE_SELECTION,
    ZWP_PRIMARY_OFFER_DESTROY,
    ZWP_PRIMARY_SOURCE_CANCELLED,
    ZWP_PRIMARY_SOURCE_DESTROY,
    ZWP_PRIMARY_SOURCE_SEND,
};
use super::state::{
    OfferData,
    WaylandState,
};

// ---------------------------------------------------------------------------
// Event dispatch
// ---------------------------------------------------------------------------

pub(super) fn dispatch_events(state: &mut WaylandState) {
    // Collect messages to avoid borrow issues — socket.next_message() borrows
    // socket mutably. We snapshot all pending messages first.
    let mut messages: Vec<(
        super::super::wayland_wire::MessageHeader,
        Vec<u8>,
        Option<c_int>,
    )> = Vec::new();

    while let Some((hdr, args)) = state.socket.next_message() {
        // Only `data_source.send` / `primary_source.send` events carry an fd
        // (via SCM_RIGHTS), and every such event carries exactly one, so the
        // fd must be popped for send-opcode messages regardless of whether the
        // object id still matches a live source. A send for a source that
        // `do_set`/`do_set_primary` already destroyed (a paste in flight when
        // the user copies new data) would otherwise leave its fd sitting in the
        // FIFO queue, and the next real send would pop that stale fd — the
        // payload lands in the wrong pipe and every later paste shifts by one
        // generation. handle_event closes the fd when the object id no longer
        // matches a current source (the compositor will not deliver more sends
        // for a destroyed source); a send event with no fd in the queue (a
        // compositor protocol violation) passes None as before — no panic.
        let is_send = hdr.opcode == EXT_SOURCE_SEND || hdr.opcode == ZWP_PRIMARY_SOURCE_SEND;
        let opt_fd = if is_send {
            state.socket.next_fd()
        } else {
            None
        };
        messages.push((hdr, args, opt_fd));
    }

    for (hdr, args, opt_fd) in messages {
        handle_event(state, hdr.object_id, hdr.opcode, &args, opt_fd);
    }
}

pub(super) fn handle_event(
    state: &mut WaylandState,
    object_id: u32,
    opcode: u16,
    args: &[u8],
    opt_fd: Option<c_int>,
) {
    if object_id == WL_DISPLAY_ID {
        match opcode {
            WL_DISPLAY_ERROR => {
                let detail = parse_display_error(args);
                eprintln!(
                    "hjkl-clipboard wayland: wl_display.error ({detail}) — terminating bg thread"
                );
                // Fatal per protocol: the connection is unusable. Signal the
                // main loop to stop rather than spin on a dead socket.
                state.fatal_error = true;
            }
            WL_DISPLAY_DELETE_ID => {
                // Compositor deleted one of our object ids; clean up offer tracking.
                if let Some((id, _)) = parse_u32(args) {
                    state.pending_offers.remove(&id);
                    state.offer_ids.remove(&id);
                }
            }
            _ => {}
        }
        if let Some(fd) = opt_fd {
            // SAFETY: fd is valid and unclaimed.
            unsafe { libc::close(fd) };
        }
        return;
    }

    // Data-control device events (offers + selection notification).
    if object_id == state.device_id {
        match opcode {
            EXT_DEVICE_DATA_OFFER => {
                // New offer object introduced. Args: new_id(u32).
                if let Some((offer_id, _)) = parse_u32(args) {
                    state.pending_offers.insert(
                        offer_id,
                        OfferData {
                            id: offer_id,
                            mimes: Vec::new(),
                        },
                    );
                    state.offer_ids.insert(offer_id, false); // not primary
                }
            }
            EXT_DEVICE_SELECTION => {
                // Args: offer_id(u32). 0 = clipboard cleared by another client.
                if let Some((offer_id, _)) = parse_u32(args) {
                    // Destroy old offer if present.
                    if let Some(old) = state.current_clipboard_offer.take() {
                        let msg = encode_message(old.id, EXT_OFFER_DESTROY, &[]);
                        let _ = state.socket.send(&msg, &[]);
                        state.offer_ids.remove(&old.id);
                    }
                    if offer_id == 0 {
                        state.current_clipboard_offer = None;
                    } else {
                        let offer = state.pending_offers.remove(&offer_id).unwrap_or(OfferData {
                            id: offer_id,
                            mimes: Vec::new(),
                        });
                        state.current_clipboard_offer = Some(offer);
                    }
                }
            }
            EXT_DEVICE_PRIMARY_SELECTION => {
                // Same as SELECTION but for the PRIMARY slot via ext_data_control.
                if let Some((offer_id, _)) = parse_u32(args) {
                    if let Some(old) = state.current_primary_offer.take() {
                        let msg = encode_message(old.id, EXT_OFFER_DESTROY, &[]);
                        let _ = state.socket.send(&msg, &[]);
                        state.offer_ids.remove(&old.id);
                    }
                    if offer_id == 0 {
                        state.current_primary_offer = None;
                    } else {
                        let offer = state.pending_offers.remove(&offer_id).unwrap_or(OfferData {
                            id: offer_id,
                            mimes: Vec::new(),
                        });
                        state.current_primary_offer = Some(offer);
                    }
                }
            }
            EXT_DEVICE_FINISHED => {
                // Device finished — device is no longer valid.
            }
            _ => {}
        }
        if let Some(fd) = opt_fd {
            // SAFETY: fd is valid and unclaimed.
            unsafe { libc::close(fd) };
        }
        return;
    }

    // Primary selection device events (zwp protocol).
    if state.primary_device_id != 0 && object_id == state.primary_device_id {
        match opcode {
            ZWP_PRIMARY_DEVICE_DATA_OFFER => {
                if let Some((offer_id, _)) = parse_u32(args) {
                    state.pending_offers.insert(
                        offer_id,
                        OfferData {
                            id: offer_id,
                            mimes: Vec::new(),
                        },
                    );
                    state.offer_ids.insert(offer_id, true); // is primary
                }
            }
            ZWP_PRIMARY_DEVICE_SELECTION => {
                if let Some((offer_id, _)) = parse_u32(args) {
                    if let Some(old) = state.current_primary_offer.take() {
                        let msg = encode_message(old.id, ZWP_PRIMARY_OFFER_DESTROY, &[]);
                        let _ = state.socket.send(&msg, &[]);
                        state.offer_ids.remove(&old.id);
                    }
                    if offer_id == 0 {
                        state.current_primary_offer = None;
                    } else {
                        let offer = state.pending_offers.remove(&offer_id).unwrap_or(OfferData {
                            id: offer_id,
                            mimes: Vec::new(),
                        });
                        state.current_primary_offer = Some(offer);
                    }
                }
            }
            _ => {}
        }
        if let Some(fd) = opt_fd {
            // SAFETY: fd is valid and unclaimed.
            unsafe { libc::close(fd) };
        }
        return;
    }

    // Offer events: offer.offer(mime_type: string) populates pending_offers.
    // Both ext and zwp offer interfaces use opcode 0 for the offer event.
    if state.offer_ids.contains_key(&object_id) {
        if opcode == EXT_OFFER_OFFER
            && let Some((mime, _)) = parse_string(args)
        {
            if let Some(offer) = state.pending_offers.get_mut(&object_id) {
                offer.mimes.push(mime.to_owned());
            }
            // Propagate to current offer if id matches (edge case: late offer event).
            if state.current_clipboard_offer.as_ref().map(|o| o.id) == Some(object_id) {
                if let Some(ref mut o) = state.current_clipboard_offer
                    && !o.mimes.contains(&mime.to_owned())
                {
                    o.mimes.push(mime.to_owned());
                }
            } else if state.current_primary_offer.as_ref().map(|o| o.id) == Some(object_id)
                && let Some(ref mut o) = state.current_primary_offer
                && !o.mimes.contains(&mime.to_owned())
            {
                o.mimes.push(mime.to_owned());
            }
        }
        if let Some(fd) = opt_fd {
            // SAFETY: fd is valid and unclaimed.
            unsafe { libc::close(fd) };
        }
        return;
    }

    // Check if this is from our current clipboard source.
    let is_our_clipboard_source = state
        .clipboard_source
        .as_ref()
        .is_some_and(|s| s.id == object_id);

    if is_our_clipboard_source {
        match opcode {
            EXT_SOURCE_SEND => handle_source_send(state, args, opt_fd),
            EXT_SOURCE_CANCELLED => handle_source_cancelled(state, opt_fd),
            _ => {
                if let Some(fd) = opt_fd {
                    // SAFETY: fd is valid and unclaimed.
                    unsafe { libc::close(fd) };
                }
            }
        }
        return;
    }

    // Check if this is from our primary source.
    let is_our_primary_source = state
        .primary_source
        .as_ref()
        .is_some_and(|s| s.id == object_id);

    if is_our_primary_source {
        match opcode {
            ZWP_PRIMARY_SOURCE_SEND => handle_primary_source_send(state, args, opt_fd),
            ZWP_PRIMARY_SOURCE_CANCELLED => handle_primary_source_cancelled(state, opt_fd),
            _ => {
                if let Some(fd) = opt_fd {
                    // SAFETY: fd is valid and unclaimed.
                    unsafe { libc::close(fd) };
                }
            }
        }
        return;
    }

    // Unknown object — ignore.
    if let Some(fd) = opt_fd {
        // SAFETY: fd is valid and unclaimed.
        unsafe { libc::close(fd) };
    }
}

// ---------------------------------------------------------------------------
// data_source.send event handler
// ---------------------------------------------------------------------------

fn handle_source_send(state: &mut WaylandState, args: &[u8], opt_fd: Option<c_int>) {
    // Event args: mime(string) + fd(out-of-band via SCM_RIGHTS).
    let Some((mime, _rest)) = parse_string(args) else {
        if let Some(fd) = opt_fd {
            // SAFETY: fd is valid; we close it to avoid leaking.
            unsafe { libc::close(fd) };
        }
        return;
    };

    let Some(write_fd) = opt_fd else {
        // No fd means this event is malformed.
        return;
    };

    // Look up payload for this mime type.
    let payload = state
        .clipboard_source
        .as_ref()
        .and_then(|s| s.payloads.get(mime))
        .cloned()
        .unwrap_or_default();

    begin_nonblocking_write(state, write_fd, payload);
}

// ---------------------------------------------------------------------------
// data_source.cancelled event handler
// ---------------------------------------------------------------------------

fn handle_source_cancelled(state: &mut WaylandState, opt_fd: Option<c_int>) {
    // Compositor revoked our selection. Drop the source.
    if let Some(source) = state.clipboard_source.take() {
        // Send source.destroy so the compositor can clean up.
        let msg = encode_message(source.id, EXT_SOURCE_DESTROY, &[]);
        let _ = state.socket.send(&msg, &[]);
    }
    if let Some(fd) = opt_fd {
        // SAFETY: fd is valid and unclaimed.
        unsafe { libc::close(fd) };
    }
}

// ---------------------------------------------------------------------------
// PRIMARY source send/cancelled handlers
// ---------------------------------------------------------------------------

fn handle_primary_source_send(state: &mut WaylandState, args: &[u8], opt_fd: Option<c_int>) {
    let Some((mime, _)) = parse_string(args) else {
        if let Some(fd) = opt_fd {
            // SAFETY: fd is valid; close to avoid leak.
            unsafe { libc::close(fd) };
        }
        return;
    };

    let Some(write_fd) = opt_fd else {
        return;
    };

    let payload = state
        .primary_source
        .as_ref()
        .and_then(|s| s.payloads.get(mime))
        .cloned()
        .unwrap_or_default();

    begin_nonblocking_write(state, write_fd, payload);
}

fn handle_primary_source_cancelled(state: &mut WaylandState, opt_fd: Option<c_int>) {
    if let Some(source) = state.primary_source.take() {
        let msg = encode_message(source.id, ZWP_PRIMARY_SOURCE_DESTROY, &[]);
        let _ = state.socket.send(&msg, &[]);
    }
    if let Some(fd) = opt_fd {
        // SAFETY: fd is valid and unclaimed.
        unsafe { libc::close(fd) };
    }
}
