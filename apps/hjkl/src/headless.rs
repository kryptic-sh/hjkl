//! Script-mode runner for `hjkl --headless`. No TUI, no event loop.
//!
//! Opens each file in its own non-interactive [`App`] (no terminal, no swap
//! files, bundled config defaults), dispatches the `+cmd` / `-c` command
//! stream through `App::dispatch_ex_from` as [`Origin::Script`], and exits.
//! ratatui and the terminal are never initialised.
//!
//! The commands are the app's own: `|` splitting, `%` expansion, the command
//! table, the needs gates (shell, file, modifiable) and the save guards
//! (readonly E45, changed-on-disk or existing-file E13). This module only turns
//! each [`Outcome`] into stderr and the exit code.
//!
//! # No persistent state
//!
//! Headless runs read and write no cross-session state: no swap files and no
//! cursor store or undofiles. Script runs must leave the user's XDG state
//! alone.
//!
//! # No auto-write
//!
//! Like vim's `--headless` mode, hjkl does **not** auto-save buffers. You must
//! include an explicit write command (`:w`, `:wq`, `:x`) in your command
//! stream. Exiting without writing leaves the file on disk unchanged.
//!
//! # Exit codes
//!
//! - `0` — all commands completed without errors.
//! - `1` — at least one ex-command reported an error, or an I/O failure
//!   occurred while reading a file.
//!
//! # Command ordering
//!
//! All `-c CMD` commands are dispatched first (in flag order), then all `+cmd`
//! tokens (in argv order). Document this in your scripts if ordering matters.

use std::path::PathBuf;

use anyhow::Result;

use crate::app::{
    App,
    Origin,
};
use crate::printable;

/// Run in headless (script) mode.
///
/// `files` — list of files to edit in sequence. When empty, a single
/// anonymous scratch buffer is used (mirrors `nvim --headless` behaviour).
///
/// `commands` — ex commands to dispatch against each file (without the
/// leading `:`). `-c` commands are prepended by the caller; `+cmd` tokens
/// are appended.
///
/// Returns the desired process exit code: `0` on full success, `1` on any
/// ex-command error or I/O failure.
pub fn run(files: Vec<PathBuf>, commands: Vec<String>) -> Result<i32> {
    // Stdout carries command output here — keep the clipboard off so an OSC 52
    // fallback can't inject escapes into it (#264).
    crate::host::disable_clipboard_for_rpc();
    if files.is_empty() && commands.is_empty() {
        eprintln!("hjkl --headless: no commands or files; exiting");
        return Ok(0);
    }

    let targets: Vec<Option<PathBuf>> = if files.is_empty() {
        vec![None]
    } else {
        files.into_iter().map(Some).collect()
    };

    let mut exit_code = 0i32;
    // Session-shared banks (registers, global marks, last `:s`, abbrevs,
    // search, changelist): one App per file, but each later file adopts the
    // first file's banks so state set while processing one file is visible
    // while processing the next, as every window of the TUI's one App shares
    // them.
    let mut banks: Option<App> = None;

    for maybe_path in targets {
        let display_name = maybe_path
            .as_ref()
            .map_or_else(|| "<scratch>".to_string(), |p| p.display().to_string());

        let mut app = match crate::non_tty::build_script_app(maybe_path) {
            Ok(app) => app,
            Err(e) => {
                // The file cannot be read (a missing one opens as a new
                // buffer inside the App): the E484 message already names the
                // file, so report it without repeating the path and move on to
                // the next file.
                eprintln!("hjkl: {}", printable::message(&e.to_string()));
                exit_code = 1;
                continue;
            }
        };
        if let Some(prev) = &banks {
            app.share_banks_with(prev);
        }

        dispatch_commands(&mut app, &commands, &display_name, &mut exit_code);

        app.shutdown();
        app.cleanup_swaps_on_exit();
        banks.get_or_insert(app);
    }

    Ok(exit_code)
}

/// Dispatch every command against `app` for one file.
///
/// `Outcome.error` is printed as `hjkl: {display_name}: {msg}` and sets
/// `exit_code` to 1; the remaining commands still run (vim runs the later
/// `-c` flags after one fails). Success and info messages stay unprinted in
/// silent headless mode. An exit request (`:q`, `:wq`) ends this file's
/// command stream only — the caller moves on to the next file.
fn dispatch_commands(app: &mut App, commands: &[String], display_name: &str, exit_code: &mut i32) {
    for cmd in commands {
        // Strip an optional leading `:` so both `-c ':wq'` and `-c 'wq'`
        // work — matches the `+:cmd` / `+cmd` tolerance for `+` tokens.
        let cmd = cmd.strip_prefix(':').unwrap_or(cmd);
        let outcome = app.dispatch_ex_from(cmd, Origin::Script);
        if let Some(msg) = outcome.error_text() {
            eprintln!(
                "hjkl: {}: {}",
                printable::name(display_name),
                printable::message(msg)
            );
            *exit_code = 1;
        }
        if outcome.exit {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Host-owned `:set` tokens (`mouse`, `explorer.open`, endofline) are
    /// host state, not engine options — the engine rejects `explorer.open`
    /// as an unknown option. The app's `set` handler must consume them in a
    /// non-interactive App instead of letting them reach the engine.
    /// Regression for the extraction of `set_tokens`: before it, a
    /// `:set explorer.open=true` errored (exit 1) in headless mode.
    #[test]
    fn headless_consumes_host_set_tokens_as_noops() {
        let code = run(vec![], vec!["set mouse=a explorer.open=true".to_string()]).expect("run");
        assert_eq!(
            code, 0,
            "host-owned :set tokens must be no-ops in headless mode, not engine errors"
        );
    }

    /// A save through the App refuses (E13) a file that changed on disk after
    /// it was loaded, and the headless command loop reports it as exit 1
    /// without touching the changed file.
    #[test]
    fn changed_on_disk_is_refused_and_reported_as_exit_1() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("disk.txt");
        std::fs::write(&path, "original\n").unwrap();
        let mut app = crate::non_tty::build_script_app(Some(path.clone())).unwrap();
        std::fs::write(&path, "changed on disk by someone else\n").unwrap();

        let mut code = 0;
        dispatch_commands(&mut app, &[":w".to_string()], "disk.txt", &mut code);

        assert_eq!(code, 1, "the refused write must set exit code 1");
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "changed on disk by someone else\n",
            "the refused write must leave the disk file alone"
        );
    }

    /// Regression (audit R2, fix 4): `--headless a b …` runs one App per
    /// file, but a register set while processing one file must be visible
    /// while processing the next. Each later file's App adopts the first
    /// file's session banks, exactly as `run` wires them.
    #[test]
    fn shared_banks_carry_a_yank_between_files() {
        let dir = tempfile::tempdir().unwrap();
        let a_path = dir.path().join("a.txt");
        let b_path = dir.path().join("b.txt");
        std::fs::write(&a_path, "hello from file a\n").unwrap();
        std::fs::write(&b_path, "line already in file b\n").unwrap();

        // "File A": yank its only line into the unnamed register.
        let mut app_a = crate::non_tty::build_script_app(Some(a_path)).unwrap();
        app_a.dispatch_ex_from("normal yy", Origin::Script);

        // "File B": a separate App (as `run` builds per file), adopting A's
        // banks. Paste with no yank of its own first.
        let mut app_b = crate::non_tty::build_script_app(Some(b_path)).unwrap();
        app_b.share_banks_with(&app_a);
        app_b.dispatch_ex_from("normal p", Origin::Script);

        let content_b = app_b.active_editor().buffer().content_joined();
        assert!(
            content_b.contains("hello from file a"),
            "pasting in file B's App must see the yank from file A's App when \
             its banks are shared (mirrors --headless processing file A, then \
             file B); got: {content_b:?}"
        );
    }

    /// Sanity check for the regression test above: WITHOUT sharing the banks,
    /// the same paste must NOT see the other App's yank — proving the
    /// assertion above actually exercises bank-sharing and isn't trivially
    /// true.
    #[test]
    fn unshared_apps_do_not_carry_a_yank_across() {
        let dir = tempfile::tempdir().unwrap();
        let a_path = dir.path().join("a.txt");
        let b_path = dir.path().join("b.txt");
        std::fs::write(&a_path, "hello from file a\n").unwrap();
        std::fs::write(&b_path, "line already in file b\n").unwrap();

        let mut app_a = crate::non_tty::build_script_app(Some(a_path)).unwrap();
        app_a.dispatch_ex_from("normal yy", Origin::Script);

        let mut app_b = crate::non_tty::build_script_app(Some(b_path)).unwrap();
        app_b.dispatch_ex_from("normal p", Origin::Script);

        let content_b = app_b.active_editor().buffer().content_joined();
        assert!(
            !content_b.contains("hello from file a"),
            "Apps with independent (non-shared) registers must not see each \
             other's yanks; got: {content_b:?}"
        );
    }
}
