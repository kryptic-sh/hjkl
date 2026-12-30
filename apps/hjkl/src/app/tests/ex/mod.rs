//! App-level ex-command, buffer, disk-change, swap, and host integration tests.

use super::*;

mod anvil;
mod bar;
mod buffers;
mod colorscheme;
mod command_table;
mod disk_changes;
mod eol;
mod expansion;
mod host_cmds;
mod loclist;
mod needs;
mod needs_walk;
mod quit;
mod registers;
mod settle;
mod substitute;
mod swap_recovery;
mod write_edit;

/// Open an app on a temp file seeded with `content`; returns (app, tempdir).
/// The tempdir must outlive the app (kept by the caller).
fn app_with_file(content: &str) -> (App, tempfile::TempDir) {
    let td = tempfile::tempdir().unwrap();
    let path = td.path().join("sed_compat.txt");
    std::fs::write(&path, content).unwrap();
    let mut app = App::new(Some(path), false, None, None).unwrap();
    seed_buffer(&mut app, content);
    (app, td)
}
