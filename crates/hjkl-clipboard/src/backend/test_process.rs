//! Helper processes that do not outlive the tests that started them.
//!
//! Also compiled into `tests/wayland_sway.rs` and `tests/probe_fallthrough.rs`.

use std::io;
use std::os::unix::process::CommandExt;
use std::process::{
    Child,
    Command,
};

/// Set on a test binary that a test starts again as its own child, so that the
/// `#[ignore]`d test meant for it does nothing when run by hand.
#[allow(dead_code, reason = "not every binary that includes this file uses it")]
pub const CHILD_MARKER: &str = "HJKL_TEST_CHILD";

/// Have the kernel send `command`'s child SIGTERM when the thread that spawns
/// it ends, however it ends (SIGKILL of the process included), and give the
/// child no descriptor beyond its standard three.
///
/// Spawn from a thread that lasts as long as the child is wanted. The signal is
/// not kept by a process the child forks in turn, nor across the exec of a
/// set-user-ID or set-group-ID program or one with file capabilities.
pub fn tie_to_this_thread(command: &mut Command) -> &mut Command {
    // SAFETY: getpid has no preconditions.
    let parent = unsafe { libc::getpid() };
    let hook = move || {
        // SAFETY: PR_SET_PDEATHSIG takes a signal number and reads no memory.
        if unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM as libc::c_ulong) } == -1 {
            return Err(io::Error::last_os_error());
        }
        // A parent that died before the call above sends no signal.
        // SAFETY: getppid has no preconditions.
        if unsafe { libc::getppid() } != parent {
            return Err(io::Error::from_raw_os_error(libc::ESRCH));
        }
        // A test runner's descriptors (a job lock, say) stay open for as long
        // as anything holds them. Marked close-on-exec, not closed, because std
        // reports a failed exec over one of its own. The result is ignored:
        // kernels before 5.11 refuse the flag, and the child then inherits.
        // SAFETY: close_range takes three integers and reads no memory.
        unsafe {
            libc::syscall(
                libc::SYS_close_range,
                3 as libc::c_uint,
                libc::c_uint::MAX,
                libc::CLOSE_RANGE_CLOEXEC,
            )
        };
        Ok(())
    };
    // SAFETY: the hook runs between fork and exec and makes only
    // async-signal-safe calls; it allocates and locks nothing.
    unsafe { command.pre_exec(hook) }
}

/// A child that is killed and reaped when dropped, a panic included.
#[allow(dead_code, reason = "not every binary that includes this file uses it")]
pub struct Reaped(pub Child);

impl Drop for Reaped {
    fn drop(&mut self) {
        // Nothing to do about either failure: the child has already gone.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
