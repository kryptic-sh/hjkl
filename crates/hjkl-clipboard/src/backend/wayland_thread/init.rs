//! Wayland global binding and device initialisation.

use std::collections::HashMap;

use crate::ClipboardError;

use super::super::wayland::WaylandConnection;
use super::super::wayland_socket::WaylandSocket;
use super::super::wayland_wire::{
    encode_message,
    encode_string,
    encode_u32,
    parse_string,
    parse_u32,
};
use super::protocol::{
    EXT_DATA_CONTROL_MANAGER,
    EXT_MANAGER_GET_DATA_DEVICE,
    FIRST_CLIENT_ID,
    WL_CALLBACK_DONE,
    WL_DISPLAY_ERROR,
    WL_DISPLAY_ID,
    WL_DISPLAY_SYNC,
    WL_REGISTRY_BIND,
    WL_SEAT,
    ZWP_PRIMARY_MANAGER_GET_DEVICE,
    ZWP_PRIMARY_SEL_MANAGER,
};
use super::state::WaylandState;

// ---------------------------------------------------------------------------
// State initialisation (bind globals, create device)
// ---------------------------------------------------------------------------

fn init_bind(
    socket: &mut WaylandSocket,
    next_id: &mut u32,
    seat_name: u32,
    seat_version: u32,
    manager_name: u32,
) -> Result<(u32, u32, u32, u32), ClipboardError> {
    // Allocate IDs for: registry, sync, seat, manager, device.
    // We re-do registry + sync to get a fresh view during bind.
    // Re-use the object ids allocated in open() for registry(2)/callback(3)
    // but we need NEW ids for seat/manager/device which are post-open.
    let registry_id: u32 = 2; // same as open()

    // Allocate IDs one at a time, sequentially, in send order — so the
    // sequence on the wire is monotonically increasing without gaps.
    let seat_id = *next_id;
    *next_id += 1;

    // Step 1: bind wl_seat, sync, drain — isolates seat-bind failures.
    let seat_ver = seat_version.min(7);
    send_registry_bind(socket, registry_id, seat_name, WL_SEAT, seat_ver, seat_id)?;
    sync_or_die(socket, next_id, "after wl_seat bind")?;

    // Step 2: bind ext_data_control_manager_v1, sync, drain.
    let manager_id = *next_id;
    *next_id += 1;
    send_registry_bind(
        socket,
        registry_id,
        manager_name,
        EXT_DATA_CONTROL_MANAGER,
        1,
        manager_id,
    )?;
    sync_or_die(socket, next_id, "after ext_data_control_manager_v1 bind")?;

    // Step 3: manager.get_data_device(new_id, seat), sync, drain.
    let device_id = *next_id;
    *next_id += 1;
    {
        let mut args = Vec::new();
        encode_u32(&mut args, device_id);
        encode_u32(&mut args, seat_id);
        let msg = encode_message(manager_id, EXT_MANAGER_GET_DATA_DEVICE, &args);
        socket.send(&msg, &[])?;
    }
    let sync_id = sync_or_die(socket, next_id, "after manager.get_data_device")?;

    Ok((seat_id, manager_id, device_id, sync_id))
}

/// Allocate a fresh sync id, send `wl_display.sync(sync_id)`, drain until the
/// callback fires. Returns the sync id (last one used). `phase` is appended to
/// any wl_display.error message so the caller can identify which step failed.
fn sync_or_die(
    socket: &mut WaylandSocket,
    next_id: &mut u32,
    phase: &str,
) -> Result<u32, ClipboardError> {
    let sync_id = *next_id;
    *next_id += 1;
    let mut args = Vec::new();
    encode_u32(&mut args, sync_id);
    let msg = encode_message(WL_DISPLAY_ID, WL_DISPLAY_SYNC, &args);
    socket.send(&msg, &[])?;
    drain_until_sync_phased(socket, sync_id, phase)?;
    Ok(sync_id)
}

/// Like `drain_until_sync` but appends `phase` to any wl_display.error message.
fn drain_until_sync_phased(
    socket: &mut WaylandSocket,
    sync_id: u32,
    phase: &str,
) -> Result<(), ClipboardError> {
    for _ in 0..4096 {
        socket.recv(true)?;
        while let Some((hdr, args)) = socket.next_message() {
            if hdr.object_id == sync_id && hdr.opcode == WL_CALLBACK_DONE {
                return Ok(());
            }
            if hdr.object_id == WL_DISPLAY_ID && hdr.opcode == WL_DISPLAY_ERROR {
                let msg = parse_display_error(&args);
                return Err(ClipboardError::io_other(&format!(
                    "wl_display.error {phase}: {msg}"
                )));
            }
        }
    }
    Err(ClipboardError::io_other(&format!(
        "timed out waiting for bind sync callback ({phase})"
    )))
}

/// Send wl_registry.bind for a global (typeless new_id form).
///
/// Wire format for bind with typeless new_id (libwayland convention):
///   name:u32 + interface:string + version:u32 + new_id:u32
fn send_registry_bind(
    socket: &mut WaylandSocket,
    registry_id: u32,
    name: u32,
    interface: &str,
    version: u32,
    new_id: u32,
) -> Result<(), ClipboardError> {
    let mut args = Vec::new();
    encode_u32(&mut args, name);
    encode_string(&mut args, interface);
    encode_u32(&mut args, version);
    encode_u32(&mut args, new_id);
    let msg = encode_message(registry_id, WL_REGISTRY_BIND, &args);
    socket.send(&msg, &[])
}

/// Extract a human-readable description from `wl_display.error` args.
/// Args layout: object_id(u32) + code(u32) + message(string).
pub(super) fn parse_display_error(args: &[u8]) -> String {
    let Some((obj_id, rest)) = parse_u32(args) else {
        return "(malformed error event)".to_owned();
    };
    let Some((code, rest)) = parse_u32(rest) else {
        return format!("object={obj_id} (malformed code)");
    };
    let msg = if let Some((s, _)) = parse_string(rest) {
        s.to_owned()
    } else {
        "(no message)".to_owned()
    };
    format!("object={obj_id} code={code} msg={msg:?}")
}

impl WaylandState {
    pub(super) fn init(conn: WaylandConnection) -> Result<Self, ClipboardError> {
        // Extract the globals we need before consuming conn.
        let seat_global = conn
            .find_global(WL_SEAT)
            .ok_or(ClipboardError::FocusRequired)?;
        let seat_name = seat_global.name;
        let seat_version = seat_global.version;

        let manager_global = conn
            .find_global(EXT_DATA_CONTROL_MANAGER)
            .ok_or(ClipboardError::FocusRequired)?;
        let manager_name = manager_global.name;

        // Snapshot primary manager global before consuming conn.
        let primary_global = conn.find_global(ZWP_PRIMARY_SEL_MANAGER).cloned();

        // Destructure conn to get the socket and next_id.
        let (mut socket, mut next_id) = conn.into_parts();

        // Start client IDs at FIRST_CLIENT_ID to leave room for protocol objects.
        if next_id < FIRST_CLIENT_ID {
            next_id = FIRST_CLIENT_ID;
        }

        let (seat_id, manager_id, device_id, sync_id) = init_bind(
            &mut socket,
            &mut next_id,
            seat_name,
            seat_version,
            manager_name,
        )?;

        // Optionally bind zwp_primary_selection_device_manager_v1.
        let (primary_manager_id, primary_device_id) =
            if let Some(pm_global) = primary_global.as_ref() {
                let pm_name = pm_global.name;
                let pm_id = next_id;
                next_id += 1;
                let pd_id = next_id;
                next_id += 1;
                send_registry_bind(&mut socket, 2, pm_name, ZWP_PRIMARY_SEL_MANAGER, 1, pm_id)?;
                {
                    // zwp_primary_selection_device_manager.get_device(new_id, seat)
                    let mut args = Vec::new();
                    encode_u32(&mut args, pd_id);
                    encode_u32(&mut args, seat_id);
                    let msg = encode_message(pm_id, ZWP_PRIMARY_MANAGER_GET_DEVICE, &args);
                    socket.send(&msg, &[])?;
                }
                (pm_id, pd_id)
            } else {
                (0, 0)
            };

        Ok(Self {
            socket,
            next_id,
            seat_name,
            seat_id,
            manager_name,
            manager_id,
            device_id,
            sync_id,
            clipboard_source: None,
            primary_source: None,
            pending_offers: HashMap::new(),
            current_clipboard_offer: None,
            current_primary_offer: None,
            primary_device_id,
            primary_manager_id,
            offer_ids: HashMap::new(),
            pending_writes: Vec::new(),
            fatal_error: false,
        })
    }
}
