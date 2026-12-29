//! Wayland clipboard operation handlers and public wrappers.

use std::collections::HashMap;

use crate::{
    ClipboardError,
    MimeType,
    Selection,
};

use super::super::wayland_wire::{
    encode_message,
    encode_string,
    encode_u32,
};
use super::io::receive_from_offer;
use super::protocol::{
    EXT_DEVICE_SET_SELECTION,
    EXT_MANAGER_CREATE_DATA_SOURCE,
    EXT_SOURCE_DESTROY,
    EXT_SOURCE_OFFER,
    ZWP_PRIMARY_DEVICE_SET_SELECTION,
    ZWP_PRIMARY_MANAGER_CREATE_SOURCE,
    ZWP_PRIMARY_SOURCE_DESTROY,
    ZWP_PRIMARY_SOURCE_OFFER,
    mimes_for,
};
use super::state::{
    OwnedSource,
    WaylandState,
};
use super::{
    WaylandOp,
    WaylandOpResult,
    WaylandRequest,
    WaylandThread,
};

// ---------------------------------------------------------------------------
// Op handlers
// ---------------------------------------------------------------------------

pub(super) fn handle_op(state: &mut WaylandState, req: WaylandRequest) {
    let result = match req.op {
        WaylandOp::Set { sel, mime, bytes } => {
            WaylandOpResult::Set(do_set(state, sel, mime, bytes))
        }
        WaylandOp::Clear { sel } => WaylandOpResult::Clear(do_clear(state, sel)),
        WaylandOp::Get { sel, mime } => WaylandOpResult::Get(do_get(state, sel, &mime)),
        WaylandOp::Available { sel } => WaylandOpResult::Available(do_available(state, sel)),
    };
    req.reply.resolve(result);
}

fn do_set(
    state: &mut WaylandState,
    sel: Selection,
    mime: MimeType,
    bytes: Vec<u8>,
) -> Result<(), ClipboardError> {
    if sel == Selection::Primary {
        return do_set_primary(state, mime, bytes);
    }

    // Destroy existing source if any, then create a fresh one.
    if let Some(old) = state.clipboard_source.take() {
        let msg = encode_message(old.id, EXT_SOURCE_DESTROY, &[]);
        let _ = state.socket.send(&msg, &[]);
    }

    let source_id = state.alloc_id();

    // manager.create_data_source(new_id)
    {
        let mut args = Vec::new();
        encode_u32(&mut args, source_id);
        let msg = encode_message(state.manager_id, EXT_MANAGER_CREATE_DATA_SOURCE, &args);
        state.socket.send(&msg, &[])?;
    }

    // Build the set of MIME types to offer.
    let mimes: Vec<String> = if let MimeType::Custom(ref s) = mime {
        vec![s.clone()]
    } else {
        mimes_for(&mime).iter().map(|s| s.to_string()).collect()
    };

    // Build payloads: all aliases serve the same bytes.
    let mut payloads: HashMap<String, Vec<u8>> = HashMap::new();
    for m in &mimes {
        payloads.insert(m.clone(), bytes.clone());
    }

    // source.offer(mime) for each offered mime type.
    for m in &mimes {
        let mut args = Vec::new();
        encode_string(&mut args, m);
        let msg = encode_message(source_id, EXT_SOURCE_OFFER, &args);
        state.socket.send(&msg, &[])?;
    }

    // device.set_selection(source)
    {
        let mut args = Vec::new();
        encode_u32(&mut args, source_id);
        let msg = encode_message(state.device_id, EXT_DEVICE_SET_SELECTION, &args);
        state.socket.send(&msg, &[])?;
    }

    state.clipboard_source = Some(OwnedSource {
        id: source_id,
        payloads,
        offered_mimes: mimes,
    });

    Ok(())
}

fn do_set_primary(
    state: &mut WaylandState,
    mime: MimeType,
    bytes: Vec<u8>,
) -> Result<(), ClipboardError> {
    if state.primary_device_id == 0 {
        return Err(ClipboardError::UnsupportedMime);
    }

    if let Some(old) = state.primary_source.take() {
        let msg = encode_message(old.id, ZWP_PRIMARY_SOURCE_DESTROY, &[]);
        let _ = state.socket.send(&msg, &[]);
    }

    let source_id = state.alloc_id();

    // primary_manager.create_source(new_id)
    {
        let mut args = Vec::new();
        encode_u32(&mut args, source_id);
        let msg = encode_message(
            state.primary_manager_id,
            ZWP_PRIMARY_MANAGER_CREATE_SOURCE,
            &args,
        );
        state.socket.send(&msg, &[])?;
    }

    let mimes: Vec<String> = if let MimeType::Custom(ref s) = mime {
        vec![s.clone()]
    } else {
        mimes_for(&mime).iter().map(|s| s.to_string()).collect()
    };

    let mut payloads: HashMap<String, Vec<u8>> = HashMap::new();
    for m in &mimes {
        payloads.insert(m.clone(), bytes.clone());
    }

    for m in &mimes {
        let mut args = Vec::new();
        encode_string(&mut args, m);
        let msg = encode_message(source_id, ZWP_PRIMARY_SOURCE_OFFER, &args);
        state.socket.send(&msg, &[])?;
    }

    // primary_device.set_selection(source, serial=0)
    {
        let mut args = Vec::new();
        encode_u32(&mut args, source_id);
        encode_u32(&mut args, 0); // serial; 0 accepted in headless/data-control context
        let msg = encode_message(
            state.primary_device_id,
            ZWP_PRIMARY_DEVICE_SET_SELECTION,
            &args,
        );
        state.socket.send(&msg, &[])?;
    }

    state.primary_source = Some(OwnedSource {
        id: source_id,
        payloads,
        offered_mimes: mimes,
    });

    Ok(())
}

fn do_clear(state: &mut WaylandState, sel: Selection) -> Result<(), ClipboardError> {
    if sel == Selection::Primary {
        return do_clear_primary(state);
    }

    // Destroy existing source.
    if let Some(source) = state.clipboard_source.take() {
        let msg = encode_message(source.id, EXT_SOURCE_DESTROY, &[]);
        let _ = state.socket.send(&msg, &[]);
    }

    // device.set_selection(0) — null source = NONE (clear).
    {
        let mut args = Vec::new();
        encode_u32(&mut args, 0);
        let msg = encode_message(state.device_id, EXT_DEVICE_SET_SELECTION, &args);
        state.socket.send(&msg, &[])?;
    }

    Ok(())
}

fn do_clear_primary(state: &mut WaylandState) -> Result<(), ClipboardError> {
    if state.primary_device_id == 0 {
        return Err(ClipboardError::UnsupportedMime);
    }

    if let Some(source) = state.primary_source.take() {
        let msg = encode_message(source.id, ZWP_PRIMARY_SOURCE_DESTROY, &[]);
        let _ = state.socket.send(&msg, &[]);
    }

    // primary_device.set_selection(0, serial=0) — null source = clear.
    {
        let mut args = Vec::new();
        encode_u32(&mut args, 0);
        encode_u32(&mut args, 0);
        let msg = encode_message(
            state.primary_device_id,
            ZWP_PRIMARY_DEVICE_SET_SELECTION,
            &args,
        );
        state.socket.send(&msg, &[])?;
    }

    Ok(())
}

/// Map a MIME type string to a MimeType variant.
///
/// Returns None for unknown MIME types (they are not surfaced in available()).
fn mime_str_to_type(s: &str) -> Option<MimeType> {
    match s {
        "text/plain;charset=utf-8" | "UTF8_STRING" | "text/plain" | "STRING" => {
            Some(MimeType::Text)
        }
        "text/html" => Some(MimeType::Html),
        "text/rtf" | "application/rtf" => Some(MimeType::Rtf),
        "text/uri-list" => Some(MimeType::UriList),
        "image/png" => Some(MimeType::Png),
        _ => None,
    }
}

/// Read bytes from the current offer for the given MIME type.
///
/// Protocol flow:
///  1. Create a pipe (read_fd, write_fd) with O_CLOEXEC.
///  2. Send offer.receive(mime, write_fd) — compositor forwards the fd to the
///     selection owner who writes the data and closes write_fd.
///  3. Close our copy of write_fd.
///  4. Read from read_fd until EOF.
fn do_get(
    state: &mut WaylandState,
    sel: Selection,
    mime: &MimeType,
) -> Result<Vec<u8>, ClipboardError> {
    // Self-paste short-circuit: when we own the data_source for this
    // selection, return the cached payload directly. Going through
    // offer.receive + read_fd_to_end would deadlock — the bg thread
    // cannot dispatch the matching `data_source.send` event while it's
    // blocked reading from the pipe.
    if let Some(own) = match sel {
        Selection::Clipboard => state.clipboard_source.as_ref(),
        Selection::Primary => state.primary_source.as_ref(),
    } {
        let candidates: &[&str] = match mime {
            MimeType::Text => &[
                "text/plain;charset=utf-8",
                "UTF8_STRING",
                "text/plain",
                "STRING",
            ],
            MimeType::Html => &["text/html"],
            MimeType::Rtf => &["text/rtf", "application/rtf"],
            MimeType::UriList => &["text/uri-list"],
            MimeType::Png => &["image/png"],
            MimeType::Custom(s) => &[s.as_str()],
        };
        for c in candidates {
            if let Some(bytes) = own.payloads.get(*c) {
                return Ok(bytes.clone());
            }
        }
        return Err(ClipboardError::UnsupportedMime);
    }

    let offer = match sel {
        Selection::Clipboard => state.current_clipboard_offer.as_ref(),
        Selection::Primary => state.current_primary_offer.as_ref(),
    };

    let offer = offer.ok_or(ClipboardError::UnsupportedMime)?;

    // Find the best matching MIME string the offer actually advertises.
    let candidates: &[&str] = match mime {
        MimeType::Text => &[
            "text/plain;charset=utf-8",
            "UTF8_STRING",
            "text/plain",
            "STRING",
        ],
        MimeType::Html => &["text/html"],
        MimeType::Rtf => &["text/rtf", "application/rtf"],
        MimeType::UriList => &["text/uri-list"],
        MimeType::Png => &["image/png"],
        MimeType::Custom(s) => {
            // For custom, try exact match.
            let found = offer.mimes.iter().any(|m| m == s.as_str());
            if !found {
                return Err(ClipboardError::UnsupportedMime);
            }
            let offer_id = offer.id;
            let is_primary = sel == Selection::Primary;
            return receive_from_offer(state, offer_id, s, is_primary);
        }
    };

    let mime_str = candidates
        .iter()
        .find(|c| offer.mimes.iter().any(|m| m == **c))
        .copied()
        .ok_or(ClipboardError::UnsupportedMime)?;

    let offer_id = offer.id;
    let is_primary = sel == Selection::Primary;
    receive_from_offer(state, offer_id, mime_str, is_primary)
}

fn do_available(state: &mut WaylandState, sel: Selection) -> Result<Vec<MimeType>, ClipboardError> {
    let offer = match sel {
        Selection::Clipboard => state.current_clipboard_offer.as_ref(),
        Selection::Primary => state.current_primary_offer.as_ref(),
    };

    let Some(offer) = offer else {
        return Ok(vec![]);
    };

    // Deduplicate by MimeType variant (first hit wins).
    let mut seen = std::collections::HashSet::new();
    let mut result = Vec::new();
    for mime_str in &offer.mimes {
        if let Some(mt) = mime_str_to_type(mime_str) {
            // Use discriminant as dedup key since MimeType isn't Hash.
            let key = match &mt {
                MimeType::Text => 0u8,
                MimeType::Html => 1,
                MimeType::Rtf => 2,
                MimeType::UriList => 3,
                MimeType::Png => 4,
                MimeType::Custom(_) => 5,
            };
            if seen.insert(key) {
                result.push(mt);
            }
        }
    }

    Ok(result)
}

// ---------------------------------------------------------------------------
// Public helpers for lib.rs wiring
// ---------------------------------------------------------------------------

pub fn set_clipboard(
    thread: &WaylandThread,
    sel: Selection,
    mime: &MimeType,
    bytes: &[u8],
) -> Result<(), ClipboardError> {
    let result = thread.send_sync(WaylandOp::Set {
        sel,
        mime: mime.clone(),
        bytes: bytes.to_vec(),
    })?;
    match result {
        WaylandOpResult::Set(r) => r,
        _ => unreachable!(),
    }
}

pub fn clear_clipboard(thread: &WaylandThread, sel: Selection) -> Result<(), ClipboardError> {
    let result = thread.send_sync(WaylandOp::Clear { sel })?;
    match result {
        WaylandOpResult::Clear(r) => r,
        _ => unreachable!(),
    }
}

pub fn get_clipboard(
    thread: &WaylandThread,
    sel: Selection,
    mime: &MimeType,
) -> Result<Vec<u8>, ClipboardError> {
    let result = thread.send_sync(WaylandOp::Get {
        sel,
        mime: mime.clone(),
    })?;
    match result {
        WaylandOpResult::Get(r) => r,
        _ => unreachable!(),
    }
}

pub fn available_clipboard(
    thread: &WaylandThread,
    sel: Selection,
) -> Result<Vec<MimeType>, ClipboardError> {
    let result = thread.send_sync(WaylandOp::Available { sel })?;
    match result {
        WaylandOpResult::Available(r) => r,
        _ => unreachable!(),
    }
}
