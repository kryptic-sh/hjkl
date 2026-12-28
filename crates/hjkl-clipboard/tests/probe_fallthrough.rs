//! Where `Clipboard::new` ends up on Linux when there is no Wayland compositor.
//!
//! Each probe runs in a child process with an environment of its own, so it
//! reaches nothing of the user's and leaves no cached backend behind.

#![cfg(target_os = "linux")]

#[path = "../src/backend/test_process.rs"]
mod test_process;
#[path = "../src/backend/x11_test_server.rs"]
mod x11_test_server;

use std::process::Command;

use hjkl_clipboard::backend::x11_backend::X11Backend;
use hjkl_clipboard::{
    Clipboard,
    ClipboardError,
};
use test_process::{
    CHILD_MARKER,
    tie_to_this_thread,
};

/// The backend a fresh process picks with `display` as its only display, or
/// `None`, with a `SKIP` line, where libxcb is missing.
fn probed(display: Option<&str>) -> Option<String> {
    let mut command = Command::new(std::env::current_exe().expect("current_exe"));
    command.args(["--exact", "report_backend", "--ignored", "--nocapture"]);
    for name in [
        "DISPLAY",
        "WAYLAND_DISPLAY",
        "HJKL_CLIPBOARD",
        "SSH_TTY",
        "SSH_CONNECTION",
        "SSH_CLIENT",
    ] {
        command.env_remove(name);
    }
    command.env(CHILD_MARKER, "1");
    // Where an unset WAYLAND_DISPLAY looks for `wayland-0`.
    command.env("XDG_RUNTIME_DIR", "/nonexistent");
    if let Some(display) = display {
        command.env("DISPLAY", display);
    }
    let output = tie_to_this_thread(&mut command)
        .output()
        .expect("run the test binary");
    let stdout = String::from_utf8_lossy(&output.stdout);
    if stdout.contains("libxcb=missing") {
        eprintln!("SKIP: libxcb.so.1 not found");
        return None;
    }
    let backend = stdout
        .split_once("backend=")
        .and_then(|(_, rest)| rest.split_whitespace().next());
    Some(
        backend
            .unwrap_or_else(|| panic!("the child reported no backend: {stdout}"))
            .to_owned(),
    )
}

#[test]
fn without_wayland_the_probe_takes_x11() {
    let Some(display) = x11_test_server::display() else {
        return;
    };
    let Some(backend) = probed(Some(display)) else {
        return;
    };
    assert_eq!(backend, "x11");
}

#[test]
fn without_any_display_the_probe_takes_osc52() {
    assert_eq!(probed(None).as_deref(), Some("osc52"));
}

#[test]
#[ignore = "run by the tests above, in a child process"]
fn report_backend() {
    // Run by hand, the environment is the user's: probe nothing.
    if std::env::var_os(CHILD_MARKER).is_none() {
        return;
    }
    let cb = Clipboard::new().expect("Clipboard::new");
    println!("backend={}", cb.backend_name());
    // With a display named, only a missing library stops X11.
    if matches!(X11Backend::new(), Err(ClipboardError::LibNotFound)) {
        println!("libxcb=missing");
    }
}
