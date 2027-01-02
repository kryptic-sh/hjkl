//! Shared setup, settle and teardown for the non-TUI modes: no terminal, a
//! fixed headless viewport.
//!
//! `--headless`, `--embed` and `--nvim-api` drive an [`App`] with no terminal
//! attached. The startup checks, the fixed geometry and the settle/teardown
//! helpers they share live here, so the modes cannot drift apart.

use std::path::PathBuf;

use anyhow::Context;
use hjkl_engine::Host;

use crate::app::{
    App,
    STATUS_LINE_HEIGHT,
};
use crate::cli::Args;

/// Width of the fixed headless viewport, in cells: the 80 columns a headless
/// neovim reports.
const HEADLESS_WIDTH: u16 = 80;

/// Height of the fixed headless terminal, in rows; the view pane gets this
/// minus [`STATUS_LINE_HEIGHT`].
const HEADLESS_TERMINAL_HEIGHT: u16 = 24;

/// Refuse `--config`, `--clean` and a bad user config, then confine the
/// process to what its caller may do. Runs before any [`App`] is built.
pub fn prepare(args: &Args) -> anyhow::Result<()> {
    if args.clean || args.config.is_some() {
        anyhow::bail!("--config and --clean are unsupported outside TUI mode");
    }
    let (cfg, _) = hjkl_app::config::load().context("config error")?;
    use hjkl_config::Validate;
    cfg.validate().context("config validation")?;
    // Non-TUI modes may be driven by a remote/automated client, not the
    // local user. Disable shell-out unless explicitly opted in.
    if !args.allow_shell {
        hjkl_engine::policy::disable_shell();
    }
    // The RPC server modes take file paths from that same untrusted caller,
    // so confine `:w`/`:e`/`:r` to the working-directory subtree. Headless
    // (`-c` scripts) is local/user-driven, so it keeps full filesystem
    // access.
    if args.embed || args.nvim_api {
        hjkl_engine::policy::restrict_fs();
    }
    Ok(())
}

/// Seed `app`'s focused window viewport to the fixed headless geometry.
///
/// `make_view_editor` seeds every later window/split from the focused
/// window's current dims rather than probing a terminal that does not exist,
/// so setting it once here is enough for the whole session.
pub fn seed_viewport(app: &mut App) {
    let height = HEADLESS_TERMINAL_HEIGHT.saturating_sub(STATUS_LINE_HEIGHT);
    let vp = app.active_editor_mut().host_mut().viewport_mut();
    vp.width = HEADLESS_WIDTH;
    vp.height = height;
}

/// Build the non-interactive [`App`] for `--headless` and `--embed` script
/// mode: bundled config defaults, no swap files, no cross-session
/// cursor/undo state, and the fixed headless viewport.
pub fn build_script_app(filename: Option<PathBuf>) -> anyhow::Result<App> {
    let mut app = App::new_script(filename)?;
    seed_viewport(&mut app);
    Ok(app)
}

/// Reconcile the window editors with their slots and flush a pending syntax
/// recompute — the settle the RPC modes run after a call.
pub fn settle(app: &mut App) {
    app.reconcile_window_editors();
    if app.pending_recompute {
        app.pending_recompute = false;
        app.recompute_and_install();
    }
}

/// Tear down a non-TUI [`App`] on its way out: clean up swap files, then stop
/// any attached language server.
pub fn teardown(app: &mut App) {
    app.cleanup_swaps_on_exit();
    app.shutdown();
}
