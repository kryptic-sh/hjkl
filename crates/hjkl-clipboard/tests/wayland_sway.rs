//! Real-compositor integration test against sway in headless wlroots mode.
//!
//! Spawns `sway` with `WLR_BACKENDS=headless` and Xwayland off, scrapes the
//! socket name out of `$XDG_RUNTIME_DIR`, points hjkl-clipboard at it, and
//! exercises the bind handshake + set.
//!
//! Skips if `sway` is not in `PATH`. Lives in its own test binary so the
//! env mutation doesn't bleed into the in-process unit tests.
//!
//! Why sway and not weston: weston 15 (Arch / Ubuntu 24.10) ships zero
//! data-control protocol support — neither `ext_` nor `zwlr_`. Our backend
//! requires `ext_data_control_manager_v1` to bypass focus-based selection,
//! which sway/wlroots provide alongside the legacy `zwlr_` variant.

#![cfg(target_os = "linux")]

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{
    Child,
    Command,
    Stdio,
};
use std::time::{
    Duration,
    Instant,
};

use hjkl_clipboard::{
    Clipboard,
    MimeType,
    Selection,
};

#[path = "../src/backend/test_process.rs"]
mod test_process;
use test_process::tie_to_this_thread;

/// Directories removed on drop.
struct Dirs([PathBuf; 2]);

impl Drop for Dirs {
    fn drop(&mut self) {
        for dir in &self.0 {
            // One that was never created is not there to remove.
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

struct Sway {
    /// `None` until the compositor is spawned.
    child: Option<Child>,
    /// A field, so removed after `drop` has stopped the compositor.
    _dirs: Dirs,
    socket: String,
}

impl Drop for Sway {
    fn drop(&mut self) {
        if let Some(child) = &mut self.child {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn spawn_sway() -> Option<Sway> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let Some(installed) = std::env::split_paths(&path)
        .map(|dir| dir.join("sway"))
        .find(|file| file.is_file())
    else {
        eprintln!("SKIP: sway not in PATH");
        return None;
    };

    let name = format!("hjkl-sway-{}", std::process::id());
    // The runtime dir holds sockets, whose paths must be short. The copy of the
    // binary must be on a file system that allows exec, which the temp dir may
    // not be.
    let runtime_dir = std::env::temp_dir().join(&name);
    let copy_dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(&name);
    let _ = std::fs::remove_dir_all(&runtime_dir);
    let _ = std::fs::remove_dir_all(&copy_dir);
    // Made before anything is created, so that a failure below leaves nothing.
    let mut sway = Sway {
        child: None,
        _dirs: Dirs([runtime_dir.clone(), copy_dir.clone()]),
        socket: String::new(),
    };
    std::fs::create_dir(&runtime_dir).expect("create runtime dir");
    std::fs::create_dir_all(&copy_dir).expect("create copy dir");
    std::fs::set_permissions(&runtime_dir, std::fs::Permissions::from_mode(0o700))
        .expect("chmod 700");
    // With Xwayland on, sway claims an X display, and the kill in `Drop` would
    // leave its socket and lock file behind in /tmp.
    let config = runtime_dir.join("config");
    std::fs::write(&config, "xwayland disable\n").expect("write sway config");

    // Distributions give sway a file capability, and exec of such a file clears
    // the parent-death signal. A copy carries none. This does not help where the
    // `sway` on PATH is a wrapper script (NixOS): the script execs the real
    // binary.
    let sway_copy = copy_dir.join("sway");
    std::fs::copy(&installed, &sway_copy).expect("copy sway");

    let mut command = Command::new(&sway_copy);
    command
        .arg("-c")
        .arg(&config)
        .env("WLR_BACKENDS", "headless")
        .env("WLR_LIBINPUT_NO_DEVICES", "1")
        .env("WLR_RENDERER", "pixman")
        .env("XDG_RUNTIME_DIR", &runtime_dir)
        .env_remove("WAYLAND_DISPLAY")
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // Tied to the test's thread, which outlasts every use of the compositor.
    sway.child = Some(
        tie_to_this_thread(&mut command)
            .spawn()
            .expect("spawn sway"),
    );

    // wlroots picks the next free wayland-N name. Poll the runtime dir for
    // any non-lock socket file matching wayland-*.
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if let Ok(entries) = std::fs::read_dir(&runtime_dir) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if name.starts_with("wayland-") && !name.ends_with(".lock") {
                    sway.socket = name.to_string();
                    // SAFETY: this test binary only mutates env once before
                    // any hjkl-clipboard call. No other thread is reading
                    // env at this point.
                    unsafe {
                        // Were wayland not selected, the probe would go on to
                        // X11: leave it no display of the user's.
                        std::env::remove_var("DISPLAY");
                        std::env::remove_var("HJKL_CLIPBOARD");
                        std::env::set_var("XDG_RUNTIME_DIR", &runtime_dir);
                        std::env::set_var("WAYLAND_DISPLAY", &sway.socket);
                        // Simulate a genuine local desktop: clear any ambient
                        // SSH markers so the context-aware selector probes the
                        // native (wayland) backend instead of diverting to
                        // OSC 52 (which fires under an SSH session, e.g. when
                        // the test runner itself is remote).
                        std::env::remove_var("SSH_TTY");
                        std::env::remove_var("SSH_CONNECTION");
                        std::env::remove_var("SSH_CLIENT");
                    }
                    // Give sway a beat to finish wiring up globals after
                    // the socket appears.
                    std::thread::sleep(Duration::from_millis(150));
                    return Some(sway);
                }
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }

    panic!("sway socket did not appear in {runtime_dir:?} within 5 s");
}

/// Sway exposes `ext_data_control_manager_v1`; verify our backend selects
/// wayland (not the OSC52 fallback) and the bind handshake completes
/// cleanly. Set/get roundtrip against a self-served selection is tracked
/// separately — it requires the bg thread to drain post-bind events
/// before serving the offer back to ourselves.
#[test]
fn sway_headless_wayland_backend_selected() {
    let Some(sway) = spawn_sway() else {
        return;
    };
    eprintln!("connected to sway socket: {}", sway.socket);

    let cb = Clipboard::new().expect("Clipboard::new against sway headless");
    assert_eq!(
        cb.backend_name(),
        "wayland",
        "expected wayland backend, got {}",
        cb.backend_name()
    );
    // `Clipboard::new` only opens the connection in the calling thread; the
    // bind handshake runs in the bg thread, so an op that returns Ok is what
    // shows the handshake completed.
    cb.set(Selection::Clipboard, MimeType::Text, b"sway")
        .expect("set must succeed after the bind handshake");
}
