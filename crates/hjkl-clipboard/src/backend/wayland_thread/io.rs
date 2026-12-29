//! Non-blocking Wayland poll loop and pipe I/O helpers.

use std::ffi::c_int;
use std::time::{
    Duration,
    Instant,
};

use crate::ClipboardError;

use super::super::wake::WakeReader;
use super::super::wayland_wire::{
    encode_message,
    encode_string,
};
use super::protocol::{
    EXT_OFFER_RECEIVE,
    ZWP_PRIMARY_OFFER_RECEIVE,
};
use super::state::{
    PendingWrite,
    WaylandState,
};

/// Call poll(2) on the Wayland socket, the wake pipe and any pending-write
/// fds, emptying the wake pipe when it fired (the inbox is drained after).
///
/// Returns `(socket_readable, Vec<fd>)` where `Vec<fd>` is the subset of
/// pending-write fds that are now writable (POLLOUT fired).
pub(super) fn poll_fds(
    state: &WaylandState,
    wake: &WakeReader,
    timeout_ms: i32,
) -> (bool, Vec<c_int>) {
    // Slot 0 is always the Wayland socket and slot 1 the wake pipe (POLLIN).
    let mut pfds: Vec<libc::pollfd> = Vec::with_capacity(2 + state.pending_writes.len());
    pfds.push(libc::pollfd {
        fd: state.socket.raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    });
    pfds.push(libc::pollfd {
        fd: wake.fd(),
        events: libc::POLLIN,
        revents: 0,
    });

    for pw in &state.pending_writes {
        pfds.push(libc::pollfd {
            fd: pw.fd,
            events: libc::POLLOUT,
            revents: 0,
        });
    }

    // SAFETY: pfds is a valid slice; nfds and timeout_ms are valid.
    let ret = unsafe { libc::poll(pfds.as_mut_ptr(), pfds.len() as libc::nfds_t, timeout_ms) };

    if ret <= 0 {
        return (false, vec![]);
    }

    let socket_readable = (pfds[0].revents & libc::POLLIN) != 0;
    if (pfds[1].revents & libc::POLLIN) != 0 {
        wake.drain();
    }
    let writable: Vec<c_int> = pfds[2..]
        .iter()
        .filter(|p| (p.revents & libc::POLLOUT) != 0)
        .map(|p| p.fd)
        .collect();

    (socket_readable, writable)
}

/// Continue writing for each fd in `writable_fds`, removing completed (or
/// errored) entries from `state.pending_writes`.
pub(super) fn drain_pending_writes(state: &mut WaylandState, writable_fds: &[c_int]) {
    let mut i = 0;
    while i < state.pending_writes.len() {
        let pw = &state.pending_writes[i];
        if !writable_fds.contains(&pw.fd) {
            i += 1;
            continue;
        }

        // Try to write the remaining bytes.
        let fd = state.pending_writes[i].fd;
        let done = {
            let pw = &mut state.pending_writes[i];
            match try_write_nonblocking(fd, &pw.payload, pw.written) {
                WriteResult::Done => true,
                WriteResult::Partial(n) => {
                    pw.written += n;
                    false
                }
                WriteResult::WouldBlock => false,
                WriteResult::Error => true, // close + drop on error
            }
        };

        if done {
            let fd = state.pending_writes[i].fd;
            // SAFETY: fd is ours (received via SCM_RIGHTS).
            unsafe { libc::close(fd) };
            state.pending_writes.swap_remove(i);
            // Don't advance i — swap_remove puts the last element at i.
        } else {
            i += 1;
        }
    }
}

enum WriteResult {
    /// All bytes written; fd should be closed.
    Done,
    /// Partial write of `n` additional bytes; more to go.
    Partial(usize),
    /// EAGAIN / EWOULDBLOCK; try again later.
    WouldBlock,
    /// Unrecoverable error (EPIPE, etc); fd should be closed.
    Error,
}

/// Attempt a single non-blocking write of `data[written..]` into `fd`.
fn try_write_nonblocking(fd: c_int, data: &[u8], written: usize) -> WriteResult {
    if written >= data.len() {
        return WriteResult::Done;
    }
    let remaining = &data[written..];
    // SAFETY: fd is valid; remaining is valid memory.
    let n = unsafe {
        libc::write(
            fd,
            remaining.as_ptr() as *const libc::c_void,
            remaining.len(),
        )
    };
    if n > 0 {
        let n = n as usize;
        if written + n >= data.len() {
            WriteResult::Done
        } else {
            WriteResult::Partial(n)
        }
    } else if n == 0 {
        WriteResult::Done
    } else {
        let err = std::io::Error::last_os_error();
        // EAGAIN and EWOULDBLOCK have the same value on Linux; allow_unused
        // avoids an unreachable-pattern warning on that platform.
        #[allow(unreachable_patterns)]
        match err.raw_os_error() {
            Some(libc::EAGAIN) | Some(libc::EWOULDBLOCK) => WriteResult::WouldBlock,
            _ => WriteResult::Error,
        }
    }
}

/// Write all bytes to fd, handling partial writes (blocking — for test/mock use only).
#[cfg(test)]
pub(super) fn write_to_fd(fd: c_int, data: &[u8]) {
    let mut written = 0;
    while written < data.len() {
        // SAFETY: fd is valid; slice is valid memory.
        let n = unsafe {
            libc::write(
                fd,
                data[written..].as_ptr() as *const libc::c_void,
                data.len() - written,
            )
        };
        if n <= 0 {
            // Write error or EOF; abort.
            break;
        }
        written += n as usize;
    }
}

/// Set O_NONBLOCK on `write_fd`, attempt an immediate write, then either close
/// the fd (all bytes sent) or stash a `PendingWrite` for deferred draining.
///
/// This prevents `handle_source_send` from blocking the bg thread when the
/// paste receiver hasn't drained the pipe yet (the root cause of issue #4,
/// downstream symptom kryptic-sh/buffr#34).
pub(super) fn begin_nonblocking_write(state: &mut WaylandState, write_fd: c_int, payload: Vec<u8>) {
    // Set O_NONBLOCK so subsequent writes don't block.
    // SAFETY: fcntl with F_GETFL / F_SETFL on a valid fd is safe.
    let flags = unsafe { libc::fcntl(write_fd, libc::F_GETFL) };
    if flags >= 0 {
        unsafe { libc::fcntl(write_fd, libc::F_SETFL, flags | libc::O_NONBLOCK) };
    }

    if payload.is_empty() {
        // Nothing to write — close immediately.
        // SAFETY: write_fd is ours (received via SCM_RIGHTS).
        unsafe { libc::close(write_fd) };
        return;
    }

    // Attempt immediate write.
    match try_write_nonblocking(write_fd, &payload, 0) {
        WriteResult::Done => {
            // SAFETY: write_fd is ours.
            unsafe { libc::close(write_fd) };
        }
        WriteResult::Partial(n) => {
            // Queue remainder for draining via POLLOUT in the main loop.
            state.pending_writes.push(PendingWrite {
                fd: write_fd,
                payload,
                written: n,
                deadline: Instant::now() + Duration::from_secs(5),
            });
        }
        WriteResult::WouldBlock => {
            // Pipe buffer is already full — queue the whole payload.
            state.pending_writes.push(PendingWrite {
                fd: write_fd,
                payload,
                written: 0,
                deadline: Instant::now() + Duration::from_secs(5),
            });
        }
        WriteResult::Error => {
            // SAFETY: write_fd is ours.
            unsafe { libc::close(write_fd) };
        }
    }
}

/// Issue offer.receive(mime, write_fd) and read the response.
pub(super) fn receive_from_offer(
    state: &mut WaylandState,
    offer_id: u32,
    mime_str: &str,
    is_primary: bool,
) -> Result<Vec<u8>, ClipboardError> {
    // Create a pipe with O_CLOEXEC so fds don't leak into child processes.
    let mut fds = [0i32; 2];
    // SAFETY: pipe2 is safe to call with a valid [i32;2] and valid flags.
    let rc = unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) };
    if rc != 0 {
        return Err(ClipboardError::io(std::io::Error::last_os_error()));
    }
    let read_fd = fds[0];
    let write_fd = fds[1];

    // Send offer.receive(mime_type: string, fd: fd) — fd is out-of-band.
    let receive_opcode = if is_primary {
        ZWP_PRIMARY_OFFER_RECEIVE
    } else {
        EXT_OFFER_RECEIVE
    };
    let mut args = Vec::new();
    encode_string(&mut args, mime_str);
    let msg = encode_message(offer_id, receive_opcode, &args);
    let send_result = state.socket.send(&msg, &[write_fd]);

    // Close our copy of write_fd — the compositor dups it via SCM_RIGHTS.
    // SAFETY: write_fd was created by us; close exactly once.
    unsafe { libc::close(write_fd) };

    if let Err(e) = send_result {
        // SAFETY: read_fd was created by us; close to avoid a leak.
        unsafe { libc::close(read_fd) };
        return Err(e);
    }

    // Read from read_fd until EOF (the owner closed write_fd after writing).
    let data = read_fd_to_end(read_fd);

    // SAFETY: read_fd was created by us; close after reading (on both the
    // success and the error path).
    unsafe { libc::close(read_fd) };

    data
}

/// Cap on a single paste read: the crate-wide [`super::super::MAX_READ_BYTES`].
const MAX_PASTE_BYTES: usize = super::super::MAX_READ_BYTES;

/// Give up on a paste if the selection owner sends no data (and doesn't close
/// the pipe) for this long. This is an **idle** timeout — it resets every time
/// bytes arrive — so a legitimately large-but-streaming paste still completes,
/// while a hostile owner that opens the pipe and then stalls forever can't hang
/// the clipboard thread.
const PASTE_IDLE_TIMEOUT_MS: c_int = 2000;

/// Read all available bytes from `fd` until EOF, capped at [`MAX_PASTE_BYTES`]
/// and bounded by an idle timeout ([`PASTE_IDLE_TIMEOUT_MS`]).
pub(super) fn read_fd_to_end(fd: c_int) -> Result<Vec<u8>, ClipboardError> {
    let mut result = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        // Wait for the fd to become readable (or hang up) before reading, so a
        // stalled owner that never writes and never closes can't block us in
        // `read` indefinitely.
        let mut pfd = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: single valid pollfd, count 1.
        let pr = unsafe { libc::poll(&mut pfd, 1, PASTE_IDLE_TIMEOUT_MS) };
        if pr < 0 {
            let err = std::io::Error::last_os_error();
            if err.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return Err(ClipboardError::io(err));
        }
        if pr == 0 {
            return Err(ClipboardError::io(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "clipboard paste stalled (no data from selection owner)",
            )));
        }

        // SAFETY: fd is valid; buf is valid memory.
        let n = unsafe { libc::read(fd, buf.as_mut_ptr() as *mut libc::c_void, buf.len()) };
        if n < 0 {
            let err = std::io::Error::last_os_error();
            if err.kind() == std::io::ErrorKind::Interrupted
                || err.kind() == std::io::ErrorKind::WouldBlock
            {
                continue;
            }
            return Err(ClipboardError::io(err));
        }
        if n == 0 {
            break; // EOF (owner closed the write end)
        }
        result.extend_from_slice(&buf[..n as usize]);
        if result.len() > MAX_PASTE_BYTES {
            return Err(ClipboardError::io(std::io::Error::other(
                "clipboard paste exceeds size limit",
            )));
        }
    }
    Ok(result)
}
