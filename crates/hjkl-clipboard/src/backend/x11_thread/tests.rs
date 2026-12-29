//! Unit and Xvfb integration tests for the X11 clipboard thread.

use crate::{
    MimeType,
    Selection,
};

use super::super::test_process::{
    Reaped,
    tie_to_this_thread,
};
use super::super::x11_test_server;
use super::events::{
    PropertyNotifyEvent,
    SelectionNotifyEvent,
    SelectionRequestEvent,
};
use super::*;
use std::io::Write;
use std::path::Path;
use std::process::{
    Command,
    Stdio,
};
use std::sync::Mutex;
use std::time::{
    Duration,
    Instant,
};

// Serializes all X11 thread tests — they share a singleton connection.
static TEST_LOCK: Mutex<()> = Mutex::new(());

/// This process's test display, or `None` where there is no Xvfb.
fn ensure_xvfb() -> Option<&'static str> {
    x11_test_server::display()
}

/// Run xclip against the test display. Returns stdout on success.
fn xclip(args: &[&str]) -> Option<Vec<u8>> {
    if !Path::new("/usr/bin/xclip").exists() {
        return None;
    }
    let display = ensure_xvfb()?;
    let mut command = Command::new("/usr/bin/xclip");
    command
        .args(args)
        .env("DISPLAY", display)
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let output = tie_to_this_thread(&mut command).output().ok()?;
    Some(output.stdout)
}

fn xclip_clipboard() -> Option<Vec<u8>> {
    xclip(&["-selection", "clipboard", "-o"])
}

fn xclip_primary() -> Option<Vec<u8>> {
    xclip(&["-selection", "primary", "-o"])
}

fn xclip_typed(sel: &str, mime: &str) -> Option<Vec<u8>> {
    xclip(&["-selection", sel, "-t", mime, "-o"])
}

/// Write data into xclip's clipboard. The returned xclip owns the selection
/// until it is dropped; `-quiet` keeps it from forking a copy of itself
/// that nothing could reap.
fn xclip_write(sel: &str, data: &[u8]) -> Option<Reaped> {
    if !Path::new("/usr/bin/xclip").exists() {
        return None;
    }
    let display = ensure_xvfb()?;
    let mut command = Command::new("/usr/bin/xclip");
    command
        .args(["-selection", sel, "-i", "-quiet"])
        .env("DISPLAY", display)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = Reaped(tie_to_this_thread(&mut command).spawn().ok()?);
    if let Some(mut stdin) = child.0.stdin.take() {
        stdin.write_all(data).ok()?;
    }
    Some(child)
}

/// Write data into xclip's clipboard and wait until xclip actually owns the
/// selection. The ownership claim is async after the stdin write closes, so
/// a fixed sleep races on loaded CI hosts (available_lists_text flaked with
/// an empty TARGETS list for exactly this reason). Polls available() until
/// it reports a non-empty mime list; if ownership never lands within the
/// deadline, returns the child anyway so the caller's assertion fails
/// loudly rather than silently skipping a real regression.
fn xclip_write_owned(sel: &str, data: &[u8]) -> Option<Reaped> {
    let selection = match sel {
        "clipboard" => Selection::Clipboard,
        "primary" => Selection::Primary,
        other => panic!("xclip_write_owned: unknown selection {other:?}"),
    };
    let thread = get_thread()?;
    // Drop whatever an earlier test left, so that a non-empty list below
    // can only be xclip's.
    clear_clipboard(thread, selection).expect("clear failed");
    let child = xclip_write(sel, data)?;
    let deadline = Instant::now() + Duration::from_secs(5);
    while available_clipboard(thread, selection).map_or(true, |m| m.is_empty()) {
        if Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    Some(child)
}

/// Initialize Xvfb + get the singleton X11Thread for tests.
fn get_thread() -> Option<&'static X11Thread> {
    ensure_xvfb()?;
    match x11_thread() {
        Ok(t) => Some(t),
        Err(e) => {
            eprintln!("SKIP: x11_thread init failed: {e}");
            None
        }
    }
}

// -----------------------------------------------------------------------
// Connection-plumbing test (moved from x11.rs).
// -----------------------------------------------------------------------

/// Open a fresh X11Connection against the test server and verify
/// screen info + atom interning produced sane values.
#[test]
fn xvfb_connection_and_atoms() {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if ensure_xvfb().is_none() {
        return;
    }

    let conn = match super::super::x11::X11Connection::open() {
        Ok(c) => c,
        Err(ClipboardError::LibNotFound) => {
            eprintln!("SKIP xvfb_connection_and_atoms: libxcb.so.1 not found");
            return;
        }
        Err(e) => panic!("X11Connection::open failed: {e}"),
    };

    let screen = conn.screen();
    assert_eq!(screen.width, 800, "screen width mismatch");
    assert_eq!(screen.height, 600, "screen height mismatch");
    assert_ne!(screen.root, 0, "root window must be non-zero");
    assert_ne!(screen.root_visual, 0, "root visual must be non-zero");
    assert!(
        screen.max_request_len_bytes > 0,
        "max_request_len_bytes must be > 0"
    );

    let a = conn.atoms();
    for (val, name) in [
        (a.clipboard, "CLIPBOARD"),
        (a.primary, "PRIMARY"),
        (a.targets, "TARGETS"),
        (a.utf8_string, "UTF8_STRING"),
        (a.string, "STRING"),
        (a.text_plain_utf8, "text/plain;charset=utf-8"),
        (a.text_html, "text/html"),
        (a.text_rtf, "text/rtf"),
        (a.text_uri_list, "text/uri-list"),
        (a.image_png, "image/png"),
        (a.incr, "INCR"),
        (a.clipboard_manager, "CLIPBOARD_MANAGER"),
        (a.save_targets, "SAVE_TARGETS"),
        (a.hjkl_clipboard_get, "HJKL_CLIPBOARD_GET"),
    ] {
        assert_ne!(val, 0, "atom {name} must be non-zero");
    }
}

// -----------------------------------------------------------------------
// 5b tests (set/clear)
// -----------------------------------------------------------------------

#[test]
fn set_clear_clipboard_text() {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(thread) = get_thread() else { return };

    let text = b"hello-x11-5b";
    set_clipboard(thread, Selection::Clipboard, &MimeType::Text, text)
        .expect("set_clipboard failed");

    // Give the X11 thread time to process the ownership claim and respond
    // to any queued SELECTION_REQUEST events from xclip.
    std::thread::sleep(Duration::from_millis(150));

    let Some(out) = xclip_clipboard() else {
        eprintln!("SKIP set_clear_clipboard_text: xclip not available");
        return;
    };
    assert_eq!(out, text, "xclip clipboard read mismatch");

    clear_clipboard(thread, Selection::Clipboard).expect("clear_clipboard failed");

    std::thread::sleep(Duration::from_millis(150));

    // After clear the selection has no owner; xclip returns empty output.
    let after = xclip_clipboard().unwrap_or_default();
    assert!(
        after.is_empty(),
        "expected empty after clear, got: {after:?}"
    );
}

#[test]
fn set_primary_text() {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(thread) = get_thread() else { return };

    let text = b"primary-selection-5b";
    set_clipboard(thread, Selection::Primary, &MimeType::Text, text).expect("set primary failed");

    std::thread::sleep(Duration::from_millis(150));

    let Some(out) = xclip_primary() else {
        eprintln!("SKIP set_primary_text: xclip not available");
        return;
    };
    assert_eq!(out, text, "xclip primary read mismatch");
}

#[test]
fn set_html_payload() {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(thread) = get_thread() else { return };

    let html = b"<b>hello</b>";
    set_clipboard(thread, Selection::Clipboard, &MimeType::Html, html).expect("set html failed");

    std::thread::sleep(Duration::from_millis(150));

    let Some(out) = xclip_typed("clipboard", "text/html") else {
        eprintln!("SKIP set_html_payload: xclip not available");
        return;
    };
    assert_eq!(out, html, "xclip html read mismatch");
}

// payload_too_large_errors: removed in 5d — do_set no longer rejects large
// payloads; handle_selection_request uses INCR send instead. The
// large_payload_self_loop test below exercises this new path.

#[test]
fn set_replaces_previous() {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(thread) = get_thread() else { return };

    set_clipboard(thread, Selection::Clipboard, &MimeType::Text, b"hello")
        .expect("first set failed");
    std::thread::sleep(Duration::from_millis(150));

    set_clipboard(thread, Selection::Clipboard, &MimeType::Text, b"world")
        .expect("second set failed");
    std::thread::sleep(Duration::from_millis(150));

    let Some(out) = xclip_clipboard() else {
        eprintln!("SKIP set_replaces_previous: xclip not available");
        return;
    };
    assert_eq!(out, b"world", "expected 'world' after replace");
}

#[test]
fn targets_reply_excludes_multiple() {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(thread) = get_thread() else { return };

    set_clipboard(thread, Selection::Clipboard, &MimeType::Text, b"hello")
        .expect("set_clipboard failed");
    std::thread::sleep(Duration::from_millis(150));

    // Request the TARGETS list the way a third-party client would. xclip
    // decodes the atom IDs back to their names, newline-separated.
    let Some(raw) = xclip_typed("clipboard", "TARGETS") else {
        eprintln!("SKIP targets_reply_excludes_multiple: xclip not available");
        return;
    };

    let text = String::from_utf8_lossy(&raw);
    let names: Vec<&str> = text.split_whitespace().collect();

    // MULTIPLE was removed from the advertisement (ICCCM 2.6.2: don't
    // advertise a target you refuse to serve), so it must not appear.
    assert!(
        names.contains(&"TARGETS"),
        "TARGETS reply must list TARGETS, got: {names:?}"
    );
    assert!(
        names.contains(&"UTF8_STRING"),
        "TARGETS reply must list UTF8_STRING, got: {names:?}"
    );
    assert!(
        !names.contains(&"MULTIPLE"),
        "TARGETS reply must not advertise MULTIPLE, got: {names:?}"
    );
}

// -----------------------------------------------------------------------
// 5c tests (get/available)
// -----------------------------------------------------------------------

#[test]
fn get_clipboard_text() {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(thread) = get_thread() else { return };

    let data = b"hello-get-5c\n";

    // Write via xclip; it owns the selection until the test ends.
    let Some(_owner) = xclip_write_owned("clipboard", data) else {
        eprintln!("SKIP get_clipboard_text: xclip not available");
        return;
    };

    let result = get_clipboard(thread, Selection::Clipboard, &MimeType::Text);

    let bytes = result.expect("get_clipboard failed");
    assert_eq!(bytes, data, "get_clipboard text mismatch");
}

#[test]
fn get_primary_text() {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(thread) = get_thread() else { return };

    let data = b"primary-get-5c\n";

    let Some(_owner) = xclip_write_owned("primary", data) else {
        eprintln!("SKIP get_primary_text: xclip not available");
        return;
    };

    let result = get_clipboard(thread, Selection::Primary, &MimeType::Text);

    let bytes = result.expect("get_clipboard (primary) failed");
    assert_eq!(bytes, data, "get_clipboard primary text mismatch");
}

#[test]
fn get_after_self_set() {
    // We own the selection and then try to read it back from ourselves.
    // The X server sends our own window a SELECTION_REQUEST which our event
    // loop dispatches inside do_get's wait loop, so this must not deadlock.
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(thread) = get_thread() else { return };

    set_clipboard(thread, Selection::Clipboard, &MimeType::Text, b"loop").expect("set failed");
    std::thread::sleep(Duration::from_millis(50));

    let bytes =
        get_clipboard(thread, Selection::Clipboard, &MimeType::Text).expect("self-read failed");
    assert_eq!(bytes, b"loop", "self-read mismatch");
}

#[test]
fn available_lists_text() {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(thread) = get_thread() else { return };

    let Some(_owner) = xclip_write_owned("clipboard", b"available-test\n") else {
        eprintln!("SKIP available_lists_text: xclip not available");
        return;
    };

    let result = available_clipboard(thread, Selection::Clipboard);

    let mimes = result.expect("available_clipboard failed");
    assert!(
        mimes.contains(&MimeType::Text),
        "expected Text in available mimes, got: {mimes:?}"
    );
}

#[test]
fn get_unowned_returns_unsupported() {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(thread) = get_thread() else { return };

    // Clear so there is no owner.
    clear_clipboard(thread, Selection::Clipboard).expect("clear failed");
    std::thread::sleep(Duration::from_millis(100));

    let err = get_clipboard(thread, Selection::Clipboard, &MimeType::Text)
        .expect_err("expected error for unowned selection");
    assert!(
        matches!(err, ClipboardError::UnsupportedMime),
        "expected UnsupportedMime, got: {err}"
    );
}

#[test]
fn available_no_owner_returns_empty() {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(thread) = get_thread() else { return };

    clear_clipboard(thread, Selection::Clipboard).expect("clear failed");
    std::thread::sleep(Duration::from_millis(100));

    let mimes = available_clipboard(thread, Selection::Clipboard)
        .expect("available_clipboard should return Ok");
    assert!(
        mimes.is_empty(),
        "expected empty available list, got: {mimes:?}"
    );
}

// -----------------------------------------------------------------------
// 5d tests (INCR send + auto-SAVE_TARGETS)
// -----------------------------------------------------------------------

/// 1 MiB payload well over xvfb's default ~256 KB max_request_length.
/// We set it (which stores it; INCR send fires when a reader asks for it)
/// and then get it back via our own do_get, which uses our INCR receive
/// (5c).  This exercises both INCR send and INCR receive end-to-end via
/// a self-loop through the X server.
///
/// The send path this covers is the reordered one: `start_incr_send`
/// writes the INCR size-hint property *before* `SELECTION_NOTIFY` (ICCCM
/// §2.5), so the hint is on the server when the requestor reads it. The
/// hint-vs-notify *ordering* itself is a wire race that a same-connection
/// self-loop cannot distinguish — this test guards the mechanism, not the
/// interleaving.
#[test]
fn large_payload_self_loop() {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(thread) = get_thread() else { return };

    // 1 MiB of a repeating pattern so any data corruption is obvious.
    let size = 1024 * 1024;
    let payload: Vec<u8> = (0u8..=255).cycle().take(size).collect();

    set_clipboard(thread, Selection::Clipboard, &MimeType::Text, &payload)
        .expect("set large payload failed");

    // do_get → SELECTION_REQUEST → INCR send → INCR receive.
    let received = get_clipboard(thread, Selection::Clipboard, &MimeType::Text)
        .expect("get large payload failed");

    assert_eq!(
        received.len(),
        size,
        "large payload length mismatch: got {} expected {size}",
        received.len()
    );
    assert_eq!(received, payload, "large payload content mismatch");
}

// -----------------------------------------------------------------------
// Mock CLIPBOARD_MANAGER
// -----------------------------------------------------------------------
//
// The mock thread owns the CLIPBOARD_MANAGER selection on the same Xvfb
// display as the singleton X11Thread.  It accepts SAVE_TARGETS requests
// and fetches all advertised targets, storing them in received_payloads.
//
// Architecture notes:
//   - The mock opens its OWN X11 connection (separate from the singleton).
//   - It uses xcb_wait_for_event (blocking) on its own connection.
//   - Shutdown via an AtomicBool polled from a second thread that calls
//     xcb_send_event to unblock the wait — but since xcb_wait_for_event
//     blocks indefinitely, we instead use a short-lived test that relies
//     on the mock thread stopping when the connection is dropped.
//   - Simpler approach used here: the mock thread loops with
//     xcb_poll_for_event + 10 ms sleep until a stop flag is set.

use std::collections::HashMap as TestHashMap;
use std::sync::Arc;
use std::sync::atomic::{
    AtomicBool,
    Ordering,
};

struct MockManager {
    handle: std::thread::JoinHandle<()>,
    saw_save_targets: Arc<AtomicBool>,
    received_payloads: Arc<Mutex<TestHashMap<u32, Vec<u8>>>>,
    stop: Arc<AtomicBool>,
}

impl MockManager {
    /// Spawn the mock clipboard manager on the test display.
    fn spawn() -> Option<Self> {
        let saw_save_targets = Arc::new(AtomicBool::new(false));
        let received_payloads = Arc::new(Mutex::new(TestHashMap::new()));
        let stop = Arc::new(AtomicBool::new(false));

        let saw2 = Arc::clone(&saw_save_targets);
        let payloads2 = Arc::clone(&received_payloads);
        let stop2 = Arc::clone(&stop);

        let handle = std::thread::Builder::new()
            .name("mock-clipboard-manager".into())
            .spawn(move || {
                // A connection of its own, apart from the singleton's.
                let conn = match super::super::x11::X11Connection::open() {
                    Ok(c) => c,
                    Err(e) => {
                        eprintln!("MockManager: connection failed: {e}");
                        return;
                    }
                };
                mock_manager_run(conn, saw2, payloads2, stop2);
            })
            .ok()?;

        Some(Self {
            handle,
            saw_save_targets,
            received_payloads,
            stop,
        })
    }

    fn stop_and_join(self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = self.handle.join();
    }
}

/// Core loop for the mock manager thread.
fn mock_manager_run(
    conn: super::super::x11::X11Connection,
    saw_save_targets: Arc<AtomicBool>,
    received_payloads: Arc<Mutex<TestHashMap<u32, Vec<u8>>>>,
    stop: Arc<AtomicBool>,
) {
    use std::ffi::c_void;

    let fns = conn.fns();
    let raw = conn.raw();
    let atoms = conn.atoms();

    // Create an invisible window to hold CLIPBOARD_MANAGER ownership.
    // SAFETY: xcb_generate_id returns a fresh XID.
    let wid = unsafe { (fns.xcb_generate_id)(raw) };
    let screen = conn.screen();
    // SAFETY: all parameters valid; conn live on this thread.
    let event_mask_mock: u32 = XCB_EVENT_MASK_PROPERTY_CHANGE;
    unsafe {
        (fns.xcb_create_window)(
            raw,
            screen.root_depth,
            wid,
            screen.root,
            0,
            0,
            1,
            1,
            0,
            XCB_WINDOW_CLASS_INPUT_OUTPUT,
            screen.root_visual,
            XCB_CW_EVENT_MASK,
            std::ptr::addr_of!(event_mask_mock).cast::<c_void>(),
        );
    }

    // A property atom for our own get requests (we use HJKL_CLIPBOARD_GET
    // from our atoms — but this is a *different* connection so we intern
    // our own copy).
    let mgr_property = atoms.hjkl_clipboard_get; // same atom ID, different connection

    // Claim CLIPBOARD_MANAGER ownership.
    // SAFETY: conn live; wid and clipboard_manager atom valid.
    unsafe {
        (fns.xcb_set_selection_owner)(raw, wid, atoms.clipboard_manager, XCB_CURRENT_TIME);
        (fns.xcb_flush)(raw);
    }

    loop {
        if stop.load(Ordering::SeqCst) {
            break;
        }

        // SAFETY: xcb_poll_for_event returns null when queue is empty.
        let ev = unsafe { (fns.xcb_poll_for_event)(raw) };
        if ev.is_null() {
            std::thread::sleep(Duration::from_millis(10));
            continue;
        }

        // SAFETY: first byte is response_type.
        let response_type = unsafe { *(ev as *const u8) } & 0x7f;

        match response_type {
            XCB_SELECTION_REQUEST => {
                // SAFETY: ev is a valid 32-byte SelectionRequestEvent.
                let req = unsafe { *(ev as *const SelectionRequestEvent) };
                if req.target == atoms.save_targets {
                    saw_save_targets.store(true, Ordering::SeqCst);

                    // Read the TARGETS list from the requestor's property.
                    let prop = if req.property == XCB_NONE {
                        req.target
                    } else {
                        req.property
                    };
                    let targets = mock_read_property(fns, raw, req.requestor, prop);
                    // targets is a list of u32 atoms (format=32).
                    let atom_list: Vec<u32> = targets
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|c| u32::from_ne_bytes([c[0], c[1], c[2], c[3]]))
                        .collect();

                    // Fetch each target from the requestor.
                    for target in atom_list {
                        if target == atoms.targets {
                            continue; // skip the TARGETS protocol atom
                        }
                        // Ask requestor to write target into our property.
                        // SAFETY: valid xcb call.
                        unsafe {
                            (fns.xcb_delete_property)(raw, wid, mgr_property);
                            (fns.xcb_convert_selection)(
                                raw,
                                wid,
                                atoms.clipboard,
                                target,
                                mgr_property,
                                XCB_CURRENT_TIME,
                            );
                            (fns.xcb_flush)(raw);
                        }

                        // Wait for SELECTION_NOTIFY for this target (up to 5 s).
                        let deadline = Instant::now() + Duration::from_secs(5);
                        'wait: loop {
                            let ev2 = unsafe { (fns.xcb_poll_for_event)(raw) };
                            if !ev2.is_null() {
                                let rt2 = unsafe { *(ev2 as *const u8) } & 0x7f;
                                if rt2 == XCB_SELECTION_NOTIFY {
                                    // SAFETY: ev2 is valid SelectionNotifyEvent.
                                    let sn = unsafe { *(ev2 as *const SelectionNotifyEvent) };
                                    if sn.requestor == wid {
                                        // Read the property (may be INCR).
                                        if sn.property != XCB_NONE {
                                            let data = mock_read_full(
                                                fns,
                                                raw,
                                                wid,
                                                mgr_property,
                                                atoms.incr,
                                            );
                                            received_payloads.lock().unwrap().insert(target, data);
                                        }
                                        unsafe { libc::free(ev2.cast()) };
                                        break 'wait;
                                    }
                                }
                                unsafe { libc::free(ev2.cast()) };
                            }
                            if Instant::now() >= deadline {
                                break 'wait;
                            }
                            std::thread::sleep(Duration::from_millis(5));
                        }
                    }

                    // Send SELECTION_NOTIFY back to the requestor to signal
                    // we accepted SAVE_TARGETS.
                    let mut buf = [0u8; 32];
                    buf[0] = XCB_SELECTION_NOTIFY;
                    buf[4..8].copy_from_slice(&req.time.to_ne_bytes());
                    buf[8..12].copy_from_slice(&req.requestor.to_ne_bytes());
                    buf[12..16].copy_from_slice(&req.selection.to_ne_bytes());
                    buf[16..20].copy_from_slice(&req.target.to_ne_bytes());
                    let reply_prop = if req.property == XCB_NONE {
                        XCB_NONE
                    } else {
                        req.property
                    };
                    buf[20..24].copy_from_slice(&reply_prop.to_ne_bytes());
                    // SAFETY: valid 32-byte event buffer; destination = requestor.
                    unsafe {
                        (fns.xcb_send_event)(raw, 0, req.requestor, 0, buf.as_ptr().cast());
                        (fns.xcb_flush)(raw);
                    }
                }
            }
            XCB_SELECTION_CLEAR => {
                // We lost CLIPBOARD_MANAGER — another manager claimed it.
                break;
            }
            _ => {}
        }

        // SAFETY: ev was heap-allocated by xcb.
        unsafe { libc::free(ev.cast()) };
    }
}

/// Read a plain property from window `w`, property atom `prop`.
/// Returns raw bytes (no delete).
fn mock_read_property(
    fns: &super::super::dlopen::XcbFns,
    raw: *mut super::super::dlopen::XcbConnection,
    w: u32,
    prop: u32,
) -> Vec<u8> {
    let cookie = unsafe {
        (fns.xcb_get_property)(raw, 0, w, prop, XCB_GET_PROPERTY_TYPE_ANY, 0, u32::MAX / 4)
    };
    let reply = unsafe { (fns.xcb_get_property_reply)(raw, cookie, std::ptr::null_mut()) };
    if reply.is_null() {
        return Vec::new();
    }
    let vptr = unsafe { (fns.xcb_get_property_value)(reply) };
    let vlen = unsafe { (fns.xcb_get_property_value_length)(reply) } as usize;
    let bytes = if vlen > 0 && !vptr.is_null() {
        // SAFETY: vptr is valid for vlen bytes inside reply allocation.
        unsafe { std::slice::from_raw_parts(vptr as *const u8, vlen).to_vec() }
    } else {
        Vec::new()
    };
    // SAFETY: reply was malloc'd by xcb.
    unsafe { libc::free(reply.cast()) };
    bytes
}

/// Read a property from our own window, handling INCR if needed.
/// Reads then deletes (delete=1).
fn mock_read_full(
    fns: &super::super::dlopen::XcbFns,
    raw: *mut super::super::dlopen::XcbConnection,
    wid: u32,
    prop: u32,
    incr_atom: u32,
) -> Vec<u8> {
    let cookie = unsafe {
        (fns.xcb_get_property)(
            raw,
            1,
            wid,
            prop,
            XCB_GET_PROPERTY_TYPE_ANY,
            0,
            u32::MAX / 4,
        )
    };
    let reply = unsafe { (fns.xcb_get_property_reply)(raw, cookie, std::ptr::null_mut()) };
    if reply.is_null() {
        return Vec::new();
    }
    let type_atom = unsafe { (*reply).r#type };
    let vptr = unsafe { (fns.xcb_get_property_value)(reply) };
    let vlen = unsafe { (fns.xcb_get_property_value_length)(reply) } as usize;
    let initial = if vlen > 0 && !vptr.is_null() {
        unsafe { std::slice::from_raw_parts(vptr as *const u8, vlen).to_vec() }
    } else {
        Vec::new()
    };
    unsafe { libc::free(reply.cast()) };

    if type_atom != incr_atom {
        return initial;
    }

    // INCR receive: delete property to signal readiness, then loop.
    unsafe {
        (fns.xcb_delete_property)(raw, wid, prop);
        (fns.xcb_flush)(raw);
    }

    let mut acc = Vec::new();
    let total_deadline = Instant::now() + Duration::from_secs(30);

    loop {
        // Wait for PROPERTY_NOTIFY (new value) — poll loop.
        let chunk_deadline = Instant::now() + Duration::from_secs(10);
        let got_notify = 'notify: loop {
            let ev = unsafe { (fns.xcb_poll_for_event)(raw) };
            if !ev.is_null() {
                let rt = unsafe { *(ev as *const u8) } & 0x7f;
                if rt == XCB_PROPERTY_NOTIFY {
                    let pn = unsafe { *(ev as *const PropertyNotifyEvent) };
                    if pn.window == wid && pn.atom == prop && pn.state == XCB_PROPERTY_NEW_VALUE {
                        unsafe { libc::free(ev.cast()) };
                        break 'notify true;
                    }
                }
                unsafe { libc::free(ev.cast()) };
            }
            if Instant::now() >= chunk_deadline || Instant::now() >= total_deadline {
                break 'notify false;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        if !got_notify {
            break;
        }

        // Read + delete chunk.
        let cookie2 = unsafe {
            (fns.xcb_get_property)(
                raw,
                1,
                wid,
                prop,
                XCB_GET_PROPERTY_TYPE_ANY,
                0,
                u32::MAX / 4,
            )
        };
        let r2 = unsafe { (fns.xcb_get_property_reply)(raw, cookie2, std::ptr::null_mut()) };
        if r2.is_null() {
            break;
        }
        let vp2 = unsafe { (fns.xcb_get_property_value)(r2) };
        let vl2 = unsafe { (fns.xcb_get_property_value_length)(r2) } as usize;
        let chunk = if vl2 > 0 && !vp2.is_null() {
            unsafe { std::slice::from_raw_parts(vp2 as *const u8, vl2).to_vec() }
        } else {
            Vec::new()
        };
        unsafe { libc::free(r2.cast()) };

        if chunk.is_empty() {
            break; // zero-length = end of INCR
        }
        acc.extend_from_slice(&chunk);

        if Instant::now() >= total_deadline {
            break;
        }
    }

    acc
}

/// SAVE_TARGETS round-trip: spawn a MockManager, set clipboard text, verify
/// the manager received a SAVE_TARGETS request and copied the payload.
#[test]
fn save_targets_invokes_manager() {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(thread) = get_thread() else { return };

    let Some(mgr) = MockManager::spawn() else {
        eprintln!("SKIP save_targets_invokes_manager: MockManager spawn failed");
        return;
    };

    // Give the manager time to claim ownership.
    std::thread::sleep(Duration::from_millis(100));

    let text = b"save-targets-test-payload";
    set_clipboard(thread, Selection::Clipboard, &MimeType::Text, text).expect("set failed");

    // Wait up to 3 s for the manager to process the SAVE_TARGETS request.
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if mgr.saw_save_targets.load(Ordering::SeqCst) {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }

    assert!(
        mgr.saw_save_targets.load(Ordering::SeqCst),
        "MockManager never saw SAVE_TARGETS request"
    );

    // Wait briefly for the manager to finish copying the payload.
    std::thread::sleep(Duration::from_millis(500));

    let payloads = mgr.received_payloads.lock().unwrap();
    let utf8_atom = thread.atoms.utf8_string;
    assert!(
        payloads.contains_key(&utf8_atom),
        "MockManager did not receive UTF8_STRING payload; keys: {:?}",
        payloads.keys().collect::<Vec<_>>()
    );
    let received = payloads.get(&utf8_atom).unwrap();
    assert_eq!(received, text, "MockManager received wrong payload bytes");
    drop(payloads);

    mgr.stop_and_join();
}

/// When no clipboard manager owns CLIPBOARD_MANAGER, auto-SAVE_TARGETS
/// should be a silent no-op (no hang, no error).
#[test]
fn save_targets_no_manager() {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(thread) = get_thread() else { return };

    // Ensure no manager is present (the singleton X11Thread doesn't own
    // CLIPBOARD_MANAGER; unless a previous test left a MockManager alive,
    // there is no owner).  We cannot forcibly remove an owner here, but
    // the test suite serializes via TEST_LOCK and MockManager::stop_and_join
    // drops its connection, so no owner should be present at this point.

    // This should complete quickly (the owner check returns XCB_NONE and
    // skips immediately) rather than hanging on a SELECTION_NOTIFY.
    let before = Instant::now();
    set_clipboard(
        thread,
        Selection::Clipboard,
        &MimeType::Text,
        b"no-manager-test",
    )
    .expect("set should succeed even with no manager");
    let elapsed = before.elapsed();

    // If we hung waiting for a phantom manager, elapsed would be ~5 s.
    // In the no-manager case the SAVE_TARGETS skip path is instant (<100 ms).
    assert!(
        elapsed < Duration::from_secs(2),
        "set took too long ({elapsed:?}); possible hang in SAVE_TARGETS"
    );
}

// -----------------------------------------------------------------------
// 7a tests — Custom mime round-trips
// -----------------------------------------------------------------------

/// Set with a Custom mime, paste with xclip using the same type.
#[test]
fn x11_custom_mime_set_round_trip() {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(thread) = get_thread() else { return };

    let mime = MimeType::Custom("application/x-hjkl-test".into());
    let data = b"custom-mime-payload-7a";
    set_clipboard(thread, Selection::Clipboard, &mime, data).expect("set custom mime failed");

    std::thread::sleep(Duration::from_millis(150));

    // xclip can read back with an explicit type flag.
    let Some(out) = xclip_typed("clipboard", "application/x-hjkl-test") else {
        eprintln!("SKIP x11_custom_mime_set_round_trip: xclip not available");
        return;
    };
    assert_eq!(out, data, "custom mime xclip read mismatch");
}

/// Write via xclip with a custom type, read back via our get path.
#[test]
fn x11_custom_mime_get_round_trip() {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(thread) = get_thread() else { return };

    // Use the self-loop path: set custom, then get custom.
    let mime = MimeType::Custom("application/x-hjkl-get-test".into());
    let data = b"get-custom-payload-7a";
    set_clipboard(thread, Selection::Clipboard, &mime, data).expect("set custom mime failed");

    std::thread::sleep(Duration::from_millis(50));

    let received =
        get_clipboard(thread, Selection::Clipboard, &mime).expect("get custom mime failed");
    assert_eq!(received, data, "custom mime self-loop mismatch");
}

// -----------------------------------------------------------------------
// 7a tests — error type preserved across calls
// -----------------------------------------------------------------------

/// Verify that the typed error variant (LibNotFound or NoDisplay) is
/// preserved across repeated calls to x11_thread() when no display is
/// available.  We can only test this indirectly: call x11_thread() twice
/// and assert both results are the same variant.
#[test]
fn error_type_preserved_across_calls() {
    // This test deliberately does NOT acquire TEST_LOCK or require xvfb:
    // whether or not X11_THREAD is already initialised, and whether that
    // succeeded, both calls must return the same result.
    let r1 = x11_thread();
    let r2 = x11_thread();
    match (r1, r2) {
        (Ok(_), Ok(_)) => {}
        (Err(ClipboardError::LibNotFound), Err(ClipboardError::LibNotFound)) => {}
        (Err(ClipboardError::NoDisplay), Err(ClipboardError::NoDisplay)) => {}
        (Err(ClipboardError::Io(_)), Err(ClipboardError::Io(_))) => {}
        (a, b) => panic!(
            "error variant changed between calls: first={a:?} second={b:?}",
            a = a.err().map(|e| e.to_string()),
            b = b.err().map(|e| e.to_string()),
        ),
    }
}
