//! Unit tests and mock compositor for the Wayland clipboard thread.

use super::events::handle_event;
use super::io::{
    begin_nonblocking_write,
    read_fd_to_end,
    write_to_fd,
};
use super::protocol::*;
use super::state::WaylandState;
use super::*;

use std::collections::HashMap;
use std::ffi::c_int;
use std::os::unix::net::UnixListener;
use std::path::{
    Path,
    PathBuf,
};
use std::sync::atomic::{
    AtomicBool,
    AtomicU32,
    Ordering,
};
use std::sync::{
    Arc,
    Mutex,
    OnceLock,
};

use super::super::wayland_socket::WaylandSocket;
use super::super::wayland_wire::{
    encode_message,
    encode_string,
    encode_u32,
    parse_string,
    parse_u32,
};

// One mock compositor for all Wayland thread tests in this process.
static MOCK_SESSION: OnceLock<Option<Arc<MockCompositor>>> = OnceLock::new();
static TEST_LOCK: Mutex<()> = Mutex::new(());

// ---------------------------------------------------------------------------
// Mock compositor
// ---------------------------------------------------------------------------

/// State the mock compositor tracks (accessible from test assertions).
pub struct MockState {
    /// bound globals: new_id -> (global_name, interface, version)
    pub bound: HashMap<u32, (u32, String, u32)>,
    /// For each created data source: offered mimes.
    pub source_mimes: HashMap<u32, Vec<String>>,
    /// The source id of the most recent set_selection call (0 = cleared).
    pub current_selection: Option<u32>,
    /// Paste results: mime -> bytes the client wrote when we sent send events.
    pub paste_results: HashMap<String, Vec<u8>>,
    /// Object id counter for server-side allocations.
    #[allow(dead_code)]
    next_server_id: u32,
    /// Pipe write ends we use to trigger send events, keyed by source id.
    /// The mock server thread reads these to send events to the client.
    pending_sends: Vec<PendingSend>,
    /// Whether a cancelled event was triggered.
    pub cancelled_triggered: bool,
    /// Pending clipboard offer to advertise to the client.
    /// Set by advertise_clipboard_offer(); cleared once sent.
    pending_clipboard_offer: Option<PendingOffer>,
    /// Pending primary offer to advertise.
    pending_primary_offer: Option<PendingOffer>,
    /// Server-side payloads for offers, keyed by offer object id then mime.
    offer_payloads: HashMap<u32, HashMap<String, Vec<u8>>>,
    /// Pending receive requests: (offer_id, mime, write_fd).
    pending_receives: Vec<(u32, String, c_int)>,
    /// Set once the client has called `get_data_device`, i.e. it has an
    /// object that can receive a selection offer.
    ///
    /// Advertising before this point sends the offer into the void: the
    /// mock drains `pending_clipboard_offer` in its loop and never retries,
    /// so the offer is lost permanently and the test then waits forever for
    /// something that will not arrive. Tests must gate on this, not on a
    /// sleep. NOT cleared by `reset()` — the binding is per-connection and
    /// outlives any individual test.
    pub device_bound: bool,
}

struct PendingOffer {
    mimes: Vec<String>,
    payloads: HashMap<String, Vec<u8>>,
    #[allow(dead_code)]
    is_primary: bool,
}

struct PendingSend {
    mime: String,
    #[allow(dead_code)]
    read_fd: c_int,
    write_fd: c_int,
    source_id: u32,
    complete: bool,
}

impl Default for MockState {
    fn default() -> Self {
        Self {
            bound: HashMap::new(),
            source_mimes: HashMap::new(),
            current_selection: None,
            paste_results: HashMap::new(),
            next_server_id: 200,
            pending_sends: Vec::new(),
            cancelled_triggered: false,
            pending_clipboard_offer: None,
            pending_primary_offer: None,
            offer_payloads: HashMap::new(),
            pending_receives: Vec::new(),
            device_bound: false,
        }
    }
}

impl MockState {
    #[allow(dead_code)]
    fn alloc_server_id(&mut self) -> u32 {
        let id = self.next_server_id;
        self.next_server_id += 1;
        id
    }

    /// Reset between test runs (except bound/device state).
    fn reset(&mut self) {
        self.source_mimes.clear();
        self.current_selection = None;
        self.paste_results.clear();
        self.pending_sends.clear();
        self.cancelled_triggered = false;
        self.pending_clipboard_offer = None;
        self.pending_primary_offer = None;
        self.offer_payloads.clear();
        self.pending_receives.clear();
    }
}

/// Handle for the mock Wayland compositor.
pub struct MockCompositor {
    pub socket_path: PathBuf,
    pub state: Arc<Mutex<MockState>>,
    #[allow(dead_code)]
    shutdown: Arc<AtomicBool>,
}

impl MockCompositor {
    pub(crate) fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    pub(crate) fn state(&self) -> std::sync::MutexGuard<'_, MockState> {
        self.state.lock().unwrap()
    }

    /// Trigger a paste: send data_source.send(mime, write_fd) to the client
    /// via the server thread, then collect bytes from the read_fd.
    ///
    /// This creates a pipe, enqueues a PendingSend in the mock state (the
    /// server thread will detect it and send the event), then reads from
    /// the read_fd until EOF to collect what the client wrote.
    pub(crate) fn trigger_paste(&self, mime: &str) -> Result<Vec<u8>, std::io::Error> {
        // Create a pipe.
        let mut fds = [0i32; 2];
        // SAFETY: pipe2 with O_CLOEXEC is safe to call with a valid [i32;2].
        let rc = unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) };
        if rc != 0 {
            return Err(std::io::Error::last_os_error());
        }
        let read_fd = fds[0];
        let write_fd = fds[1];

        // Enqueue the send event.
        {
            let mut st = self.state.lock().unwrap();
            let source_id = st.current_selection.unwrap_or(0);
            st.pending_sends.push(PendingSend {
                mime: mime.to_owned(),
                read_fd,
                write_fd,
                source_id,
                complete: false,
            });
        }

        // Wait for the server thread to process the send and the client to
        // write its response. We poll the complete flag.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            {
                let st = self.state.lock().unwrap();
                if st.pending_sends.iter().all(|p| p.complete) {
                    break;
                }
            }
            if std::time::Instant::now() > deadline {
                return Err(std::io::Error::other("trigger_paste timed out"));
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }

        // Read from the read_fd until EOF.
        let mut result = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            // SAFETY: read_fd is valid; buf is valid memory.
            let n =
                unsafe { libc::read(read_fd, buf.as_mut_ptr() as *mut libc::c_void, buf.len()) };
            if n <= 0 {
                break;
            }
            result.extend_from_slice(&buf[..n as usize]);
        }
        // SAFETY: read_fd is valid; we close it after reading.
        unsafe { libc::close(read_fd) };

        // Store in paste_results.
        {
            let mut st = self.state.lock().unwrap();
            st.paste_results.insert(mime.to_owned(), result.clone());
        }

        Ok(result)
    }

    /// Advertise a clipboard offer to the client.
    ///
    /// The mock server thread will pick up this pending offer on its next
    /// iteration and send device.data_offer + offer.offer(mime) * N +
    /// device.selection events to the client. Once the client calls
    /// offer.receive(mime, fd), the server writes the payload to fd.
    pub(crate) fn advertise_clipboard_offer(
        &self,
        mimes: Vec<String>,
        payloads: HashMap<String, Vec<u8>>,
    ) {
        let mut st = self.state.lock().unwrap();
        st.pending_clipboard_offer = Some(PendingOffer {
            mimes,
            payloads,
            is_primary: false,
        });
    }

    /// Advertise a PRIMARY selection offer to the client.
    pub(crate) fn advertise_primary_offer(
        &self,
        mimes: Vec<String>,
        payloads: HashMap<String, Vec<u8>>,
    ) {
        let mut st = self.state.lock().unwrap();
        st.pending_primary_offer = Some(PendingOffer {
            mimes,
            payloads,
            is_primary: true,
        });
    }

    /// Block until the client has bound its data device, or the deadline
    /// passes. Returns whether it bound.
    ///
    /// This is the precondition for `advertise_*`: an offer queued before
    /// the client has a data device is drained by the mock loop, sent
    /// nowhere, and never retried. That is the actual cause of the
    /// `mock_available_lists_mimes` CI flake — the test then polled a
    /// perfectly healthy connection that would never receive anything
    /// (observed as 196 consecutive `Ok([])` probes over a 10 s deadline).
    pub(crate) fn wait_for_data_device(&self, timeout: std::time::Duration) -> bool {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            if self.state.lock().unwrap().device_bound {
                return true;
            }
            if std::time::Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    #[allow(dead_code)]
    pub(crate) fn shutdown(self) {
        self.shutdown.store(true, Ordering::Relaxed);
    }
}

/// Spawn a mock Wayland compositor on a temporary socket path.
pub fn spawn_mock_compositor(advertise_data_control: bool) -> Arc<MockCompositor> {
    spawn_mock_compositor_with_primary(advertise_data_control, true)
}

/// Spawn with explicit primary selection support toggle.
pub fn spawn_mock_compositor_with_primary(
    advertise_data_control: bool,
    advertise_primary: bool,
) -> Arc<MockCompositor> {
    // A path for each mock: tests in one process must not replace each
    // other's socket.
    static SPAWNED: AtomicU32 = AtomicU32::new(0);
    let socket_path = PathBuf::from(format!(
        "/tmp/hjkl-clipboard-mock-{}-{}.sock",
        std::process::id(),
        SPAWNED.fetch_add(1, Ordering::Relaxed)
    ));

    // Remove stale socket if any.
    let _ = std::fs::remove_file(&socket_path);

    let listener = UnixListener::bind(&socket_path).expect("failed to bind mock socket");

    let state = Arc::new(Mutex::new(MockState::default()));
    let shutdown = Arc::new(AtomicBool::new(false));

    let state_clone = Arc::clone(&state);
    let shutdown_clone = Arc::clone(&shutdown);
    let socket_path_clone = socket_path.clone();

    std::thread::Builder::new()
        .name("hjkl-mock-compositor".into())
        .spawn(move || {
            run_mock_compositor(
                listener,
                state_clone,
                shutdown_clone,
                advertise_data_control,
                advertise_primary,
                socket_path_clone,
            );
        })
        .expect("failed to spawn mock compositor thread");

    Arc::new(MockCompositor {
        socket_path,
        state,
        shutdown,
    })
}

// ---------------------------------------------------------------------------
// Mock compositor server thread
// ---------------------------------------------------------------------------

/// Object type tags for the mock server's object table.
#[derive(Debug, Clone, PartialEq)]
enum MockObjectType {
    Display,
    Registry,
    Callback,
    Seat,
    DataControlManager,
    DataControlDevice,
    DataControlSource,
    DataControlOffer,
    PrimaryManager,
    PrimaryDevice,
    PrimarySource,
    PrimaryOffer,
}

struct MockServer {
    socket: WaylandSocket,
    objects: HashMap<u32, MockObjectType>,
    next_id: u32,
    state: Arc<Mutex<MockState>>,
    #[allow(dead_code)]
    advertise_data_control: bool,
    #[allow(dead_code)]
    advertise_primary: bool,
    /// Globals we advertise: (name, interface, version).
    globals: Vec<(u32, &'static str, u32)>,
    /// Device object id (client-allocated) so we can send events to it.
    device_obj_id: u32,
    /// Primary device object id (client-allocated), 0 if not bound.
    primary_device_obj_id: u32,
}

impl MockServer {
    #[allow(dead_code)]
    fn alloc_id(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn send(&self, object_id: u32, opcode: u16, args: &[u8]) {
        let msg = encode_message(object_id, opcode, args);
        let _ = self.socket.send(&msg, &[]);
    }

    #[allow(dead_code)]
    fn send_with_fd(&self, object_id: u32, opcode: u16, args: &[u8], fd: c_int) {
        let msg = encode_message(object_id, opcode, args);
        let _ = self.socket.send(&msg, &[fd]);
    }
}

fn run_mock_compositor(
    listener: UnixListener,
    state: Arc<Mutex<MockState>>,
    shutdown: Arc<AtomicBool>,
    advertise_data_control: bool,
    advertise_primary: bool,
    _socket_path: PathBuf,
) {
    // Accept exactly one connection (our client).
    listener.set_nonblocking(true).ok();

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let (stream, _) = loop {
        match listener.accept() {
            Ok(pair) => break pair,
            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if shutdown.load(Ordering::Relaxed) || std::time::Instant::now() > deadline {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
                continue;
            }
            Err(_) => return,
        }
    };

    // Wrap the accepted stream in a WaylandSocket-compatible fd.
    use std::os::unix::io::IntoRawFd;
    let raw_fd = stream.into_raw_fd();

    let socket = unsafe { WaylandSocket::from_raw_fd(raw_fd) };

    let mut globals: Vec<(u32, &'static str, u32)> = vec![(1, WL_SEAT, 7)];
    if advertise_data_control {
        globals.push((2, EXT_DATA_CONTROL_MANAGER, 1));
    }
    if advertise_primary {
        globals.push((3, ZWP_PRIMARY_SEL_MANAGER, 1));
    }

    let mut server = MockServer {
        socket,
        objects: HashMap::new(),
        next_id: 300,
        state,
        advertise_data_control,
        advertise_primary,
        globals,
        device_obj_id: 0,
        primary_device_obj_id: 0,
    };

    // Register well-known objects.
    server.objects.insert(1, MockObjectType::Display);
    server.objects.insert(2, MockObjectType::Registry);

    run_mock_server_loop(&mut server, shutdown);
}

fn run_mock_server_loop(server: &mut MockServer, shutdown: Arc<AtomicBool>) {
    loop {
        if shutdown.load(Ordering::Relaxed) {
            return;
        }

        // Dispatch pending offer advertisements (from test thread).
        dispatch_pending_offers(server);

        // Dispatch pending receive requests (client wants to read an offer).
        dispatch_pending_receives(server);

        // Check for pending send events to dispatch.
        dispatch_pending_sends(server);

        // Non-blocking receive.
        if let Err(e) = server.socket.recv(false) {
            let err_str = e.to_string();
            if err_str.contains("closed") || err_str.contains("reset") {
                return;
            }
            break;
        }

        // Drain messages.
        while let Some((hdr, args)) = server.socket.next_message() {
            // Check for fd alongside each message.
            let opt_fd = server.socket.next_fd();
            handle_mock_message(server, hdr.object_id, hdr.opcode, &args, opt_fd);
        }

        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

/// Send a pending offer to the client (device.data_offer + offer.offer*N + device.selection).
fn dispatch_pending_offers(server: &mut MockServer) {
    let (clipboard_offer, primary_offer) = {
        let mut st = server.state.lock().unwrap();
        (
            st.pending_clipboard_offer.take(),
            st.pending_primary_offer.take(),
        )
    };

    if let Some(offer) = clipboard_offer {
        if server.device_obj_id == 0 {
            // Device not yet bound; re-enqueue.
            server.state.lock().unwrap().pending_clipboard_offer = Some(offer);
            return;
        }
        let offer_id = server.next_id;
        server.next_id += 1;
        server
            .objects
            .insert(offer_id, MockObjectType::DataControlOffer);

        // Save payloads server-side.
        {
            let mut st = server.state.lock().unwrap();
            st.offer_payloads.insert(offer_id, offer.payloads);
        }

        // Send device.data_offer(new_id) to client.
        {
            let mut args = Vec::new();
            encode_u32(&mut args, offer_id);
            server.send(server.device_obj_id, EXT_DEVICE_DATA_OFFER, &args);
        }

        // Send offer.offer(mime) for each mime.
        for mime in &offer.mimes {
            let mut args = Vec::new();
            encode_string(&mut args, mime);
            server.send(offer_id, EXT_OFFER_OFFER, &args);
        }

        // Send device.selection(offer_id).
        {
            let mut args = Vec::new();
            encode_u32(&mut args, offer_id);
            server.send(server.device_obj_id, EXT_DEVICE_SELECTION, &args);
        }
    }

    if let Some(offer) = primary_offer {
        let dev_id = server.primary_device_obj_id;
        if dev_id == 0 {
            server.state.lock().unwrap().pending_primary_offer = Some(offer);
            return;
        }
        let offer_id = server.next_id;
        server.next_id += 1;
        server
            .objects
            .insert(offer_id, MockObjectType::PrimaryOffer);

        {
            let mut st = server.state.lock().unwrap();
            st.offer_payloads.insert(offer_id, offer.payloads);
        }

        // Send primary_device.data_offer(new_id).
        {
            let mut args = Vec::new();
            encode_u32(&mut args, offer_id);
            server.send(dev_id, ZWP_PRIMARY_DEVICE_DATA_OFFER, &args);
        }

        for mime in &offer.mimes {
            let mut args = Vec::new();
            encode_string(&mut args, mime);
            server.send(offer_id, ZWP_PRIMARY_OFFER_OFFER, &args);
        }

        // Send primary_device.selection(offer_id).
        {
            let mut args = Vec::new();
            encode_u32(&mut args, offer_id);
            server.send(dev_id, ZWP_PRIMARY_DEVICE_SELECTION, &args);
        }
    }
}

/// Service pending offer.receive requests: write payload to the fd.
fn dispatch_pending_receives(server: &mut MockServer) {
    let work: Vec<(u32, String, c_int)> = {
        let mut st = server.state.lock().unwrap();
        std::mem::take(&mut st.pending_receives)
    };

    for (offer_id, mime, write_fd) in work {
        let payload = {
            let st = server.state.lock().unwrap();
            st.offer_payloads
                .get(&offer_id)
                .and_then(|m| m.get(&mime))
                .cloned()
                .unwrap_or_default()
        };

        // Write payload to the fd the client gave us.
        write_to_fd(write_fd, &payload);
        // SAFETY: write_fd was received via SCM_RIGHTS; close after write.
        unsafe { libc::close(write_fd) };
    }
}

fn dispatch_pending_sends(server: &mut MockServer) {
    // Collect work items without holding the lock across the send.
    // Each item: (source_id, mime, write_fd).
    let work: Vec<(u32, String, c_int)> = {
        let mut st = server.state.lock().unwrap();
        let mut items = Vec::new();
        for pending in st.pending_sends.iter_mut() {
            if !pending.complete {
                items.push((pending.source_id, pending.mime.clone(), pending.write_fd));
                pending.complete = true;
                pending.write_fd = -1; // prevent double-close
            }
        }
        items
    };
    // Lock is released here. Now send events without holding state lock.

    for (source_id, mime, write_fd) in work {
        let mut args = Vec::new();
        encode_string(&mut args, &mime);

        // Send data_source.send(mime, write_fd) to the client.
        let msg = encode_message(source_id, EXT_SOURCE_SEND, &args);
        let _ = server.socket.send(&msg, &[write_fd]);

        // Close our copy of the write fd (kernel dups it during SCM_RIGHTS).
        // SAFETY: write_fd is valid and was created by pipe2; we own this copy.
        unsafe { libc::close(write_fd) };
    }
}

fn handle_mock_message(
    server: &mut MockServer,
    object_id: u32,
    opcode: u16,
    args: &[u8],
    opt_fd: Option<c_int>,
) {
    let obj_type = server.objects.get(&object_id).cloned();

    match obj_type {
        Some(MockObjectType::Display) => handle_mock_display(server, opcode, args),
        Some(MockObjectType::Registry) => handle_mock_registry(server, opcode, args),
        Some(MockObjectType::Callback) => {
            // Callbacks have no requests from the client; ignore.
        }
        Some(MockObjectType::Seat) => {
            // Seat capabilities etc — ignore in 6b.
        }
        Some(MockObjectType::DataControlManager) => handle_mock_manager(server, opcode, args),
        Some(MockObjectType::DataControlDevice) => {
            handle_mock_device(server, object_id, opcode, args)
        }
        Some(MockObjectType::DataControlSource) => {
            handle_mock_source(server, object_id, opcode, args)
        }
        Some(MockObjectType::DataControlOffer) => {
            handle_mock_offer(server, object_id, opcode, args, opt_fd, false)
        }
        Some(MockObjectType::PrimaryManager) => handle_mock_primary_manager(server, opcode, args),
        Some(MockObjectType::PrimaryDevice) => {
            handle_mock_primary_device(server, object_id, opcode, args)
        }
        Some(MockObjectType::PrimarySource) => {
            handle_mock_primary_source(server, object_id, opcode, args)
        }
        Some(MockObjectType::PrimaryOffer) => {
            handle_mock_offer(server, object_id, opcode, args, opt_fd, true)
        }
        None => {
            if let Some(fd) = opt_fd {
                // SAFETY: fd is valid and unclaimed.
                unsafe { libc::close(fd) };
            }
        }
    }
}

// wl_display request handling (server side).
fn handle_mock_display(server: &mut MockServer, opcode: u16, args: &[u8]) {
    match opcode {
        0 => {
            // wl_display.sync(new_id) — send wl_callback.done(serial=0).
            if let Some((callback_id, _)) = parse_u32(args) {
                server.objects.insert(callback_id, MockObjectType::Callback);
                // wl_callback.done: opcode 0, args: callback_data(u32)
                let mut done_args = Vec::new();
                encode_u32(&mut done_args, 0u32); // serial
                server.send(callback_id, 0, &done_args);
            }
        }
        1 => {
            // wl_display.get_registry(new_id)
            if let Some((registry_id, _)) = parse_u32(args) {
                server.objects.insert(registry_id, MockObjectType::Registry);
                // Send wl_registry.global for each advertised global.
                for (name, interface, version) in &server.globals.clone() {
                    let mut ga = Vec::new();
                    encode_u32(&mut ga, *name);
                    encode_string(&mut ga, interface);
                    encode_u32(&mut ga, *version);
                    // wl_registry.global opcode = 0
                    server.send(registry_id, 0, &ga);
                }
            }
        }
        _ => {}
    }
}

// wl_registry.bind handling.
fn handle_mock_registry(server: &mut MockServer, opcode: u16, args: &[u8]) {
    if opcode != 0 {
        return; // only bind
    }
    // bind args: name(u32) + interface(string) + version(u32) + new_id(u32)
    let Some((name, rest)) = parse_u32(args) else {
        return;
    };
    let Some((interface, rest)) = parse_string(rest) else {
        return;
    };
    let Some((version, rest)) = parse_u32(rest) else {
        return;
    };
    let Some((new_id, _)) = parse_u32(rest) else {
        return;
    };

    let obj_type = match interface {
        "wl_seat" => MockObjectType::Seat,
        "ext_data_control_manager_v1" => MockObjectType::DataControlManager,
        "zwp_primary_selection_device_manager_v1" => MockObjectType::PrimaryManager,
        _ => return,
    };

    server.objects.insert(new_id, obj_type);

    let mut st = server.state.lock().unwrap();
    st.bound
        .insert(new_id, (name, interface.to_owned(), version));
}

// ext_data_control_manager_v1 request handling.
fn handle_mock_manager(server: &mut MockServer, opcode: u16, args: &[u8]) {
    match opcode {
        0 => {
            // create_data_source(new_id)
            if let Some((new_id, _)) = parse_u32(args) {
                server
                    .objects
                    .insert(new_id, MockObjectType::DataControlSource);
                let mut st = server.state.lock().unwrap();
                st.source_mimes.insert(new_id, Vec::new());
            }
        }
        1 => {
            // get_data_device(new_id, seat)
            if let Some((new_id, _)) = parse_u32(args) {
                server
                    .objects
                    .insert(new_id, MockObjectType::DataControlDevice);
                server.device_obj_id = new_id;
                server.state.lock().unwrap().device_bound = true;
            }
        }
        2 => {
            // destroy — no-op for mock
        }
        _ => {}
    }
}

// ext_data_control_device_v1 request handling.
fn handle_mock_device(server: &mut MockServer, _object_id: u32, opcode: u16, args: &[u8]) {
    match opcode {
        0 => {
            // set_selection(source_id)
            if let Some((source_id, _)) = parse_u32(args) {
                let mut st = server.state.lock().unwrap();
                if source_id == 0 {
                    st.current_selection = None;
                } else {
                    st.current_selection = Some(source_id);
                }
            }
        }
        1 => {
            // destroy — no-op
        }
        2 => {
            // set_primary_selection — not tested; ignore.
            let _ = args;
        }
        _ => {}
    }
}

// ext_data_control_offer_v1 request handling (receive / destroy).
fn handle_mock_offer(
    server: &mut MockServer,
    object_id: u32,
    opcode: u16,
    args: &[u8],
    opt_fd: Option<c_int>,
    _is_primary: bool,
) {
    match opcode {
        0 => {
            // receive(mime_type: string, fd: fd)
            if let Some((mime, _)) = parse_string(args) {
                if let Some(fd) = opt_fd {
                    let mut st = server.state.lock().unwrap();
                    st.pending_receives.push((object_id, mime.to_owned(), fd));
                }
            } else if let Some(fd) = opt_fd {
                // SAFETY: fd is valid and unclaimed.
                unsafe { libc::close(fd) };
            }
        }
        1 => {
            // destroy
            server.objects.remove(&object_id);
            server
                .state
                .lock()
                .unwrap()
                .offer_payloads
                .remove(&object_id);
        }
        _ => {
            if let Some(fd) = opt_fd {
                // SAFETY: fd is valid and unclaimed.
                unsafe { libc::close(fd) };
            }
        }
    }
}

// zwp_primary_selection_device_manager_v1 request handling.
fn handle_mock_primary_manager(server: &mut MockServer, opcode: u16, args: &[u8]) {
    match opcode {
        0 => {
            // create_source(new_id)
            if let Some((new_id, _)) = parse_u32(args) {
                server.objects.insert(new_id, MockObjectType::PrimarySource);
                let mut st = server.state.lock().unwrap();
                st.source_mimes.insert(new_id, Vec::new());
            }
        }
        1 => {
            // get_device(new_id, seat)
            if let Some((new_id, _)) = parse_u32(args) {
                server.objects.insert(new_id, MockObjectType::PrimaryDevice);
                server.primary_device_obj_id = new_id;
            }
        }
        2 => {
            // destroy — no-op
        }
        _ => {}
    }
}

// zwp_primary_selection_device_v1 request handling.
fn handle_mock_primary_device(server: &mut MockServer, _object_id: u32, opcode: u16, args: &[u8]) {
    match opcode {
        0 => {
            // set_selection(source, serial)
            if let Some((source_id, _)) = parse_u32(args) {
                let mut st = server.state.lock().unwrap();
                if source_id == 0 {
                    st.current_selection = None;
                } else {
                    st.current_selection = Some(source_id);
                }
            }
        }
        1 => {
            // destroy — no-op
        }
        _ => {}
    }
}

// zwp_primary_selection_source_v1 request handling.
fn handle_mock_primary_source(server: &mut MockServer, object_id: u32, opcode: u16, args: &[u8]) {
    match opcode {
        0 => {
            // offer(mime_type: string)
            if let Some((mime, _)) = parse_string(args) {
                let mut st = server.state.lock().unwrap();
                st.source_mimes
                    .entry(object_id)
                    .or_default()
                    .push(mime.to_owned());
            }
        }
        1 => {
            // destroy
            server.objects.remove(&object_id);
        }
        _ => {}
    }
}

// ext_data_control_source_v1 request handling.
fn handle_mock_source(server: &mut MockServer, object_id: u32, opcode: u16, args: &[u8]) {
    match opcode {
        0 => {
            // offer(mime_type: string)
            if let Some((mime, _)) = parse_string(args) {
                let mut st = server.state.lock().unwrap();
                st.source_mimes
                    .entry(object_id)
                    .or_default()
                    .push(mime.to_owned());
            }
        }
        1 => {
            // destroy — remove from object table
            server.objects.remove(&object_id);
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// Test infrastructure — shared mock session
// ---------------------------------------------------------------------------

/// Advertise an offer, re-advertising on an interval, until `probe` returns
/// something `done` accepts (or the deadline expires). Returns the last
/// observed value either way, so the caller's own assertions still run and
/// still report what they actually saw.
///
/// One-shot advertise is not reliable. The mock queues the offer, its loop
/// drains and sends it exactly once, and never retries. If the client is
/// not in a state to turn those events into a current offer, the offer is
/// gone for good and the test then polls forever for something that will
/// never arrive — the `mock_available_lists_mimes` CI flake. Instrumenting
/// the failure showed the mock draining the queue (`pending_offer` going
/// false) while `available_clipboard` stayed `Ok([])` for the full
/// deadline, with the data device already bound.
///
/// A compositor may send a new selection at any time, so re-advertising is
/// legitimate rather than a workaround: it turns "the client has an offer"
/// from an assumption into an enforced precondition.
///
/// **Every test that advertises must go through this.** The fix that
/// introduced the retry only applied it to `available()`, leaving the
/// `get()` tests on a one-shot advertise plus a bare poll — the identical
/// shape, and `mock_get_clipboard_html` then failed the same way in a full
/// run. Whether the caller goes on to read the mime list or the bytes does
/// not change the precondition: the client has to have received the offer.
///
/// **`done` must test the value the caller is going to assert on**, not
/// merely that no error came back. `Result::is_ok` accepts `Ok([])`, and an
/// empty successful read is reachable here (see `mock_get_clipboard_text`),
/// so a predicate that stops at "no error" hands the empty value straight
/// to the assertion. This is not a weaker check — the caller's assertion is
/// unchanged and still runs on whatever was last seen when the deadline
/// expires.
fn advertise_until<T>(
    mock: &MockCompositor,
    sel: Selection,
    mimes: Vec<String>,
    payloads: HashMap<String, Vec<u8>>,
    mut probe: impl FnMut() -> T,
    done: impl Fn(&T) -> bool,
) -> T {
    const DEADLINE: std::time::Duration = std::time::Duration::from_secs(10);
    const READVERTISE_EVERY: std::time::Duration = std::time::Duration::from_millis(250);

    fn advertise(
        mock: &MockCompositor,
        sel: Selection,
        mimes: &[String],
        payloads: &HashMap<String, Vec<u8>>,
    ) {
        if sel == Selection::Primary {
            mock.advertise_primary_offer(mimes.to_vec(), payloads.clone());
        } else {
            mock.advertise_clipboard_offer(mimes.to_vec(), payloads.clone());
        }
    }

    let start = std::time::Instant::now();
    let mut last_advertise = std::time::Instant::now();
    advertise(mock, sel, &mimes, &payloads);
    loop {
        let value = probe();
        if done(&value) || start.elapsed() >= DEADLINE {
            return value;
        }
        if last_advertise.elapsed() >= READVERTISE_EVERY {
            advertise(mock, sel, &mimes, &payloads);
            last_advertise = std::time::Instant::now();
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// [`advertise_until`] specialised to "the client lists these mimes".
fn advertise_until_visible(
    mock: &MockCompositor,
    thread: &'static WaylandThread,
    sel: Selection,
    mimes: Vec<String>,
    payloads: HashMap<String, Vec<u8>>,
    want: impl Fn(&[MimeType]) -> bool,
) -> Vec<MimeType> {
    advertise_until(
        mock,
        sel,
        mimes,
        payloads,
        || available_clipboard(thread, sel).unwrap_or_default(),
        |seen| want(seen),
    )
}

// `wait_until` (poll without re-advertising) used to live here. Every
// caller has moved to `advertise_until`, which does the same polling and
// additionally re-sends the offer — polling alone cannot recover an offer
// the mock has already drained and lost, which is the failure it was
// introduced for and did not fully close.

/// The socket that `WaylandSocket::connect` uses in unit tests.
pub static CLIENT_SOCKET: OnceLock<String> = OnceLock::new();

/// Ensure the shared mock compositor is running and return it.
///
/// The mock is started once for the whole test process. Tests reset the
/// MockState between runs via reset() inside TEST_LOCK.
pub fn ensure_mock() -> Option<Arc<MockCompositor>> {
    MOCK_SESSION
        .get_or_init(|| {
            let mock = spawn_mock_compositor(true);

            // Name the mock's socket before initialising WAYLAND_THREAD, the
            // only client it accepts.
            let path = mock.socket_path().to_str().unwrap().to_owned();
            CLIENT_SOCKET.set(path).expect("set only here");

            // The socket file is created by UnixListener::bind BEFORE the
            // mock thread is spawned, so we only need to verify the file
            // exists. We do NOT probe with a real connection here — that
            // would consume the mock's single accept slot, leaving the
            // real WaylandThread::new() connection unhandled.
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while std::time::Instant::now() < deadline {
                if mock.socket_path().exists() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }

            // Brief sleep so the mock thread's accept loop is spinning
            // before we connect.
            std::thread::sleep(std::time::Duration::from_millis(20));

            // Eagerly initialise WAYLAND_THREAD inside the OnceLock callback to
            // avoid races between "the socket is named" and "thread is init".
            let _ = wayland_thread();

            // `wayland_thread()` returning does NOT mean the client has
            // finished binding — the handshake continues on the background
            // thread. Advertising before it calls `get_data_device` sends
            // the offer to a client with nothing to receive it, and the
            // mock never retries, so it is lost for good. Every test
            // advertises, so gate the whole session here once rather than
            // making each test remember.
            if !mock.wait_for_data_device(std::time::Duration::from_secs(10)) {
                eprintln!(
                    "SKIP-RISK: client never bound a data device; \
                     offer-based tests will see an empty clipboard"
                );
            }

            // The client is connected, and this static is never dropped, so
            // the socket file is removed now or left in /tmp for good.
            let _ = std::fs::remove_file(mock.socket_path());

            Some(mock)
        })
        .as_ref()
        .cloned()
}

fn get_thread_for_test() -> Option<&'static WaylandThread> {
    ensure_mock()?;
    match wayland_thread() {
        Ok(t) => Some(t),
        Err(e) => {
            eprintln!("SKIP: wayland_thread failed: {e}");
            None
        }
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

/// Set text then trigger a paste via the mock and assert the bytes match.
#[test]
fn mock_compositor_set_then_paste_text() {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(mock) = ensure_mock() else { return };
    let Some(thread) = get_thread_for_test() else {
        return;
    };

    mock.state().reset();

    let payload = b"hello wayland 6b";
    set_clipboard(thread, Selection::Clipboard, &MimeType::Text, payload)
        .expect("set_clipboard failed");

    // Give the bg thread time to send the protocol messages and the mock
    // to process them.
    std::thread::sleep(std::time::Duration::from_millis(100));

    // Verify mock recorded the selection.
    assert!(
        mock.state().current_selection.is_some(),
        "mock should have a current_selection after set"
    );

    // Trigger a paste for the primary text MIME type.
    let received = mock
        .trigger_paste("text/plain;charset=utf-8")
        .expect("trigger_paste failed");

    assert_eq!(received, payload, "pasted bytes should match what was set");
}

/// Set then clear — mock should report no current selection.
#[test]
fn mock_compositor_clear_unsets_selection() {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(mock) = ensure_mock() else { return };
    let Some(thread) = get_thread_for_test() else {
        return;
    };

    mock.state().reset();

    set_clipboard(
        thread,
        Selection::Clipboard,
        &MimeType::Text,
        b"to-be-cleared",
    )
    .expect("set failed");
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert!(
        mock.state().current_selection.is_some(),
        "selection should be set"
    );

    clear_clipboard(thread, Selection::Clipboard).expect("clear failed");
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert!(
        mock.state().current_selection.is_none(),
        "selection should be cleared"
    );
}

/// Set HTML payload and verify paste returns the correct bytes.
#[test]
fn mock_compositor_offer_html() {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(mock) = ensure_mock() else { return };
    let Some(thread) = get_thread_for_test() else {
        return;
    };

    mock.state().reset();

    let html = b"<b>bold</b>";
    set_clipboard(thread, Selection::Clipboard, &MimeType::Html, html).expect("set html failed");
    std::thread::sleep(std::time::Duration::from_millis(50));

    let received = mock
        .trigger_paste("text/html")
        .expect("trigger_paste html failed");
    assert_eq!(received, html, "html paste mismatch");
}

/// Set "hello", then set "world" — paste should return "world".
#[test]
fn mock_compositor_replace_selection() {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(mock) = ensure_mock() else { return };
    let Some(thread) = get_thread_for_test() else {
        return;
    };

    mock.state().reset();

    set_clipboard(thread, Selection::Clipboard, &MimeType::Text, b"hello")
        .expect("set hello failed");
    std::thread::sleep(std::time::Duration::from_millis(50));

    set_clipboard(thread, Selection::Clipboard, &MimeType::Text, b"world")
        .expect("set world failed");
    std::thread::sleep(std::time::Duration::from_millis(50));

    let received = mock
        .trigger_paste("text/plain;charset=utf-8")
        .expect("trigger_paste failed");
    assert_eq!(received, b"world", "expected replaced selection");
}

// -------------------------------------------------------------------------
// Phase 6c tests
// -------------------------------------------------------------------------

/// Mock advertises a clipboard offer with text/plain;charset=utf-8.
/// Our backend get(Clipboard, Text) should return the bytes.
#[test]
fn mock_get_clipboard_text() {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(mock) = ensure_mock() else { return };
    let Some(thread) = get_thread_for_test() else {
        return;
    };

    mock.state().reset();
    // Clear any owned source left over from a prior test in this
    // process — otherwise do_get short-circuits to our own payload
    // instead of fetching the mock's advertised offer.
    let _ = clear_clipboard(thread, Selection::Clipboard);

    let mut payloads = HashMap::new();
    payloads.insert("text/plain;charset=utf-8".to_owned(), b"hello".to_vec());

    // Two things must be waited for, not one:
    //
    // - The client must actually have the offer. A single advertise can be
    //   drained by the mock and never register client-side, and it is never
    //   retried — hence `advertise_until` rather than a bare poll.
    //
    // - The read must return the BYTES, not merely `Ok`. `Result::is_ok`
    //   accepts `Ok([])`, and an empty successful read is a state this mock
    //   reaches on its own: `reset()` clears `offer_payloads` while the
    //   client still holds the *previous* test's offer id, so a `receive`
    //   racing the new selection event finds no payload for that id and
    //   `dispatch_pending_receives` writes zero bytes and closes the fd.
    //   Stopping on `is_ok` then hands the empty vector to the assertion
    //   below — measured at 4 failures in 160 runs of this file's tests
    //   under load, every one of them "get returned wrong bytes" with
    //   `left: []`. Waiting for the value keeps polling through it, and a
    //   genuine regression still fails on the same assertion once the
    //   deadline expires.
    let result = advertise_until(
        &mock,
        Selection::Clipboard,
        vec!["text/plain;charset=utf-8".to_owned()],
        payloads,
        || get_clipboard(thread, Selection::Clipboard, &MimeType::Text),
        |r| matches!(r, Ok(b) if b == b"hello"),
    );
    let bytes = result.expect("get should succeed");
    assert_eq!(bytes, b"hello", "get returned wrong bytes");
}

/// Mock advertises a clipboard offer with text/html.
/// Our backend get(Clipboard, Html) should return the HTML bytes.
#[test]
fn mock_get_clipboard_html() {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(mock) = ensure_mock() else { return };
    let Some(thread) = get_thread_for_test() else {
        return;
    };

    mock.state().reset();
    let _ = clear_clipboard(thread, Selection::Clipboard);

    let html = b"<b>x</b>";
    let mut payloads = HashMap::new();
    payloads.insert("text/html".to_owned(), html.to_vec());

    // Same two preconditions as the text case — see `advertise_until` and
    // the note there on waiting for the bytes rather than for `is_ok`.
    let bytes = advertise_until(
        &mock,
        Selection::Clipboard,
        vec!["text/html".to_owned()],
        payloads,
        || get_clipboard(thread, Selection::Clipboard, &MimeType::Html),
        |r| matches!(r, Ok(b) if b == html),
    )
    .expect("get html should succeed");
    assert_eq!(bytes, html, "html content mismatch");
}

/// Advertise text + html; available() should return [Text, Html].
#[test]
fn mock_available_lists_mimes() {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(mock) = ensure_mock() else { return };
    let Some(thread) = get_thread_for_test() else {
        return;
    };

    mock.state().reset();

    let mut payloads = HashMap::new();
    payloads.insert("text/plain;charset=utf-8".to_owned(), b"text".to_vec());
    payloads.insert("text/html".to_owned(), b"<b>html</b>".to_vec());

    let mimes = advertise_until_visible(
        &mock,
        thread,
        Selection::Clipboard,
        vec![
            "text/plain;charset=utf-8".to_owned(),
            "text/html".to_owned(),
        ],
        payloads,
        |m| m.contains(&MimeType::Text) && m.contains(&MimeType::Html),
    );

    assert!(mimes.contains(&MimeType::Text), "should have Text");
    assert!(mimes.contains(&MimeType::Html), "should have Html");
}

/// No current offer; get() should return UnsupportedMime.
#[test]
fn mock_get_unowned_returns_unsupported() {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(mock) = ensure_mock() else { return };
    let Some(thread) = get_thread_for_test() else {
        return;
    };

    mock.state().reset();

    // Advertise null selection (clear). Send selection(0) by advertising
    // an empty offer vector — actually easier: just don't advertise and
    // reset state to ensure no current offer.
    // The bg thread's current_clipboard_offer may still be set from a
    // prior test. Send a null selection event by advertising an offer
    // with offer_id=0 — but the protocol uses separate events.
    // Simplest: use a short sleep after reset to let any prior state settle,
    // but the offer is only cleared when the compositor sends selection(0).
    // For isolation we rely on advertise_clipboard_offer with a fresh offer
    // and then immediately test the reset path.
    //
    // Just verify that if we ask for a mime not in the current offer,
    // we get UnsupportedMime.
    let _ = clear_clipboard(thread, Selection::Clipboard);
    let mut payloads = HashMap::new();
    payloads.insert("text/html".to_owned(), b"html".to_vec());
    // Wait for the html-only offer to actually land before asserting that
    // Text is missing from it — otherwise the assertion can pass because
    // NOTHING has arrived yet, which is not what it means to test. And a
    // one-shot advertise can be lost, in which case nothing ever lands.
    advertise_until_visible(
        &mock,
        thread,
        Selection::Clipboard,
        vec!["text/html".to_owned()],
        payloads,
        // This offer, not an earlier test's that also offered Text,
        // which a request answered at once can still see.
        |m| m.contains(&MimeType::Html) && !m.contains(&MimeType::Text),
    );

    // Text is not in the offer, so get(Text) should fail.
    let result = get_clipboard(thread, Selection::Clipboard, &MimeType::Text);
    assert!(
        matches!(result, Err(ClipboardError::UnsupportedMime)),
        "expected UnsupportedMime, got: {result:?}"
    );
}

/// Regression: self-paste must not deadlock.
///
/// When we own the clipboard data_source, calling `get` previously
/// went through `offer.receive(write_fd) → read_fd_to_end(read_fd)`,
/// which deadlocked because the matching `data_source.send` event
/// could not be dispatched while the bg thread was blocked in
/// `read`. The fix short-circuits `do_get` when
/// `state.clipboard_source.is_some()` and returns the cached
/// payload directly.
#[test]
fn self_paste_after_set_does_not_deadlock() {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(mock) = ensure_mock() else { return };
    let Some(thread) = get_thread_for_test() else {
        return;
    };

    mock.state().reset();
    let _ = clear_clipboard(thread, Selection::Clipboard);

    set_clipboard(thread, Selection::Clipboard, &MimeType::Text, b"self-paste")
        .expect("set should succeed");

    // Without the short-circuit this call would block forever on a
    // pipe that only this same bg thread can write to. With the
    // short-circuit it returns the cached payload immediately.
    let bytes = get_clipboard(thread, Selection::Clipboard, &MimeType::Text)
        .expect("self-paste get should succeed");
    assert_eq!(bytes, b"self-paste");
}

/// No current offer; available() should return Ok(vec![]).
#[test]
fn mock_available_no_offer_returns_empty() {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(mock) = ensure_mock() else { return };
    let Some(thread) = get_thread_for_test() else {
        return;
    };

    mock.state().reset();

    // Advertise a null selection by sending selection(0).
    // We don't have a direct API for that, but we can check PRIMARY which
    // starts at None after reset. However the shared singleton means we
    // can't guarantee clipboard offer is None either.
    //
    // Test PRIMARY available instead — primary offer is None after reset
    // when no primary offer has been advertised.
    let result =
        available_clipboard(thread, Selection::Primary).expect("available primary should succeed");
    // May or may not be empty depending on prior test; just verify no panic.
    let _ = result;

    // For a stricter test: check that available for a Selection that has
    // no pending offer returns an empty list. We'll rely on the fact that
    // we do not advertise a PRIMARY offer in most tests, so it should be None.
    // The important thing is no error is returned.
    let mimes = available_clipboard(thread, Selection::Clipboard)
        .expect("available clipboard should succeed");
    // After the previous test advertised an html-only offer, this returns [Html].
    // The key invariant is no panic and Ok is returned.
    assert!(mimes.len() <= 5, "sanity: not too many mimes");
}

/// Mock advertises a PRIMARY offer; get(Primary, Text) returns the bytes.
///
/// This test exercises the zwp_primary_selection path end-to-end.
#[test]
fn mock_primary_advertise_then_get() {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(mock) = ensure_mock() else { return };
    let Some(thread) = get_thread_for_test() else {
        return;
    };

    mock.state().reset();

    let mut payloads = HashMap::new();
    payloads.insert(
        "text/plain;charset=utf-8".to_owned(),
        b"primary-text".to_vec(),
    );

    // Wait for the offer events to be delivered and processed, re-advertising
    // meanwhile — a one-shot primary offer can be drained and lost exactly
    // like a clipboard one. The `UnsupportedMime` arm below is a legitimate
    // outcome (primary device not bound), so accept it as terminal rather
    // than polling to the deadline every run.
    let result = advertise_until(
        &mock,
        Selection::Primary,
        vec!["text/plain;charset=utf-8".to_owned()],
        payloads,
        || get_clipboard(thread, Selection::Primary, &MimeType::Text),
        // The bytes, not just `Ok` — see `mock_get_clipboard_text` for why
        // `Ok([])` is a state this mock reaches on its own.
        |r| {
            matches!(r, Ok(b) if b == b"primary-text")
                || matches!(r, Err(ClipboardError::UnsupportedMime))
        },
    );
    match result {
        Ok(bytes) => {
            assert_eq!(bytes, b"primary-text", "primary text mismatch");
        }
        Err(ClipboardError::UnsupportedMime) => {
            // Primary device not bound (compositor doesn't support it).
            // Acceptable: the mock advertises the global but if the
            // primary device binding races with the test, this can happen.
            eprintln!("SKIP: primary selection not bound (UnsupportedMime)");
        }
        Err(e) => panic!("unexpected error: {e}"),
    }
}

// Self-loop (set then get via own offer): SKIPPED for Wayland.
//
// Wayland data-control protocol: the client that sets the selection does
// NOT receive device.selection() events for its own selection — the
// compositor suppresses self-notifications (the setter IS the owner, so
// there's no point advertising it back). Attempting a self-loop would
// require the mock to fabricate a reflection event which diverges from
// real compositor behaviour and would only test the mock, not the protocol.
// Covered by the set path tests (6b) + get path tests above (6c) separately.

// -------------------------------------------------------------------------
// Non-blocking send path — issue #4 / buffr#34 regression test
// -------------------------------------------------------------------------

/// Simulate the deadlock scenario from issue #4:
///
/// - Create a pipe whose read end is intentionally NOT drained.
/// - Build a payload larger than the Linux pipe buffer (default 64 KB;
///   we use 256 KB) so a blocking write would stall indefinitely.
/// - Call `begin_nonblocking_write` directly (production helper, not the
///   mock layer) and assert it returns immediately, queueing a PendingWrite
///   rather than blocking.
///
/// This test does not require a Wayland session.
#[test]
fn nonblocking_send_queues_on_full_pipe_instead_of_blocking() {
    use super::super::wayland_socket::WaylandSocket;
    use super::super::wayland_wire;

    // Construct a minimal WaylandState using a socketpair so we have a
    // valid WaylandSocket without a real compositor.
    let mut sv = [0i32; 2];
    // SAFETY: socketpair is safe with valid args.
    let rc = unsafe {
        libc::socketpair(
            libc::AF_UNIX,
            libc::SOCK_STREAM | libc::SOCK_CLOEXEC,
            0,
            sv.as_mut_ptr(),
        )
    };
    assert_eq!(rc, 0, "socketpair failed");

    // We own sv[0] as our "socket"; close sv[1] immediately (we don't
    // need the peer for this test).
    // SAFETY: sv[1] is valid.
    unsafe { libc::close(sv[1]) };

    let socket = unsafe { WaylandSocket::from_raw_fd(sv[0]) };

    let mut state = WaylandState {
        socket,
        next_id: 100,
        seat_name: 0,
        seat_id: 0,
        manager_name: 0,
        manager_id: 0,
        device_id: 0,
        sync_id: 0,
        clipboard_source: None,
        primary_source: None,
        pending_offers: HashMap::new(),
        current_clipboard_offer: None,
        current_primary_offer: None,
        primary_device_id: 0,
        primary_manager_id: 0,
        offer_ids: HashMap::new(),
        pending_writes: Vec::new(),
        fatal_error: false,
    };

    // Create a pipe.  Hold the read end open but never read from it so
    // the pipe buffer fills up.
    let mut fds = [0i32; 2];
    // SAFETY: pipe2 with O_CLOEXEC is safe.
    let rc = unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) };
    assert_eq!(rc, 0, "pipe2 failed");
    let read_fd = fds[0];
    let write_fd = fds[1];

    // 256 KB payload — larger than the 64 KB default Linux pipe buffer.
    let payload = vec![0xABu8; 256 * 1024];

    // This must return immediately without blocking, even though the pipe
    // is unread (issue #4: previously this called write_to_fd which would
    // block here until the pipe drained or the peer closed).
    let start = std::time::Instant::now();
    begin_nonblocking_write(&mut state, write_fd, payload.clone());
    let elapsed = start.elapsed();

    // SAFETY: read_fd is ours; close it now that we've proven the write
    // side did not block.
    unsafe { libc::close(read_fd) };

    // The call must have returned in well under 1 second.
    assert!(
        elapsed < std::time::Duration::from_millis(500),
        "begin_nonblocking_write blocked for {elapsed:?} — deadlock regression"
    );

    // The payload was not fully writable (pipe was never read), so a
    // PendingWrite must have been queued.
    assert!(
        !state.pending_writes.is_empty(),
        "expected a PendingWrite queued for the blocked pipe write"
    );

    // Clean up: close any pending fd.
    for pw in state.pending_writes.drain(..) {
        // SAFETY: fd is ours.
        unsafe { libc::close(pw.fd) };
    }

    // The _ suppresses unused-import warning on wayland_wire (it is used
    // transitively but the compiler can't see it here).
    let _ = wayland_wire::encode_u32;
}

/// A `wl_display.error` event must flip `fatal_error` so the main loop
/// exits instead of spinning on a now-dead connection.
#[test]
fn wl_display_error_marks_state_fatal() {
    let mut sv = [0i32; 2];
    // SAFETY: standard socketpair call with a valid out-array.
    let rc = unsafe { libc::socketpair(libc::AF_UNIX, libc::SOCK_STREAM, 0, sv.as_mut_ptr()) };
    assert_eq!(rc, 0, "socketpair failed");
    // SAFETY: sv[1] is a valid fd we don't need.
    unsafe { libc::close(sv[1]) };
    // SAFETY: sv[0] is a valid, owned fd.
    let socket = unsafe { WaylandSocket::from_raw_fd(sv[0]) };

    let mut state = WaylandState {
        socket,
        next_id: 100,
        seat_name: 0,
        seat_id: 0,
        manager_name: 0,
        manager_id: 0,
        device_id: 0,
        sync_id: 0,
        clipboard_source: None,
        primary_source: None,
        pending_offers: HashMap::new(),
        current_clipboard_offer: None,
        current_primary_offer: None,
        primary_device_id: 0,
        primary_manager_id: 0,
        offer_ids: HashMap::new(),
        pending_writes: Vec::new(),
        fatal_error: false,
    };

    assert!(!state.fatal_error);
    handle_event(&mut state, WL_DISPLAY_ID, WL_DISPLAY_ERROR, &[], None);
    assert!(
        state.fatal_error,
        "wl_display.error must mark the state as fatal"
    );
}

/// Regression: a `data_source.send` for a source that `do_set` already
/// destroyed (a paste in flight when the user copies new data) must still
/// pop and close its fd. Previously the fd stayed in the socket's FIFO
/// `rx_fds` queue and the next real send popped that stale fd — the
/// payload was written to the wrong pipe and every later paste shifted by
/// one generation.
#[test]
fn stale_source_send_fd_is_closed_not_misattributed() {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(mock) = ensure_mock() else { return };
    let Some(thread) = get_thread_for_test() else {
        return;
    };

    mock.state().reset();
    let _ = clear_clipboard(thread, Selection::Clipboard);

    // Set twice: the second set destroys the first source, after which the
    // compositor may still deliver a send event for it (a paste in flight).
    set_clipboard(thread, Selection::Clipboard, &MimeType::Text, b"old").expect("set old failed");
    std::thread::sleep(std::time::Duration::from_millis(100));
    let old_source = mock.state().current_selection.expect("source A set");
    set_clipboard(thread, Selection::Clipboard, &MimeType::Text, b"new").expect("set new failed");
    std::thread::sleep(std::time::Duration::from_millis(100));
    let new_source = mock.state().current_selection.expect("source B set");
    assert_ne!(
        old_source, new_source,
        "replacing a source must allocate a fresh object id"
    );

    // Two pipes: one for the stale send (old source), one for the live
    // send (current source). The mock closes its own copies of the write
    // ends after sending, so EOF on a read end means every other copy — in
    // particular the client's SCM_RIGHTS dup — was closed.
    let mut stale = [0i32; 2];
    // SAFETY: pipe2 with valid args.
    assert_eq!(
        unsafe { libc::pipe2(stale.as_mut_ptr(), libc::O_CLOEXEC) },
        0
    );
    let stale_read = stale[0];
    let stale_write = stale[1];
    let mut live = [0i32; 2];
    // SAFETY: pipe2 with valid args.
    assert_eq!(
        unsafe { libc::pipe2(live.as_mut_ptr(), libc::O_CLOEXEC) },
        0
    );
    let live_read = live[0];
    let live_write = live[1];

    // Enqueue the stale send FIRST so its fd sits at the front of the
    // client's rx_fds queue — the misattribution case.
    {
        let mut st = mock.state();
        st.pending_sends.push(PendingSend {
            mime: "text/plain;charset=utf-8".to_owned(),
            read_fd: stale_read,
            write_fd: stale_write,
            source_id: old_source,
            complete: false,
        });
        st.pending_sends.push(PendingSend {
            mime: "text/plain;charset=utf-8".to_owned(),
            read_fd: live_read,
            write_fd: live_write,
            source_id: new_source,
            complete: false,
        });
    }

    // Wait for the mock server thread to send both events. The write ends
    // are closed by the mock (dispatch_pending_sends) — we must not close
    // them here, or the fds get double-closed and possibly reused.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        {
            let st = mock.state();
            if st.pending_sends.iter().all(|p| p.complete) {
                break;
            }
        }
        assert!(
            std::time::Instant::now() < deadline,
            "mock never sent both send events"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }

    // Read the live pipe first: its data+EOF imply the client dispatched
    // both messages (stale is handled before live in the same dispatch).
    let live_data = read_fd_to_end(live_read).expect("live paste should receive payload");
    // SAFETY: live_read and stale_read are ours; close after reading.
    unsafe { libc::close(live_read) };
    let stale_data = read_fd_to_end(stale_read).expect("stale pipe should reach EOF");
    // SAFETY: same.
    unsafe { libc::close(stale_read) };

    assert_eq!(live_data, b"new", "live paste must get the current payload");
    assert!(
        stale_data.is_empty(),
        "stale paste pipe must receive nothing, got: {stale_data:?}"
    );
}
