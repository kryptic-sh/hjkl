//! Wayland data-control and primary-selection wire constants and MIME tables.

use crate::MimeType;

// ---------------------------------------------------------------------------
// Wayland object IDs — well-known (from open()) and client-allocated.
// ---------------------------------------------------------------------------

// Reserved by protocol / phase 6a connection open.
pub(super) const WL_DISPLAY_ID: u32 = 1;
// const WL_REGISTRY_ID: u32 = 2;  // used during open()
// const WL_CALLBACK_ID: u32 = 3;  // used during open()

// Client allocations start at 4: 1 (display), 2 (registry), 3 (callback)
// are consumed during open(). Some compositors (sway/wlroots) reject bind
// requests with new_ids far above the contiguous client range with
// "invalid arguments" — libwayland-client itself allocates from 4
// monotonically, so we match that.
pub(super) const FIRST_CLIENT_ID: u32 = 4;

// ---------------------------------------------------------------------------
// ext_data_control_v1 interface names
// ---------------------------------------------------------------------------

pub(super) const EXT_DATA_CONTROL_MANAGER: &str = "ext_data_control_manager_v1";
pub(super) const WL_SEAT: &str = "wl_seat";

// zwp_primary_selection_device_manager_v1 interface name (optional).
pub(super) const ZWP_PRIMARY_SEL_MANAGER: &str = "zwp_primary_selection_device_manager_v1";

// ---------------------------------------------------------------------------
// Wayland opcodes (request side — what WE send)
// ---------------------------------------------------------------------------

// wl_display
pub(super) const WL_DISPLAY_SYNC: u16 = 0;
// WL_DISPLAY_GET_REGISTRY sent during connection open (wayland.rs), not re-sent here.
#[allow(dead_code)]
pub(super) const WL_DISPLAY_GET_REGISTRY: u16 = 1;

// wl_registry
pub(super) const WL_REGISTRY_BIND: u16 = 0;

// ext_data_control_manager_v1 requests
pub(super) const EXT_MANAGER_CREATE_DATA_SOURCE: u16 = 0;
pub(super) const EXT_MANAGER_GET_DATA_DEVICE: u16 = 1;

// ext_data_control_device_v1 requests
pub(super) const EXT_DEVICE_SET_SELECTION: u16 = 0;
// PRIMARY selection via ext_data_control uses the zwp protocol path instead.
#[allow(dead_code)]
pub(super) const EXT_DEVICE_SET_PRIMARY_SELECTION: u16 = 2;

// ext_data_control_source_v1 requests
pub(super) const EXT_SOURCE_OFFER: u16 = 0;
pub(super) const EXT_SOURCE_DESTROY: u16 = 1;

// ext_data_control_offer_v1 requests
pub(super) const EXT_OFFER_RECEIVE: u16 = 0;
pub(super) const EXT_OFFER_DESTROY: u16 = 1;

// zwp_primary_selection_device_manager_v1 requests
pub(super) const ZWP_PRIMARY_MANAGER_CREATE_SOURCE: u16 = 0;
pub(super) const ZWP_PRIMARY_MANAGER_GET_DEVICE: u16 = 1;

// zwp_primary_selection_device_v1 requests
pub(super) const ZWP_PRIMARY_DEVICE_SET_SELECTION: u16 = 0;

// zwp_primary_selection_source_v1 requests
pub(super) const ZWP_PRIMARY_SOURCE_OFFER: u16 = 0;
pub(super) const ZWP_PRIMARY_SOURCE_DESTROY: u16 = 1;

// zwp_primary_selection_offer_v1 requests
pub(super) const ZWP_PRIMARY_OFFER_RECEIVE: u16 = 0;
pub(super) const ZWP_PRIMARY_OFFER_DESTROY: u16 = 1;

// ---------------------------------------------------------------------------
// Wayland event opcodes (what WE receive)
// ---------------------------------------------------------------------------

// wl_display events
pub(super) const WL_DISPLAY_ERROR: u16 = 0;
pub(super) const WL_DISPLAY_DELETE_ID: u16 = 1;

// wl_registry events
// const WL_REGISTRY_GLOBAL: u16 = 0; // handled in open()

// wl_callback events
pub(super) const WL_CALLBACK_DONE: u16 = 0;

// ext_data_control_source_v1 events
pub(super) const EXT_SOURCE_SEND: u16 = 0;
pub(super) const EXT_SOURCE_CANCELLED: u16 = 1;

// ext_data_control_offer_v1 events
pub(super) const EXT_OFFER_OFFER: u16 = 0; // offer.offer(mime_type: string)

// ext_data_control_device_v1 events
pub(super) const EXT_DEVICE_DATA_OFFER: u16 = 0; // new offer object introduced
pub(super) const EXT_DEVICE_SELECTION: u16 = 1; // offer made current for CLIPBOARD
pub(super) const EXT_DEVICE_FINISHED: u16 = 2;
pub(super) const EXT_DEVICE_PRIMARY_SELECTION: u16 = 3; // offer made current for PRIMARY

// zwp_primary_selection_source_v1 events
pub(super) const ZWP_PRIMARY_SOURCE_SEND: u16 = 0;
pub(super) const ZWP_PRIMARY_SOURCE_CANCELLED: u16 = 1;

// zwp_primary_selection_offer_v1 events
// offer.offer events from zwp offers routed via EXT_OFFER_OFFER opcode (same value).
#[allow(dead_code)]
pub(super) const ZWP_PRIMARY_OFFER_OFFER: u16 = 0;

// zwp_primary_selection_device_v1 events
pub(super) const ZWP_PRIMARY_DEVICE_DATA_OFFER: u16 = 0;
pub(super) const ZWP_PRIMARY_DEVICE_SELECTION: u16 = 1;

// ---------------------------------------------------------------------------
// MIME type strings for ext_data_control_source
// ---------------------------------------------------------------------------

/// MIME types we advertise for MimeType::Text.
const TEXT_MIME_TYPES: &[&str] = &[
    "text/plain;charset=utf-8",
    "text/plain",
    "UTF8_STRING",
    "STRING",
];

/// MIME types we advertise for MimeType::Html.
const HTML_MIME_TYPES: &[&str] = &["text/html"];

/// MIME types we advertise for MimeType::Rtf.
const RTF_MIME_TYPES: &[&str] = &["text/rtf", "application/rtf"];

/// MIME types we advertise for MimeType::UriList.
const URI_LIST_MIME_TYPES: &[&str] = &["text/uri-list"];

/// MIME types we advertise for MimeType::Png.
const PNG_MIME_TYPES: &[&str] = &["image/png"];

pub(super) fn mimes_for(mime: &MimeType) -> &'static [&'static str] {
    match mime {
        MimeType::Text => TEXT_MIME_TYPES,
        MimeType::Html => HTML_MIME_TYPES,
        MimeType::Rtf => RTF_MIME_TYPES,
        MimeType::UriList => URI_LIST_MIME_TYPES,
        MimeType::Png => PNG_MIME_TYPES,
        MimeType::Custom(_) => &[], // handled separately
    }
}
