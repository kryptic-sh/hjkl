//! X11 selection ownership, `SAVE_TARGETS` handshake, and clear handlers.

use std::collections::HashMap;
use std::ffi::c_void;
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
    mime_to_atom_or_name,
    sel_to_atom,
};
use super::{
    OwnedData,
    X11Op,
    X11OpResult,
    X11State,
    X11Thread,
    XCB_ATOM_ATOM,
    XCB_CURRENT_TIME,
    XCB_NONE,
    XCB_PROP_MODE_REPLACE,
};

/// SAVE_TARGETS handshake: how long to wait for the manager's initial
/// SELECTION_NOTIFY before giving up silently.
const SAVE_TARGETS_TIMEOUT_SECS: u64 = 5;

pub(super) fn do_set(
    state: &mut X11State,
    sel_atom: u32,
    mime_atom: u32,
    bytes: Vec<u8>,
) -> Result<(), ClipboardError> {
    // No payload size cap here — oversized payloads are served via INCR send
    // in handle_selection_request. The PayloadTooLarge error is still used by
    // the OSC 52 backend (and kept in ClipboardError for that purpose).

    let fns = state.conn.fns();
    let raw = state.conn.raw();
    let window = state.window;

    // Claim selection ownership with XCB_CURRENT_TIME so the server assigns
    // a monotonically increasing timestamp.
    // SAFETY: all args are valid; conn is live on this thread.
    unsafe {
        (fns.xcb_set_selection_owner)(raw, window, sel_atom, XCB_CURRENT_TIME);
    }
    // Flush before reading back the owner so the server has processed our claim.
    // SAFETY: conn is live.
    unsafe { (fns.xcb_flush)(raw) };

    // Verify we actually hold the selection (another client may have beaten us).
    let cookie = unsafe { (fns.xcb_get_selection_owner)(raw, sel_atom) };
    // SAFETY: reply must be freed with libc::free.
    let reply = unsafe { (fns.xcb_get_selection_owner_reply)(raw, cookie, std::ptr::null_mut()) };
    if reply.is_null() {
        return Err(ClipboardError::io_other(
            "xcb_get_selection_owner_reply returned null",
        ));
    }
    // SAFETY: reply is non-null; `owner` is at offset 8.
    let owner = unsafe { (*reply).owner };
    // SAFETY: reply was malloc'd by xcb.
    unsafe { libc::free(reply.cast()) };

    if owner != window {
        return Err(ClipboardError::io_other(
            "another client holds the selection",
        ));
    }

    // Replace any previously-owned data for this selection so that only the
    // most-recent format is advertised — mirrors Wayland (destroy source),
    // Windows (EmptyClipboard), and macOS (clearContents) behaviour.
    let data = state.owned.entry(sel_atom).or_insert_with(|| OwnedData {
        payloads: HashMap::new(),
        targets: Vec::new(),
    });
    data.targets.clear();
    data.payloads.clear();
    data.targets.push(mime_atom);
    data.payloads.insert(mime_atom, bytes);

    // Auto-SAVE_TARGETS: notify any clipboard manager so our data persists
    // after we exit. Only for CLIPBOARD (not PRIMARY — managers don't persist
    // primary selections by convention).
    let atoms = state.conn.atoms();
    if sel_atom == atoms.clipboard {
        do_save_targets(state);
    }

    Ok(())
}

/// Request the clipboard manager (if any) to save our clipboard data.
///
/// Fires CONVERT_SELECTION(CLIPBOARD_MANAGER, SAVE_TARGETS) and waits up to
/// 5 s for the initial acceptance SELECTION_NOTIFY. The manager then fetches
/// our data in the background; we do not block on that secondary transfer.
///
/// Silently skips if no manager owns the CLIPBOARD_MANAGER selection.
fn do_save_targets(state: &mut X11State) {
    let fns = state.conn.fns();
    let raw = state.conn.raw();
    let window = state.window;
    let atoms = state.conn.atoms();

    // Check if there is a clipboard manager.
    let cookie = unsafe { (fns.xcb_get_selection_owner)(raw, atoms.clipboard_manager) };
    // SAFETY: reply must be freed with libc::free.
    let reply = unsafe { (fns.xcb_get_selection_owner_reply)(raw, cookie, std::ptr::null_mut()) };
    if reply.is_null() {
        return; // X server error; skip silently.
    }
    // SAFETY: reply is non-null; owner at offset 8.
    let mgr = unsafe { (*reply).owner };
    // SAFETY: reply was malloc'd by xcb.
    unsafe { libc::free(reply.cast()) };

    if mgr == XCB_NONE {
        // No manager present — graceful no-op.
        return;
    }

    // Write a list of our CLIPBOARD mime atoms into our private property so
    // the manager can read which targets to save.
    let owned_atoms: Vec<u32> = state
        .owned
        .get(&atoms.clipboard)
        .map(|d| d.targets.clone())
        .unwrap_or_default();

    let our_property = atoms.hjkl_clipboard_get;
    let save_targets = atoms.save_targets;

    // SAFETY: owned_atoms is valid for owned_atoms.len() u32 values;
    // format=32 (atom list).
    unsafe {
        (fns.xcb_change_property)(
            raw,
            XCB_PROP_MODE_REPLACE,
            window,
            our_property,
            XCB_ATOM_ATOM,
            32,
            owned_atoms.len() as u32,
            owned_atoms.as_ptr().cast::<c_void>(),
        );
    }

    // Ask the manager to save our current data.
    // SAFETY: standard xcb call; all args valid.
    unsafe {
        (fns.xcb_convert_selection)(
            raw,
            window,
            atoms.clipboard_manager,
            atoms.save_targets,
            our_property,
            XCB_CURRENT_TIME,
        );
    }
    // SAFETY: conn live.
    unsafe { (fns.xcb_flush)(raw) };

    // Wait for SELECTION_NOTIFY accepting or refusing the SAVE_TARGETS.
    // We wait a short time for the initial handshake only — the manager
    // does the actual data copy in the background after that.
    let deadline = Instant::now() + Duration::from_secs(SAVE_TARGETS_TIMEOUT_SECS);
    loop {
        if let DrainResult::SelectionNotifySeen { .. } = drain_events(
            state,
            DrainGoal::SelectionNotify {
                our_property,
                expected_target: save_targets,
            },
        ) {
            // Manager accepted (or refused with NONE) — either way we are done.
            break;
        }
        if Instant::now() >= deadline {
            // Manager did not reply in time; skip silently.
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

pub(super) fn do_clear(state: &mut X11State, sel_atom: u32) -> Result<(), ClipboardError> {
    let fns = state.conn.fns();
    let raw = state.conn.raw();

    // Relinquish ownership by setting owner = XCB_NONE.
    // SAFETY: standard XCB call; conn is live on this thread.
    unsafe {
        (fns.xcb_set_selection_owner)(raw, XCB_NONE, sel_atom, XCB_CURRENT_TIME);
    }
    // SAFETY: conn is live.
    unsafe { (fns.xcb_flush)(raw) };

    state.owned.remove(&sel_atom);
    Ok(())
}

// ---------------------------------------------------------------------------
// Public helpers for lib.rs wiring
// ---------------------------------------------------------------------------

/// Set a clipboard payload via the X11 thread.
///
/// `Custom(s)` mime types are interned lazily on the bg thread using
/// `xcb_intern_atom` and cached for re-use. All other mime types use
/// pre-interned atoms from the `Atoms` struct.
pub fn set_clipboard(
    thread: &X11Thread,
    sel: Selection,
    mime: &MimeType,
    bytes: &[u8],
) -> Result<(), ClipboardError> {
    let (mime_atom, mime_name) = mime_to_atom_or_name(&thread.atoms, mime);
    let sel_atom = sel_to_atom(&thread.atoms, sel);

    let result = thread.send_sync(X11Op::Set {
        sel_atom,
        mime_atom,
        mime_name,
        bytes: bytes.to_vec(),
    })?;
    match result {
        X11OpResult::Set(r) => r,
        _ => unreachable!(),
    }
}

/// Clear a selection via the X11 thread.
pub fn clear_clipboard(thread: &X11Thread, sel: Selection) -> Result<(), ClipboardError> {
    let sel_atom = sel_to_atom(&thread.atoms, sel);
    let result = thread.send_sync(X11Op::Clear { sel_atom })?;
    match result {
        X11OpResult::Clear(r) => r,
        _ => unreachable!(),
    }
}
