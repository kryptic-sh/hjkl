//! The X server the tests run against: one `Xvfb` per test process, on a free
//! display number, gone when the process is.
//!
//! Also compiled into `tests/probe_fallthrough.rs`.

use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{
    Child,
    Command,
    Stdio,
};
use std::sync::{
    OnceLock,
    mpsc,
};
use std::time::{
    Duration,
    Instant,
};

use super::test_process::tie_to_this_thread;

const XVFB: &str = "/usr/bin/Xvfb";
/// Long enough for a loaded machine: running out fails the test.
const XVFB_START_TIMEOUT: Duration = Duration::from_secs(30);
/// Exits that leave no lock behind before the server counts as unable to start.
const XVFB_MAX_FAILED_STARTS: u32 = 3;
/// Far above the numbers that desktop sessions count up from.
const FIRST_DISPLAY: u32 = 1000;
const DISPLAY_COUNT: u32 = 1000;

/// The display name of this process's server, started on first use. `None`,
/// with a `SKIP` line, where `Xvfb` is not installed.
///
/// # Panics
///
/// Where it is installed and no server comes up.
pub fn display() -> Option<&'static str> {
    static DISPLAY: OnceLock<Result<Option<String>, String>> = OnceLock::new();
    match DISPLAY.get_or_init(start) {
        Ok(display) => display.as_deref(),
        Err(e) => panic!("Xvfb is installed but did not start: {e}"),
    }
}

fn start() -> Result<Option<String>, String> {
    if !Path::new(XVFB).exists() {
        eprintln!("SKIP: Xvfb not found");
        return Ok(None);
    }

    let (result_tx, result_rx) = mpsc::channel();
    // The server is tied to the thread that spawns it, and a test's own thread
    // ends with that test, so it gets a thread that never ends.
    std::thread::spawn(move || match spawn_server() {
        Ok((number, _server)) => {
            // Cannot fail: `start` waits for this without a timeout.
            let _ = result_tx.send(Ok(number));
            loop {
                std::thread::park();
            }
        }
        Err(e) => {
            let _ = result_tx.send(Err(e));
        }
    });

    // `spawn_server` keeps its own deadline.
    let number = result_rx.recv().map_err(|e| e.to_string())??;
    Ok(Some(format!(":{number}")))
}

/// Start a server on a display number that nothing holds.
///
/// Not `-displayfd`: it turns off the server's lock file, and the server then
/// takes over the socket of a live display that listens on the file system
/// only (a Wayland compositor's Xwayland), removing it on exit.
fn spawn_server() -> Result<(u32, Child), String> {
    let deadline = Instant::now() + XVFB_START_TIMEOUT;
    let mut failed_starts = 0;
    // Processes started together begin at different numbers.
    let offset = std::process::id() % DISPLAY_COUNT;
    for step in 0..DISPLAY_COUNT {
        let number = FIRST_DISPLAY + (offset + step) % DISPLAY_COUNT;
        let lock = format!("/tmp/.X{number}-lock");
        // Where a server writes its lock before naming it.
        let new_lock = format!("/tmp/.tX{number}-lock");
        let socket = format!("/tmp/.X11-unix/X{number}");
        if [&lock, &new_lock, &socket]
            .iter()
            .any(|path| Path::new(path).exists())
        {
            continue;
        }
        let mut command = Command::new(XVFB);
        command
            .arg(format!(":{number}"))
            // Without -noreset the server resets when its last client leaves,
            // and drops a connection that is being made meanwhile.
            .args(["-screen", "0", "800x600x24", "-ac", "-noreset"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let mut child = tie_to_this_thread(&mut command)
            .spawn()
            .map_err(|e| format!("spawn failed: {e}"))?;
        loop {
            if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                // A lock left there means another server took the number.
                if !Path::new(&lock).exists() {
                    failed_starts += 1;
                    if failed_starts == XVFB_MAX_FAILED_STARTS {
                        return Err(format!("it exited without taking a display: {status}"));
                    }
                }
                break;
            }
            // The lock names its holder, so this is our server and not one
            // that took the number first.
            let locked = std::fs::read_to_string(&lock)
                .is_ok_and(|pid| pid.trim().parse() == Ok(child.id()));
            if locked && UnixStream::connect(&socket).is_ok() {
                return Ok((number, child));
            }
            if Instant::now() >= deadline {
                // Neither failure changes what is reported.
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("no display ready within {XVFB_START_TIMEOUT:?}"));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    Err("no free display number".to_owned())
}
