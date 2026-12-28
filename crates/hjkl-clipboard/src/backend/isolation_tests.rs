//! What the other tests rely on: what they start dies with them, and they reach
//! no display of the user's.

use std::fs::File;
use std::io::Read;
use std::os::fd::{
    AsRawFd,
    FromRawFd,
    OwnedFd,
};
use std::os::unix::net::UnixListener;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{
    Command,
    Stdio,
};
use std::time::{
    Duration,
    Instant,
};

use super::test_process::{
    CHILD_MARKER,
    Reaped,
    tie_to_this_thread,
};
use super::wayland::WaylandConnection;
use super::x11::X11Connection;

/// High enough that nothing the child opens for itself lands on it.
const LEAKED_FD_FLOOR: libc::c_int = 500;

fn sleeper() -> Command {
    let mut command = Command::new("sleep");
    command.arg("60");
    command
}

#[test]
fn a_tied_helper_dies_with_the_thread_that_spawned_it() {
    let mut child =
        std::thread::spawn(|| tie_to_this_thread(&mut sleeper()).spawn().expect("spawn"))
            .join()
            .expect("spawning thread");

    let deadline = Instant::now() + Duration::from_secs(5);
    let status = loop {
        if let Some(status) = child.try_wait().expect("try_wait") {
            break status;
        }
        if Instant::now() >= deadline {
            child.kill().expect("kill");
            child.wait().expect("wait");
            panic!("the helper outlived its thread");
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(status.signal(), Some(libc::SIGTERM));
}

#[test]
fn a_tied_helper_inherits_no_extra_descriptor() {
    let null = File::open("/dev/null").expect("open /dev/null");
    // SAFETY: F_DUPFD on a live descriptor; the copy is not close-on-exec.
    let fd = unsafe { libc::fcntl(null.as_raw_fd(), libc::F_DUPFD, LEAKED_FD_FLOOR) };
    assert!(fd >= LEAKED_FD_FLOOR, "F_DUPFD failed");
    // SAFETY: fcntl just returned it, and nothing else owns it.
    let leaked = unsafe { OwnedFd::from_raw_fd(fd) };

    let child = Reaped(tie_to_this_thread(&mut sleeper()).spawn().expect("spawn"));
    let descriptors = format!("/proc/{}/fd", child.0.id());
    // A directory that cannot be read must not pass for one without `fd`.
    let readable = Path::new(&format!("{descriptors}/0")).symlink_metadata();
    assert!(readable.is_ok(), "{descriptors}: {readable:?}");

    // The exec that closes it may still be under way when `spawn` returns.
    let entry = format!("{descriptors}/{}", leaked.as_raw_fd());
    let deadline = Instant::now() + Duration::from_secs(1);
    while Path::new(&entry).symlink_metadata().is_ok() {
        assert!(
            Instant::now() < deadline,
            "descriptor {fd} reached the helper"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn opening_in_a_test_build_ignores_the_environments_displays() {
    let path = std::env::temp_dir().join(format!("hjkl-decoy-{}.sock", std::process::id()));
    let decoy = UnixListener::bind(&path).expect("bind decoy");
    decoy.set_nonblocking(true).expect("nonblocking");

    // A child process, so that no other test sees these variables.
    let mut command = Command::new(std::env::current_exe().expect("current_exe"));
    command
        .args(["--exact", "backend::isolation_tests::open_both_displays"])
        .arg("--ignored")
        .env(CHILD_MARKER, "1")
        .env("DISPLAY", format!("unix:{}", path.display()))
        .env("WAYLAND_DISPLAY", &path)
        .stdout(Stdio::piped());
    let mut child = Reaped(
        tie_to_this_thread(&mut command)
            .spawn()
            .expect("spawn the test binary"),
    );

    let mut connections = 0;
    let status = loop {
        // Read first, so that a connection made just before the exit counts.
        let exited = child.0.try_wait().expect("try_wait");
        match decoy.accept() {
            // Dropped at once: a client that did reach the decoy sees EOF.
            Ok(_) => connections += 1,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if let Some(status) = exited {
                    break status;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(e) => panic!("accept: {e}"),
        }
    };
    let mut stdout = String::new();
    let pipe = child.0.stdout.as_mut().expect("stdout is piped");
    pipe.read_to_string(&mut stdout).expect("child output");
    std::fs::remove_file(&path).expect("remove decoy");

    assert!(status.success(), "{stdout}");
    assert!(
        stdout.contains("1 passed"),
        "the child ran nothing: {stdout}"
    );
    assert_eq!(connections, 0, "a test build read the environment");
}

#[test]
#[ignore = "run by the test above, in a child process"]
fn open_both_displays() {
    // Run by hand, it would take the Wayland mock's only accept slot from the
    // other tests.
    if std::env::var_os(CHILD_MARKER).is_none() {
        return;
    }
    // The results do not matter, only where the connections go.
    let _ = X11Connection::open();
    let _ = WaylandConnection::open();
}
