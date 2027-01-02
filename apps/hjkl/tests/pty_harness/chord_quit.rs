//! A quit from a binding that runs when its chord times out.

use super::harness::TerminalSession;
use std::time::Duration;

/// `Q` also starts `QQ`, so it runs only once the chord times out, and no
/// further input brings the event loop round.
#[test]
fn a_quit_run_by_a_chord_timeout_exits_at_once() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = dir.path().join("a.txt");
    std::fs::write(&file, "one\ntwo\n").expect("seed file");
    let mut session = TerminalSession::spawn_in_dir_with_file_config_args(
        dir.path(),
        &file,
        "[editor]\nchord_timeout_ms = 500\n[which_key]\nenabled = false\ndelay_ms = 100\n",
        &["-c", "nmap Q :q<CR>", "-c", "nmap QQ j"],
    );
    session.keys("Q");
    let status = session
        .wait_exit(Duration::from_secs(10))
        .expect("hjkl is still running after the chord timed out");
    assert!(status.success(), "{status:?}");
}
