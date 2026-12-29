//! X11 event wire layouts and queue draining for the X11 clipboard thread.

use super::serve::{
    advance_incr_sends,
    handle_selection_request,
};
use super::{
    X11State,
    XCB_NONE,
    XCB_PROPERTY_DELETE,
    XCB_PROPERTY_NEW_VALUE,
    XCB_PROPERTY_NOTIFY,
    XCB_SELECTION_CLEAR,
    XCB_SELECTION_NOTIFY,
    XCB_SELECTION_REQUEST,
};

// ---------------------------------------------------------------------------
// Wire layouts for events we parse
// ---------------------------------------------------------------------------

/// xcb_selection_request_event_t (32 bytes, host byte order).
#[derive(Clone, Copy)]
#[repr(C)]
pub(super) struct SelectionRequestEvent {
    pub(super) response_type: u8,
    pub(super) pad0: u8,
    pub(super) sequence: u16,
    pub(super) time: u32,
    pub(super) owner: u32,
    pub(super) requestor: u32,
    pub(super) selection: u32,
    pub(super) target: u32,
    /// Property atom named by the requestor; XCB_NONE if not specified.
    pub(super) property: u32,
}

/// xcb_selection_clear_event_t (32 bytes, host byte order).
#[derive(Clone, Copy)]
#[repr(C)]
pub(super) struct SelectionClearEvent {
    pub(super) response_type: u8,
    pub(super) pad0: u8,
    pub(super) sequence: u16,
    pub(super) time: u32,
    pub(super) owner: u32,
    pub(super) selection: u32,
}

/// xcb_selection_notify_event_t (32 bytes, host byte order).
#[derive(Clone, Copy)]
#[repr(C)]
pub(super) struct SelectionNotifyEvent {
    pub(super) response_type: u8,
    pub(super) pad0: u8,
    pub(super) sequence: u16,
    pub(super) time: u32,
    pub(super) requestor: u32,
    pub(super) selection: u32,
    pub(super) target: u32,
    pub(super) property: u32,
}

/// xcb_property_notify_event_t (32 bytes, host byte order).
#[derive(Clone, Copy)]
#[repr(C)]
pub(super) struct PropertyNotifyEvent {
    pub(super) response_type: u8,
    pub(super) pad0: u8,
    pub(super) sequence: u16,
    pub(super) window: u32,
    pub(super) atom: u32,
    pub(super) time: u32,
    pub(super) state: u8,
    pub(super) pad1: [u8; 3],
}

// ---------------------------------------------------------------------------
// X event handling
// ---------------------------------------------------------------------------

/// What drain_events is looking for in the event stream.
pub(super) enum DrainGoal {
    /// Just drain all pending events (normal run_loop pass).
    AnyEvent,
    /// Looking for SELECTION_NOTIFY on our private get-property. `expected_target`
    /// is the atom the pending `xcb_convert_selection` asked for: every op reuses
    /// the same `hjkl_clipboard_get` property, so without it a stale notify from
    /// a timed-out `SAVE_TARGETS` is consumed by the next `do_get`.
    SelectionNotify {
        our_property: u32,
        expected_target: u32,
    },
    /// Looking for PROPERTY_NOTIFY (new value) on our private get-property.
    PropertyNotify { our_property: u32, our_window: u32 },
    /// INCR start (self-loop): wait for the PROPERTY_DELETE on our get-property
    /// (the receiver's hint read), which triggers chunk 1 via
    /// `advance_incr_sends`, then STOP — so this drain doesn't also consume
    /// chunk 1's `NEW_VALUE` (which the INCR receive loop needs). Any
    /// `NEW_VALUE` seen before the delete is the stale hint write and is
    /// discarded.
    OwnPropertyDelete { our_property: u32, our_window: u32 },
}

/// Result from drain_events when a goal is set.
pub(super) enum DrainResult {
    /// Did not see the target event; caller should retry.
    NotFound,
    /// Saw SELECTION_NOTIFY; property field indicates owner's reply.
    SelectionNotifySeen { property: u32 },
    /// Saw PROPERTY_NOTIFY (new value); caller should read the property.
    PropertyNotifySeen,
    /// Saw the receiver's PROPERTY_DELETE on our get-property (INCR chunk 1 has
    /// just been written by `advance_incr_sends`).
    OwnPropertyDeleteSeen,
}

/// Drain all pending X events, dispatching SELECTION_REQUEST/CLEAR as they
/// arrive.  When a goal is set, returns as soon as the target event is seen.
pub(super) fn drain_events(state: &mut X11State, goal: DrainGoal) -> DrainResult {
    let fns = state.conn.fns();
    let raw = state.conn.raw();

    loop {
        // SAFETY: xcb_poll_for_event returns null when the event queue is empty.
        let ev = unsafe { (fns.xcb_poll_for_event)(raw) };
        if ev.is_null() {
            return DrainResult::NotFound;
        }

        // High bit is set on synthetic events; mask it to get the real type.
        // SAFETY: ev is non-null; first byte is response_type.
        let response_type = unsafe { *(ev as *const u8) } & 0x7f;

        let result = match response_type {
            XCB_SELECTION_REQUEST => {
                // SAFETY: ev is a valid SelectionRequest event (32 bytes).
                let req = unsafe { *(ev as *const SelectionRequestEvent) };
                handle_selection_request(state, &req);
                DrainResult::NotFound
            }
            XCB_SELECTION_CLEAR => {
                // SAFETY: ev is a valid SelectionClear event (32 bytes).
                let clr = unsafe { *(ev as *const SelectionClearEvent) };
                // Another client has taken the selection — drop our data.
                state.owned.remove(&clr.selection);
                DrainResult::NotFound
            }
            XCB_SELECTION_NOTIFY => {
                // SAFETY: ev is a valid SelectionNotify event (32 bytes).
                let notify = unsafe { *(ev as *const SelectionNotifyEvent) };
                match &goal {
                    DrainGoal::SelectionNotify {
                        our_property,
                        expected_target,
                    } if notify.requestor == state.window
                        && notify.target == *expected_target
                        && notify.property == *our_property =>
                    {
                        // SAFETY: ev was heap-allocated by xcb (via malloc); free it.
                        unsafe { libc::free(ev.cast()) };
                        return DrainResult::SelectionNotifySeen {
                            property: notify.property,
                        };
                    }
                    DrainGoal::SelectionNotify {
                        expected_target, ..
                    } if notify.requestor == state.window && notify.target == *expected_target => {
                        // Refusal: owner set property = XCB_NONE.
                        // SAFETY: ev was heap-allocated by xcb.
                        unsafe { libc::free(ev.cast()) };
                        return DrainResult::SelectionNotifySeen { property: XCB_NONE };
                    }
                    _ => {
                        // Not our notify or not looking for one; ignore.
                        DrainResult::NotFound
                    }
                }
            }
            XCB_PROPERTY_NOTIFY => {
                // SAFETY: ev is a valid PropertyNotify event (32 bytes).
                let pn = unsafe { *(ev as *const PropertyNotifyEvent) };

                // Always try to advance any in-flight INCR sends when we see
                // a property-delete on a requestor window, regardless of goal.
                if pn.state == XCB_PROPERTY_DELETE {
                    advance_incr_sends(state, pn.window, pn.atom);
                }

                match &goal {
                    DrainGoal::PropertyNotify {
                        our_property,
                        our_window,
                    } if pn.window == *our_window
                        && pn.atom == *our_property
                        && pn.state == XCB_PROPERTY_NEW_VALUE =>
                    {
                        // SAFETY: ev was heap-allocated by xcb.
                        unsafe { libc::free(ev.cast()) };
                        return DrainResult::PropertyNotifySeen;
                    }
                    DrainGoal::OwnPropertyDelete {
                        our_property,
                        our_window,
                    } if pn.window == *our_window
                        && pn.atom == *our_property
                        && pn.state == XCB_PROPERTY_DELETE =>
                    {
                        // `advance_incr_sends` above already wrote chunk 1 in
                        // response to this delete. Stop now so we don't also
                        // consume chunk 1's NEW_VALUE — the receive loop needs
                        // it. SAFETY: ev was heap-allocated by xcb.
                        unsafe { libc::free(ev.cast()) };
                        return DrainResult::OwnPropertyDeleteSeen;
                    }
                    _ => DrainResult::NotFound,
                }
            }
            _ => {
                // Ignore events we don't handle.
                DrainResult::NotFound
            }
        };

        // SAFETY: ev was heap-allocated by xcb (via malloc); free it.
        unsafe { libc::free(ev.cast()) };

        // Only return early for found-goal; otherwise keep draining.
        if !matches!(result, DrainResult::NotFound) {
            return result;
        }
    }
}
