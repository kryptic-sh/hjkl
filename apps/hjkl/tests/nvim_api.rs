//! Integration tests for `hjkl --nvim-api` msgpack-rpc server mode.
//!
//! Each test spawns the binary, connects nvim-rs as a client, drives it with
//! nvim-compatible method calls, and asserts on the resulting state.

use async_trait::async_trait;
use nvim_rs::{
    Handler,
    Neovim,
    Value,
    compat::tokio::Compat,
    create::tokio as create,
};
use tokio::process::{
    ChildStdin,
    Command,
};

mod common;

// ── Noop handler (we never receive incoming requests from hjkl) ───────────────

#[derive(Clone)]
struct NoopHandler;

#[async_trait]
impl Handler for NoopHandler {
    type Writer = Compat<ChildStdin>;
}

// ── spawn helper ──────────────────────────────────────────────────────────────

async fn spawn_hjkl_nvim_api() -> anyhow::Result<(
    Neovim<Compat<ChildStdin>>,
    tokio::task::JoinHandle<Result<(), Box<nvim_rs::error::LoopError>>>,
    tokio::process::Child,
)> {
    let mut cmd = Command::from(common::hjkl());
    cmd.arg("--nvim-api");
    let (nvim, io_handle, child) = create::new_child_cmd(&mut cmd, NoopHandler).await?;
    Ok((nvim, io_handle, child))
}

// ── tests ─────────────────────────────────────────────────────────────────────

/// Round-trip: set_lines(["hello"]) → get_lines() == ["hello"]
#[tokio::test(flavor = "multi_thread")]
async fn nvim_api_set_get_lines_roundtrip() {
    let (nvim, _io, mut child) = spawn_hjkl_nvim_api().await.expect("spawn hjkl --nvim-api");

    let buf = nvim.get_current_buf().await.expect("get_current_buf");
    buf.set_lines(0, -1, false, vec!["hello".to_string()])
        .await
        .expect("set_lines");

    let lines = buf.get_lines(0, -1, false).await.expect("get_lines");
    assert_eq!(lines, vec!["hello"], "round-trip lines mismatch: {lines:?}");

    let _ = nvim.command("qa!").await;
    let _ = child.wait().await;
}

/// Input: nvim_input("iworld<Esc>") → buffer contains "world"
#[tokio::test(flavor = "multi_thread")]
async fn nvim_api_input_inserts_text() {
    let (nvim, _io, mut child) = spawn_hjkl_nvim_api().await.expect("spawn hjkl --nvim-api");

    let buf = nvim.get_current_buf().await.expect("get_current_buf");
    nvim.input("iworld<Esc>").await.expect("nvim_input");

    // Sync barrier.
    let _ = nvim.command("echo 1").await;

    let lines = buf.get_lines(0, -1, false).await.expect("get_lines");
    assert_eq!(
        lines,
        vec!["world"],
        "buffer after input mismatch: {lines:?}"
    );

    let _ = nvim.command("qa!").await;
    let _ = child.wait().await;
}

/// Ex command: nvim_command(":%s/foo/bar/g") on buffer "foo" → "bar"
#[tokio::test(flavor = "multi_thread")]
async fn nvim_api_command_substitute() {
    let (nvim, _io, mut child) = spawn_hjkl_nvim_api().await.expect("spawn hjkl --nvim-api");

    let buf = nvim.get_current_buf().await.expect("get_current_buf");
    buf.set_lines(0, -1, false, vec!["foo".to_string()])
        .await
        .expect("set_lines");

    nvim.command(":%s/foo/bar/g").await.expect("nvim_command");

    let lines = buf.get_lines(0, -1, false).await.expect("get_lines");
    assert_eq!(
        lines,
        vec!["bar"],
        "buffer after substitute mismatch: {lines:?}"
    );

    let _ = nvim.command("qa!").await;
    let _ = child.wait().await;
}

/// Cursor: set_cursor((1,2)) → get_cursor() == (1,2) (1-based row)
#[tokio::test(flavor = "multi_thread")]
async fn nvim_api_cursor_roundtrip() {
    let (nvim, _io, mut child) = spawn_hjkl_nvim_api().await.expect("spawn hjkl --nvim-api");

    let buf = nvim.get_current_buf().await.expect("get_current_buf");
    buf.set_lines(0, -1, false, vec!["hello world".to_string()])
        .await
        .expect("set_lines");

    let win = nvim.get_current_win().await.expect("get_current_win");
    win.set_cursor((1, 2)).await.expect("set_cursor");

    let (row, col) = win.get_cursor().await.expect("get_cursor");
    assert_eq!(row, 1, "cursor row should be 1, got {row}");
    assert_eq!(col, 2, "cursor col should be 2, got {col}");

    let _ = nvim.command("qa!").await;
    let _ = child.wait().await;
}

/// Mode: after nvim_input("i") → get_mode().mode == "i"
#[tokio::test(flavor = "multi_thread")]
async fn nvim_api_mode_transitions() {
    let (nvim, _io, mut child) = spawn_hjkl_nvim_api().await.expect("spawn hjkl --nvim-api");

    // Initial mode should be normal ("n").
    let pairs = nvim.get_mode().await.expect("get_mode initial");
    let mode = pairs
        .into_iter()
        .find_map(|(k, v)| {
            if k == Value::from("mode") {
                v.as_str().map(str::to_owned)
            } else {
                None
            }
        })
        .unwrap_or_default();
    assert_eq!(mode, "n", "initial mode should be 'n', got: {mode:?}");

    // Enter insert mode.
    nvim.input("i").await.expect("nvim_input 'i'");

    let pairs = nvim.get_mode().await.expect("get_mode after i");
    let mode = pairs
        .into_iter()
        .find_map(|(k, v)| {
            if k == Value::from("mode") {
                v.as_str().map(str::to_owned)
            } else {
                None
            }
        })
        .unwrap_or_default();
    assert_eq!(mode, "i", "mode after 'i' should be 'i', got: {mode:?}");

    let _ = child.kill().await;
    let _ = child.wait().await;
}

// ── filesystem policy (RPC confinement) ──────────────────────────────────────

/// Spawn `hjkl --nvim-api` with the given directory as its working directory —
/// the FS policy confines `:e`/`:w`/`:r` to that subtree, so the child must
/// start there.
async fn spawn_hjkl_nvim_api_in(
    dir: &std::path::Path,
) -> anyhow::Result<(
    Neovim<Compat<ChildStdin>>,
    tokio::task::JoinHandle<Result<(), Box<nvim_rs::error::LoopError>>>,
    tokio::process::Child,
)> {
    let mut cmd = Command::from(common::hjkl());
    cmd.arg("--nvim-api");
    cmd.current_dir(dir);
    let (nvim, io_handle, child) = create::new_child_cmd(&mut cmd, NoopHandler).await?;
    Ok((nvim, io_handle, child))
}

/// Spawn `hjkl --nvim-api` with `XDG_DATA_HOME` / `XDG_CACHE_HOME` pointed at
/// the given dirs, so the anvil store resolves inside the test's tempdir
/// instead of the developer's real home.
async fn spawn_hjkl_nvim_api_with_xdg(
    data_home: &std::path::Path,
    cache_home: &std::path::Path,
) -> anyhow::Result<(
    Neovim<Compat<ChildStdin>>,
    tokio::task::JoinHandle<Result<(), Box<nvim_rs::error::LoopError>>>,
    tokio::process::Child,
)> {
    let mut cmd = Command::from(common::hjkl());
    cmd.arg("--nvim-api");
    cmd.env("XDG_DATA_HOME", data_home);
    cmd.env("XDG_CACHE_HOME", cache_home);
    let (nvim, io_handle, child) = create::new_child_cmd(&mut cmd, NoopHandler).await?;
    Ok((nvim, io_handle, child))
}

/// Spawn `hjkl --nvim-api` with the given directory as its working directory
/// and `HJKL_RPC_READ_CAP` set — the RPC read cap becomes `cap` bytes, so the
/// over-cap refusal path is exercised without multi-GB fixtures.
async fn spawn_hjkl_nvim_api_capped(
    dir: &std::path::Path,
    cap: u64,
) -> anyhow::Result<(
    Neovim<Compat<ChildStdin>>,
    tokio::task::JoinHandle<Result<(), Box<nvim_rs::error::LoopError>>>,
    tokio::process::Child,
)> {
    let mut cmd = Command::from(common::hjkl());
    cmd.arg("--nvim-api");
    cmd.current_dir(dir);
    cmd.env("HJKL_RPC_READ_CAP", cap.to_string());
    let (nvim, io_handle, child) = create::new_child_cmd(&mut cmd, NoopHandler).await?;
    Ok((nvim, io_handle, child))
}

/// FS policy in `--nvim-api` mode: `:e` of an absolute path outside the
/// working directory must be refused — the file's content must never reach the
/// buffer, and the command reports the refusal as an RPC error — while a
/// relative path inside the working directory still opens.
/// Pins the `do_edit` confinement gate.
#[tokio::test(flavor = "multi_thread")]
async fn nvim_api_edit_is_confined_to_cwd() {
    let td = tempfile::tempdir().expect("tempdir");
    std::fs::write(td.path().join("ok.txt"), "inside line\n").expect("write ok.txt");
    // A guaranteed-existing file OUTSIDE the working directory, with known
    // content, so the negative assertion does not depend on the host's
    // filesystem layout.
    let outside = tempfile::tempdir().expect("outside tempdir");
    let secret_path = outside.path().join("secret.txt");
    std::fs::write(&secret_path, "TOP SECRET\n").expect("write secret");

    let (nvim, _io, mut child) = spawn_hjkl_nvim_api_in(td.path())
        .await
        .expect("spawn hjkl --nvim-api");

    // Negative: absolute path outside cwd → refused, buffer untouched.
    let buf = nvim.get_current_buf().await.expect("get_current_buf");
    let before = buf.get_lines(0, -1, false).await.expect("get_lines before");
    expect_command_error(&nvim, &format!(":e {}", secret_path.display())).await;
    let buf = nvim
        .get_current_buf()
        .await
        .expect("get_current_buf after refused :e");
    let after = buf.get_lines(0, -1, false).await.expect("get_lines after");
    assert_eq!(
        before, after,
        "refused :e must leave the buffer untouched, got: {after:?}"
    );
    assert!(
        !after.iter().any(|l| l.contains("TOP SECRET")),
        "refused :e leaked outside content into the buffer: {after:?}"
    );

    // Positive: relative path inside cwd still opens — confinement must not
    // become a blanket refusal.
    nvim.command(":e ok.txt")
        .await
        .expect("nvim_command :e ok.txt");
    let buf = nvim
        .get_current_buf()
        .await
        .expect("get_current_buf after :e ok.txt");
    let lines = buf.get_lines(0, -1, false).await.expect("get_lines ok.txt");
    assert_eq!(
        lines,
        vec!["inside line"],
        "confinement became a blanket refusal: {lines:?}"
    );

    let _ = nvim.command("qa!").await;
    let _ = child.wait().await;
}

/// Read-side confinement: a buffer RENAMED via `nvim_buf_set_name` to an
/// absolute path outside the working directory must not be readable back
/// through a bare `:e` reload. The renamed filename is stored verbatim and
/// `do_edit`'s no-arg path (`reload_current`) skips the `:e <path>` gate, so
/// the read itself must be policy-checked. The refusal is reported as an RPC
/// error and observable in the buffer. Also pins the no-regression side:
/// reloading a file opened inside the cwd — whose stored filename is the
/// RESOLVED absolute path, which the lexical `check_fs_path` alone would
/// refuse — must still work.
#[tokio::test(flavor = "multi_thread")]
async fn nvim_api_bare_e_reload_of_renamed_outside_path_is_refused() {
    let td = tempfile::tempdir().expect("tempdir");
    std::fs::write(td.path().join("ok.txt"), "inside line\n").expect("write ok.txt");
    let outside = tempfile::tempdir().expect("outside tempdir");
    let secret_path = outside.path().join("secret.txt");
    std::fs::write(&secret_path, "TOP SECRET\n").expect("write secret");

    let (nvim, _io, mut child) = spawn_hjkl_nvim_api_in(td.path())
        .await
        .expect("spawn hjkl --nvim-api");

    // Positive control: open a file inside the cwd, then bare-`:e` reload it.
    // `:e ok.txt` stores the resolved absolute path as the slot filename, so a
    // working reload here proves the gate isn't a blanket absolute-path refusal.
    nvim.command(":e ok.txt")
        .await
        .expect("nvim_command :e ok.txt");
    let buf = nvim
        .get_current_buf()
        .await
        .expect("get_current_buf after :e ok.txt");
    nvim.command("e")
        .await
        .expect("nvim_command e (legit reload)");
    let lines = buf
        .get_lines(0, -1, false)
        .await
        .expect("get_lines after legit reload");
    assert_eq!(
        lines,
        vec!["inside line"],
        "legit bare :e reload of an inside file must still work: {lines:?}"
    );

    // Attack: rename the buffer to an absolute path outside the cwd.
    buf.set_name(secret_path.to_str().unwrap())
        .await
        .expect("nvim_buf_set_name outside cwd");
    let before = buf
        .get_lines(0, -1, false)
        .await
        .expect("get_lines before attack :e");

    expect_command_error(&nvim, "e").await;
    let after = buf
        .get_lines(0, -1, false)
        .await
        .expect("get_lines after attack :e");
    assert_eq!(
        before, after,
        "refused :e reload must leave the buffer untouched, got: {after:?}"
    );
    assert!(
        !after.iter().any(|l| l.contains("TOP SECRET")),
        "bare :e reload leaked the renamed outside path into the buffer: {after:?}"
    );

    let _ = nvim.command("qa!").await;
    let _ = child.wait().await;
}

/// Same read-side gap via `:checktime`: `checktime_slot`'s autoreload reads the
/// slot filename with no policy check, so a buffer renamed outside the cwd
/// would be auto-reloaded from the outside file. Pins the checktime half.
#[tokio::test(flavor = "multi_thread")]
async fn nvim_api_checktime_autoreload_of_renamed_outside_path_is_refused() {
    let td = tempfile::tempdir().expect("tempdir");
    std::fs::write(td.path().join("ok.txt"), "inside line\n").expect("write ok.txt");
    let outside = tempfile::tempdir().expect("outside tempdir");
    let secret_path = outside.path().join("secret.txt");
    std::fs::write(&secret_path, "TOP SECRET\n").expect("write secret");

    let (nvim, _io, mut child) = spawn_hjkl_nvim_api_in(td.path())
        .await
        .expect("spawn hjkl --nvim-api");

    nvim.command(":e ok.txt")
        .await
        .expect("nvim_command :e ok.txt");
    let buf = nvim
        .get_current_buf()
        .await
        .expect("get_current_buf after :e ok.txt");
    let before = buf
        .get_lines(0, -1, false)
        .await
        .expect("get_lines before rename");
    assert_eq!(before, vec!["inside line"], "precondition: {before:?}");

    // Rename to an absolute path outside the cwd, then let `:checktime` try to
    // autoreload it.
    buf.set_name(secret_path.to_str().unwrap())
        .await
        .expect("nvim_buf_set_name outside cwd");
    expect_command_error(&nvim, "checktime").await;
    let after = buf
        .get_lines(0, -1, false)
        .await
        .expect("get_lines after checktime");
    assert_eq!(
        before, after,
        "refused :checktime must leave the buffer untouched, got: {after:?}"
    );
    assert!(
        !after.iter().any(|l| l.contains("TOP SECRET")),
        ":checktime autoreload leaked the renamed outside path into the buffer: {after:?}"
    );

    let _ = nvim.command("qa!").await;
    let _ = child.wait().await;
}

/// Same read-side gap via `:DiffOrig`: `diff_orig` reads the active slot's
/// on-disk file to build the diff split, so a buffer RENAMED via
/// `nvim_buf_set_name` to an absolute path outside the working directory must
/// not have the outside file's bytes surfaced in the split. Pins the
/// `diff_orig` half — pre-fix the outside content IS observable in the new
/// diff window's buffer (and the window count grows); post-fix the command is
/// refused before the read and neither happens.
#[tokio::test(flavor = "multi_thread")]
async fn nvim_api_difforig_of_renamed_outside_path_is_refused() {
    let td = tempfile::tempdir().expect("tempdir");
    std::fs::write(td.path().join("ok.txt"), "inside line\n").expect("write ok.txt");
    let outside = tempfile::tempdir().expect("outside tempdir");
    let secret_path = outside.path().join("secret.txt");
    std::fs::write(&secret_path, "TOP SECRET\n").expect("write secret");

    let (nvim, _io, mut child) = spawn_hjkl_nvim_api_in(td.path())
        .await
        .expect("spawn hjkl --nvim-api");

    nvim.command(":e ok.txt")
        .await
        .expect("nvim_command :e ok.txt");
    let buf = nvim
        .get_current_buf()
        .await
        .expect("get_current_buf after :e ok.txt");

    // Attack: rename the buffer to an absolute path outside the cwd, then
    // `:DiffOrig` — pre-fix the split diffs against the outside file's bytes.
    buf.set_name(secret_path.to_str().unwrap())
        .await
        .expect("nvim_buf_set_name outside cwd");
    let before = nvim.list_wins().await.expect("list_wins before");

    expect_command_error(&nvim, "DiffOrig").await;
    let after = nvim.list_wins().await.expect("list_wins after");
    // Strongest property first: the outside file's bytes must never be
    // observable in any window's buffer.
    for win in &after {
        let win_buf = win.get_buf().await.expect("nvim_win_get_buf");
        let lines = win_buf
            .get_lines(0, -1, false)
            .await
            .expect("get_lines for window");
        assert!(
            !lines.iter().any(|l| l.contains("TOP SECRET")),
            ":DiffOrig leaked the renamed outside path into a window buffer: {lines:?}"
        );
    }
    assert_eq!(
        before.len(),
        after.len(),
        "refused :DiffOrig must not open a split: before={} after={}",
        before.len(),
        after.len()
    );

    let _ = nvim.command("qa!").await;
    let _ = child.wait().await;
}

/// `:e` through a symlink pointing outside the working directory must be
/// refused — pins the `resolve_under` half of the confinement, which
/// `check_fs_path` alone cannot provide (`escape/secret.txt` is all `Normal`
/// components and passes the lexical check).
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn nvim_api_edit_through_symlink_escape_is_refused() {
    let td = tempfile::tempdir().expect("tempdir");
    let outside = tempfile::tempdir().expect("outside tempdir");
    std::fs::write(outside.path().join("secret.txt"), "TOP SECRET\n").expect("write secret");
    std::os::unix::fs::symlink(outside.path(), td.path().join("escape")).expect("symlink");

    let (nvim, _io, mut child) = spawn_hjkl_nvim_api_in(td.path())
        .await
        .expect("spawn hjkl --nvim-api");

    let _buf = nvim.get_current_buf().await.expect("get_current_buf");
    expect_command_error(&nvim, ":e escape/secret.txt").await;
    let buf = nvim
        .get_current_buf()
        .await
        .expect("get_current_buf after refused :e");
    let lines = buf.get_lines(0, -1, false).await.expect("get_lines");
    assert!(
        !lines.iter().any(|l| l.contains("TOP SECRET")),
        ":e through a symlink escape leaked content into the buffer: {lines:?}"
    );

    let _ = nvim.command("qa!").await;
    let _ = child.wait().await;
}

/// `:Anvil install` is gated on the shell policy in `--nvim-api` mode: the
/// install pipeline downloads archives and runs package-manager build scripts
/// (`cargo`/`npm`/`pip`/`go`), so an untrusted RPC client must not be able to
/// trigger it without `--allow-shell`. The command reports the refusal as an
/// RPC error and the observable is on disk: `install_blocking`'s first
/// I/O is `create_dir_all` on `<data>/anvil/packages` and
/// `<data>/anvil/checksums`, then the staging dir under `<cache>/anvil` — all
/// before any network fetch. None of those may appear. (Startup does create
/// `<data>/anvil/bin` via the PATH prepend, so the assertion is on the
/// install-specific dirs, not the whole store; the `bin` dir's presence is
/// what proves the child honored the injected XDG roots.) Picks
/// `rust-analyzer` — a real Github-method tool from the embedded registry — so
/// the install WOULD start if the gate were missing; the poll only waits for
/// the pre-fix directory creation, never for the download to finish.
#[tokio::test(flavor = "multi_thread")]
async fn nvim_api_anvil_install_is_refused_without_allow_shell() {
    let td = tempfile::tempdir().expect("tempdir");
    let data_home = td.path().join("data");
    let cache_home = td.path().join("cache");

    let (nvim, _io, mut child) = spawn_hjkl_nvim_api_with_xdg(&data_home, &cache_home)
        .await
        .expect("spawn hjkl --nvim-api");

    // The child's startup PATH-prepend creates `<data>/anvil/bin`; its
    // presence confirms the child resolved XDG to our tempdir, so an install
    // that DID happen would land here (and be caught), not in the real store.
    let bin_dir = data_home.join("anvil").join("bin");
    let deadline = tokio::time::Instant::now() + tokio::time::Duration::from_secs(5);
    while !bin_dir.exists() && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(tokio::time::Duration::from_millis(50)).await;
    }
    assert!(
        bin_dir.exists(),
        "child never resolved XDG_DATA_HOME={} — test setup broken",
        data_home.display()
    );

    expect_command_error(&nvim, "Anvil install rust-analyzer").await;

    // Poll for the pre-fix markers: an install that started creates these
    // dirs within milliseconds of the command returning (they are created
    // before the first network byte). Post-fix they must never appear.
    let packages_dir = data_home.join("anvil").join("packages");
    let checksums_dir = data_home.join("anvil").join("checksums");
    let cache_dir = cache_home.join("anvil");
    let mut saw_install = false;
    let deadline = tokio::time::Instant::now() + tokio::time::Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline {
        if packages_dir.exists() || checksums_dir.exists() || cache_dir.exists() {
            saw_install = true;
            break;
        }
        tokio::time::sleep(tokio::time::Duration::from_millis(50)).await;
    }
    assert!(
        !saw_install,
        "Anvil install started despite the shell policy: packages={} checksums={} cache={}",
        packages_dir.exists(),
        checksums_dir.exists(),
        cache_dir.exists()
    );
    assert!(
        !packages_dir.exists(),
        "anvil packages dir must not be created after a refused install"
    );
    assert!(
        !checksums_dir.exists(),
        "anvil checksums dir must not be created after a refused install"
    );
    assert!(
        !cache_dir.exists(),
        "anvil cache dir must not be created after a refused install"
    );

    let _ = nvim.command("qa!").await;
    let _ = child.wait().await;
}

/// The needs gate refuses shell and file needs before the handler, with the
/// exact messages the handlers printed, and checks shell before file: `:Anvil`
/// keeps its E:-prefixed plugin-manager message, `:rg` and the git hunk
/// commands print the shared shell-out message, and `:GitDiff` (file only)
/// prints the outside-cwd refusal.
#[tokio::test(flavor = "multi_thread")]
async fn nvim_api_needs_gate_refuses_shell_and_file_needs() {
    let (root, outside) = root_and_outside();
    let secret_path = outside.path().join("secret.txt");

    let (nvim, _io, mut child) = spawn_hjkl_nvim_api_in(root.path())
        .await
        .expect("spawn hjkl --nvim-api");

    let err = nvim
        .command("Anvil update")
        .await
        .expect_err(":Anvil must be refused without --allow-shell");
    assert_eq!(
        command_error_message(*err),
        "E: shell commands are disabled in this mode (pass --allow-shell to enable)"
    );

    let err = nvim
        .command("rg needle")
        .await
        .expect_err(":rg must be refused without --allow-shell");
    assert_eq!(
        command_error_message(*err),
        "shell-out is disabled (--embed / --nvim-api / --headless without --allow-shell)"
    );

    // Rename the buffer outside the cwd: the git hunk commands declare both
    // shell and file, and the gate checks shell first.
    nvim.command(":e ok.txt").await.expect(":e ok.txt");
    let buf = nvim.get_current_buf().await.expect("get_current_buf");
    buf.set_name(secret_path.to_str().unwrap())
        .await
        .expect("nvim_buf_set_name outside cwd");

    for cmd in ["GitStage", "GitUnstage", "GitRevert"] {
        let Err(err) = nvim.command(cmd).await else {
            panic!(":{cmd} must be refused");
        };
        assert_eq!(
            command_error_message(*err),
            "shell-out is disabled (--embed / --nvim-api / --headless without --allow-shell)",
            ":{cmd} must refuse at the shell check first"
        );
    }

    let err = nvim
        .command("GitDiff")
        .await
        .expect_err(":GitDiff must be refused for an outside-cwd buffer name");
    assert_eq!(
        command_error_message(*err),
        format!(
            "{}: path {} is outside the working directory (blocked in RPC mode)",
            secret_path.display(),
            secret_path.display()
        )
    );

    let _ = nvim.command("qa!").await;
    let _ = child.wait().await;
}

/// RPC read cap: a client that can grow a file in the working
/// directory past the cap must not force an equal-sized allocation by
/// reloading it. `:e <file>` on an already-open slot reloads through
/// `reload_current`, whose read is capped in `--nvim-api` mode — so the reload
/// is REFUSED (buffer untouched), not silently truncated and not loaded. The
/// refusal is reported as an RPC error and observable in the buffer. Also pins
/// the no-regression side: a file under the cap still opens fine.
#[tokio::test(flavor = "multi_thread")]
async fn nvim_api_reload_of_over_cap_file_is_refused() {
    let td = tempfile::tempdir().expect("tempdir");
    std::fs::write(td.path().join("ok.txt"), "inside line\n").expect("write ok.txt");

    let (nvim, _io, mut child) = spawn_hjkl_nvim_api_capped(td.path(), 1024)
        .await
        .expect("spawn hjkl --nvim-api with tiny read cap");

    // Happy path: a file under the cap still opens.
    nvim.command(":e ok.txt")
        .await
        .expect("nvim_command :e ok.txt");
    let buf = nvim
        .get_current_buf()
        .await
        .expect("get_current_buf after :e ok.txt");
    let lines = buf.get_lines(0, -1, false).await.expect("get_lines ok.txt");
    assert_eq!(
        lines,
        vec!["inside line"],
        "under-cap open must still work: {lines:?}"
    );

    // Attack: grow the file past the cap, then `:e ok.txt` again — the slot is
    // already open, so do_edit takes the reload path, which reads capped.
    std::fs::write(td.path().join("ok.txt"), "x".repeat(4096)).expect("grow ok.txt");
    let before = buf
        .get_lines(0, -1, false)
        .await
        .expect("get_lines before over-cap reload");
    expect_command_error(&nvim, ":e ok.txt").await;
    let buf = nvim
        .get_current_buf()
        .await
        .expect("get_current_buf after over-cap reload");
    let after = buf
        .get_lines(0, -1, false)
        .await
        .expect("get_lines after over-cap reload");
    assert_eq!(
        before, after,
        "over-cap reload must leave the buffer untouched, got: {after:?}"
    );
    let after_bytes: usize = after.iter().map(|l| l.len()).sum();
    assert!(
        after_bytes < 4096,
        "over-cap reload must not load the file, nor a truncated prefix of it: {after:?}"
    );

    let _ = nvim.command("qa!").await;
    let _ = child.wait().await;
}

/// The same cap through `:DiffOrig`: the diff split reads the active slot's
/// on-disk file, so an over-cap file must refuse the diff — no split opens —
/// instead of allocating its size into the diff computation.
#[tokio::test(flavor = "multi_thread")]
async fn nvim_api_difforig_of_over_cap_file_is_refused() {
    let td = tempfile::tempdir().expect("tempdir");
    std::fs::write(td.path().join("ok.txt"), "inside line\n").expect("write ok.txt");

    let (nvim, _io, mut child) = spawn_hjkl_nvim_api_capped(td.path(), 1024)
        .await
        .expect("spawn hjkl --nvim-api with tiny read cap");

    nvim.command(":e ok.txt")
        .await
        .expect("nvim_command :e ok.txt");
    let _buf = nvim
        .get_current_buf()
        .await
        .expect("get_current_buf after :e ok.txt");

    // Grow the on-disk file past the cap (the buffer keeps the small content).
    std::fs::write(td.path().join("ok.txt"), "x".repeat(4096)).expect("grow ok.txt");
    let before = nvim.list_wins().await.expect("list_wins before");

    expect_command_error(&nvim, "DiffOrig").await;
    let after = nvim.list_wins().await.expect("list_wins after");
    assert_eq!(
        before.len(),
        after.len(),
        "refused :DiffOrig must not open a split: before={} after={}",
        before.len(),
        after.len()
    );

    let _ = nvim.command("qa!").await;
    let _ = child.wait().await;
}

/// The same cap on a FRESH open: `:e big.txt` (never opened before) reads at
/// `build_slot`, which is capped in `--nvim-api` mode like the reload paths —
/// so an over-cap file is refused (E484 to the message bus) and the buffer
/// never receives the content, nor a truncated prefix of it.
#[tokio::test(flavor = "multi_thread")]
async fn nvim_api_fresh_open_of_over_cap_file_is_refused() {
    let td = tempfile::tempdir().expect("tempdir");
    // Only the over-cap file exists in the cwd — a fresh `:e` must hit
    // build_slot, not the already-open reload path.
    std::fs::write(td.path().join("big.txt"), "x".repeat(4096)).expect("write big.txt");

    let (nvim, _io, mut child) = spawn_hjkl_nvim_api_capped(td.path(), 1024)
        .await
        .expect("spawn hjkl --nvim-api with tiny read cap");

    let err = nvim
        .command(":e big.txt")
        .await
        .expect_err("over-cap fresh :e must return an RPC error");
    assert!(
        command_error_message(*err).contains("E484"),
        "over-cap fresh :e must report E484"
    );
    let buf = nvim
        .get_current_buf()
        .await
        .expect("get_current_buf after :e big.txt");
    let lines = buf
        .get_lines(0, -1, false)
        .await
        .expect("get_lines after over-cap fresh open");
    let loaded: usize = lines.iter().map(|l| l.len()).sum();
    assert!(
        loaded < 4096,
        "over-cap fresh open must not load the file, nor a truncated prefix: {lines:?}"
    );

    let _ = nvim.command("qa!").await;
    let _ = child.wait().await;
}

/// Text and line coordinate bounds use Neovim validation errors on the raw RPC wire.
#[tokio::test(flavor = "multi_thread")]
async fn nvim_api_coordinate_validation_errors() {
    let (nvim, _io, mut child) = spawn_hjkl_nvim_api().await.expect("spawn hjkl --nvim-api");
    let error = |result: Result<Value, Value>, message: &str| {
        assert_eq!(
            result.expect_err("expected RPC error"),
            Value::Array(vec![Value::from(1i64), Value::from(message)])
        );
    };
    nvim.call(
        "nvim_buf_set_lines",
        vec![
            Value::Nil,
            Value::from(0i64),
            Value::from(-1i64),
            Value::Boolean(false),
            Value::Array(vec![Value::from("abc"), Value::from("def")]),
        ],
    )
    .await
    .expect("seed call")
    .expect("seed result");
    for row in [2, -3] {
        error(
            nvim.call(
                "nvim_buf_get_text",
                vec![
                    Value::Nil,
                    Value::from(row),
                    Value::from(0i64),
                    Value::from(row),
                    Value::from(0i64),
                    Value::Map(vec![]),
                ],
            )
            .await
            .expect("get_text call"),
            "Index out of bounds",
        );
    }
    for (p, message) in [
        ((2, 0, 1, 0), "Invalid 'start_row': out of range"),
        ((0, 0, 2, 0), "Invalid 'end_row': out of range"),
        ((0, 4, 1, 0), "Invalid 'start_col': out of range"),
        ((0, 0, 1, 4), "Invalid 'end_col': out of range"),
    ] {
        error(
            nvim.call(
                "nvim_buf_set_text",
                vec![
                    Value::Nil,
                    Value::from(p.0),
                    Value::from(p.1),
                    Value::from(p.2),
                    Value::from(p.3),
                    Value::Array(vec![Value::from("X")]),
                ],
            )
            .await
            .expect("set_text call"),
            message,
        );
        assert_eq!(
            nvim.call(
                "nvim_buf_get_lines",
                vec![
                    Value::Nil,
                    Value::from(0i64),
                    Value::from(-1i64),
                    Value::Boolean(false)
                ]
            )
            .await
            .expect("get_lines call")
            .expect("get_lines result"),
            Value::Array(vec![Value::from("abc"), Value::from("def")])
        );
    }
    assert_eq!(
        nvim.call(
            "nvim_buf_get_text",
            vec![
                Value::Nil,
                Value::from(0i64),
                Value::from(99i64),
                Value::from(1i64),
                Value::from(99i64),
                Value::Map(vec![])
            ]
        )
        .await
        .expect("get_text call")
        .expect("get_text result"),
        Value::Array(vec![Value::from(""), Value::from("def")])
    );
    assert_eq!(
        nvim.call(
            "nvim_buf_get_text",
            vec![
                Value::Nil,
                Value::from(-1i64),
                Value::from(0i64),
                Value::from(1i64),
                Value::from(0i64),
                Value::Map(vec![])
            ]
        )
        .await
        .expect("get_text call")
        .expect("get_text result"),
        Value::Array(vec![Value::from("")])
    );
    nvim.call(
        "nvim_buf_set_text",
        vec![
            Value::Nil,
            Value::from(-1i64),
            Value::from(0i64),
            Value::from(1i64),
            Value::from(0i64),
            Value::Array(vec![Value::from("X")]),
        ],
    )
    .await
    .expect("set_text call")
    .expect("set_text result");
    assert_eq!(
        nvim.call(
            "nvim_buf_get_lines",
            vec![
                Value::Nil,
                Value::from(0i64),
                Value::from(-1i64),
                Value::Boolean(false)
            ]
        )
        .await
        .expect("get_lines call")
        .expect("get_lines result"),
        Value::Array(vec![Value::from("abc"), Value::from("Xdef")])
    );
    error(
        nvim.call(
            "nvim_buf_get_lines",
            vec![
                Value::Nil,
                Value::from(-4i64),
                Value::from(-1i64),
                Value::Boolean(true),
            ],
        )
        .await
        .expect("strict get_lines call"),
        "Index out of bounds",
    );
    error(
        nvim.call(
            "nvim_buf_get_lines",
            vec![
                Value::Nil,
                Value::from(99i64),
                Value::from(-1i64),
                Value::Boolean(true),
            ],
        )
        .await
        .expect("strict get_lines call"),
        "Index out of bounds",
    );
    assert_eq!(
        nvim.call(
            "nvim_buf_get_lines",
            vec![
                Value::Nil,
                Value::from(-4i64),
                Value::from(-1i64),
                Value::Boolean(false),
            ],
        )
        .await
        .expect("non-strict get_lines call")
        .expect("get_lines result"),
        Value::Array(vec![Value::from("abc"), Value::from("Xdef")])
    );
    error(
        nvim.call(
            "nvim_buf_set_lines",
            vec![
                Value::Nil,
                Value::from(99i64),
                Value::from(99i64),
                Value::Boolean(true),
                Value::Array(vec![Value::from("wrong")]),
            ],
        )
        .await
        .expect("strict set_lines call"),
        "Index out of bounds",
    );
    assert_eq!(
        nvim.call(
            "nvim_buf_get_lines",
            vec![
                Value::Nil,
                Value::from(0i64),
                Value::from(-1i64),
                Value::Boolean(false)
            ],
        )
        .await
        .expect("get_lines call")
        .expect("get_lines result"),
        Value::Array(vec![Value::from("abc"), Value::from("Xdef")])
    );
    nvim.call(
        "nvim_buf_set_lines",
        vec![
            Value::Nil,
            Value::from(99i64),
            Value::from(99i64),
            Value::Boolean(false),
            Value::Array(vec![Value::from("tail")]),
        ],
    )
    .await
    .expect("non-strict set_lines call")
    .expect("set_lines result");
    assert_eq!(
        nvim.call(
            "nvim_buf_get_lines",
            vec![
                Value::Nil,
                Value::from(0i64),
                Value::from(-1i64),
                Value::Boolean(false)
            ]
        )
        .await
        .expect("get_lines call")
        .expect("get_lines result"),
        Value::Array(vec![
            Value::from("abc"),
            Value::from("Xdef"),
            Value::from("tail")
        ])
    );
    let _ = nvim.command("qa!").await;
    let _ = child.wait().await;
}

/// A working directory holding `ok.txt`, plus a directory outside it holding
/// `secret.txt`.
fn root_and_outside() -> (tempfile::TempDir, tempfile::TempDir) {
    let root = tempfile::tempdir().expect("tempdir");
    std::fs::write(root.path().join("ok.txt"), "inside line\n").expect("write ok.txt");
    let outside = tempfile::tempdir().expect("outside tempdir");
    std::fs::write(outside.path().join("secret.txt"), "TOP SECRET\n").expect("write secret");
    (root, outside)
}

async fn current_lines(nvim: &Neovim<Compat<ChildStdin>>) -> Vec<String> {
    let buf = nvim.get_current_buf().await.expect("get_current_buf");
    buf.get_lines(0, -1, false).await.expect("get_lines")
}

/// Run an ex command over RPC and assert it reports an error — a refused
/// command is an RPC error, not a silent success.
async fn expect_command_error(nvim: &Neovim<Compat<ChildStdin>>, cmd: &str) {
    assert!(
        nvim.command(cmd).await.is_err(),
        ":{cmd} must return an RPC error, not success"
    );
}

/// The Neovim error message of a refused `nvim_command` — the command's last
/// bus error, as `nvim_command` reports it.
fn command_error_message(err: nvim_rs::error::CallError) -> String {
    match err {
        nvim_rs::error::CallError::NeovimError(_, msg) => msg,
        other => panic!("expected a Neovim error, got {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn nvim_api_window_and_tab_commands_refuse_a_file_outside_cwd() {
    let (root, outside) = root_and_outside();
    let (nvim, _io, mut child) = spawn_hjkl_nvim_api_in(root.path())
        .await
        .expect("spawn hjkl --nvim-api");
    let secret = outside.path().join("secret.txt");

    for cmd in ["split", "vsplit", "tabnew", "diffsplit"] {
        let err = nvim
            .command(&format!("{cmd} {}", secret.display()))
            .await
            .expect_err("a path outside cwd must be an RPC error");
        let msg = command_error_message(*err);
        assert!(
            msg.contains("outside the working directory"),
            ":{cmd} refusal must name the policy; got: {msg:?}"
        );
        let wins = nvim.list_wins().await.expect("list_wins");
        for win in &wins {
            let buf = win.get_buf().await.expect("nvim_win_get_buf");
            let lines = buf.get_lines(0, -1, false).await.expect("get_lines");
            assert!(
                !lines.iter().any(|l| l.contains("TOP SECRET")),
                ":{cmd} read a file outside cwd: {lines:?}"
            );
        }
        assert_eq!(wins.len(), 1, ":{cmd} must not open a window");
        let tabs = nvim.list_tabpages().await.expect("list_tabpages");
        assert_eq!(tabs.len(), 1, ":{cmd} must not open a tab");
        let bufs = nvim.list_bufs().await.expect("list_bufs");
        assert_eq!(bufs.len(), 1, ":{cmd} must not add a buffer");
    }

    // No buffer id was spent on the refusals.
    nvim.command("split ok.txt").await.expect("split ok.txt");
    let buf = nvim.get_current_buf().await.expect("get_current_buf");
    // A buffer handle is ext type 0 holding the id.
    assert_eq!(
        buf.get_value(),
        &nvim_rs::Value::Ext(0, vec![2]),
        "a refused open must not spend a buffer id"
    );

    let _ = nvim.command("qa!").await;
    let _ = child.wait().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nvim_api_window_and_tab_commands_open_a_file_inside_cwd() {
    let (root, _outside) = root_and_outside();
    for cmd in ["split", "vsplit", "tabnew", "diffsplit"] {
        let (nvim, _io, mut child) = spawn_hjkl_nvim_api_in(root.path())
            .await
            .expect("spawn hjkl --nvim-api");
        nvim.command(&format!("{cmd} ok.txt"))
            .await
            .expect("nvim_command");
        assert_eq!(current_lines(&nvim).await, ["inside line"], ":{cmd} ok.txt");
        let _ = nvim.command("qa!").await;
        let _ = child.wait().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn nvim_api_bare_write_commands_save_a_file_opened_by_edit() {
    let (root, _outside) = root_and_outside();
    let file = root.path().join("ok.txt");
    for cmd in ["w", "wa", "wq", "x", "wqa"] {
        std::fs::write(&file, "inside line\n").expect("reset ok.txt");
        let (nvim, _io, mut child) = spawn_hjkl_nvim_api_in(root.path())
            .await
            .expect("spawn hjkl --nvim-api");
        nvim.command("e ok.txt").await.expect("e ok.txt");
        let buf = nvim.get_current_buf().await.expect("get_current_buf");
        buf.set_lines(0, -1, false, vec![format!("saved by {cmd}")])
            .await
            .expect("set_lines");
        // `wq`, `x` and `wqa` end the process, which can drop the response.
        let _ = nvim.command(cmd).await;
        let _ = nvim.command("qa!").await;
        let _ = child.wait().await;
        assert_eq!(
            std::fs::read_to_string(&file).expect("read ok.txt"),
            format!("saved by {cmd}\n"),
            ":{cmd} did not save"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn nvim_api_write_of_a_buffer_named_outside_cwd_is_refused() {
    let (root, outside) = root_and_outside();
    let secret = outside.path().join("secret.txt");
    #[cfg(unix)]
    std::os::unix::fs::symlink(outside.path(), root.path().join("escape")).expect("symlink");
    let mut names = vec![secret.to_str().expect("utf-8 path").to_owned()];
    if cfg!(unix) {
        names.push("escape/secret.txt".to_owned());
    }
    for name in &names {
        for cmd in ["w", "w!", "wa", "wq", "x", "wqa"] {
            let (nvim, _io, mut child) = spawn_hjkl_nvim_api_in(root.path())
                .await
                .expect("spawn hjkl --nvim-api");
            nvim.command("e ok.txt").await.expect("e ok.txt");
            let buf = nvim.get_current_buf().await.expect("get_current_buf");
            buf.set_lines(0, -1, false, vec!["overwritten".to_owned()])
                .await
                .expect("set_lines");
            buf.set_name(name).await.expect("set_name");
            expect_command_error(&nvim, cmd).await;
            assert_eq!(
                current_lines(&nvim).await,
                ["overwritten"],
                ":{cmd} must keep the unsaved text"
            );
            let _ = nvim.command("qa!").await;
            let _ = child.wait().await;
            assert_eq!(
                std::fs::read_to_string(&secret).expect("read secret"),
                "TOP SECRET\n",
                ":{cmd} wrote outside cwd through the name {name}"
            );
            // Were the rename lost, the write would land here instead.
            assert_eq!(
                std::fs::read_to_string(root.path().join("ok.txt")).expect("read ok.txt"),
                "inside line\n",
                ":{cmd} wrote under the old name"
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn nvim_api_write_to_a_typed_absolute_path_is_refused() {
    let (root, _outside) = root_and_outside();
    let typed = root.path().join("typed.txt");
    let (nvim, _io, mut child) = spawn_hjkl_nvim_api_in(root.path())
        .await
        .expect("spawn hjkl --nvim-api");
    nvim.command("e ok.txt").await.expect("e ok.txt");
    for cmd in ["w", "saveas"] {
        expect_command_error(&nvim, &format!("{cmd} {}", typed.display())).await;
        assert!(!typed.exists(), ":{cmd} accepted a typed absolute path");
    }
    // Control: the same command saves a path it accepts.
    nvim.command("saveas sub.txt").await.expect("nvim_command");
    assert!(root.path().join("sub.txt").exists());
    let _ = nvim.command("qa!").await;
    let _ = child.wait().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nvim_api_refused_write_creates_no_directory() {
    let base = tempfile::tempdir().expect("tempdir");
    let root = base.path().join("root");
    let outside = base.path().join("outside");
    std::fs::create_dir(&root).expect("create root");
    std::fs::create_dir(&outside).expect("create outside");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, root.join("escape")).expect("symlink");
    let (nvim, _io, mut child) = spawn_hjkl_nvim_api_in(&root)
        .await
        .expect("spawn hjkl --nvim-api");

    expect_command_error(&nvim, "w ../made/f.txt").await;
    if cfg!(unix) {
        expect_command_error(&nvim, "w escape/made/f.txt").await;
    }
    let buf = nvim.get_current_buf().await.expect("get_current_buf");
    buf.set_name(
        base.path()
            .join("named/f.txt")
            .to_str()
            .expect("utf-8 path"),
    )
    .await
    .expect("set_name");
    expect_command_error(&nvim, "w").await;

    assert!(!base.path().join("made").exists(), "`..` made a directory");
    assert!(!outside.join("made").exists(), "a symlink made a directory");
    assert!(
        !base.path().join("named").exists(),
        "a name made a directory"
    );

    // Confinement is not a refusal to create directories inside the root.
    nvim.command("w sub/f.txt").await.expect("nvim_command");
    assert!(root.join("sub/f.txt").exists());

    let _ = nvim.command("qa!").await;
    let _ = child.wait().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nvim_api_refused_write_leaves_the_buffer_unchanged() {
    let root = tempfile::tempdir().expect("tempdir");
    let (nvim, _io, mut child) = spawn_hjkl_nvim_api_in(root.path())
        .await
        .expect("spawn hjkl --nvim-api");
    nvim.command("set trim_trailing_whitespace")
        .await
        .expect("nvim_command");
    let buf = nvim.get_current_buf().await.expect("get_current_buf");
    buf.set_lines(0, -1, false, vec!["trailing   ".to_owned()])
        .await
        .expect("set_lines");

    expect_command_error(&nvim, "w ../refused.txt").await;
    assert_eq!(
        current_lines(&nvim).await,
        ["trailing   "],
        "a refused write ran a pre-save hook"
    );

    // Control: the hook is on, so an accepted write strips the line.
    nvim.command("w taken.txt").await.expect("nvim_command");
    assert_eq!(current_lines(&nvim).await, ["trailing"]);

    let _ = nvim.command("qa!").await;
    let _ = child.wait().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nvim_api_read_past_the_read_cap_is_refused() {
    let root = tempfile::tempdir().expect("tempdir");
    std::fs::write(root.path().join("big.txt"), "well over eight bytes\n").expect("write big");
    std::fs::write(root.path().join("small.txt"), "tiny\n").expect("write small");
    let (nvim, _io, mut child) = spawn_hjkl_nvim_api_capped(root.path(), 8)
        .await
        .expect("spawn hjkl --nvim-api");

    let before = current_lines(&nvim).await;
    expect_command_error(&nvim, "r big.txt").await;
    assert_eq!(
        current_lines(&nvim).await,
        before,
        ":r ignored the read cap"
    );

    nvim.command("r small.txt").await.expect("nvim_command");
    assert!(current_lines(&nvim).await.contains(&"tiny".to_owned()));

    let _ = nvim.command("qa!").await;
    let _ = child.wait().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nvim_api_error_file_past_the_read_cap_is_refused() {
    let root = tempfile::tempdir().expect("tempdir");
    std::fs::write(
        root.path().join("big.err"),
        "a.txt:1:1: well over sixteen bytes\n",
    )
    .expect("write big");
    std::fs::write(root.path().join("small.err"), "a.txt:1:1: x\n").expect("write small");
    let (nvim, _io, mut child) = spawn_hjkl_nvim_api_capped(root.path(), 16)
        .await
        .expect("spawn hjkl --nvim-api");

    for (cmd, list) in [
        ("cfile", "getqflist"),
        ("cgetfile", "getqflist"),
        ("caddfile", "getqflist"),
        ("lfile", "getloclist"),
    ] {
        expect_command_error(&nvim, &format!("{cmd} big.err")).await;
        let entries = nvim.call_function(list, vec![]).await.expect(list);
        assert_eq!(entries, Value::Array(vec![]), ":{cmd} ignored the read cap");
    }

    // Control: a file under the cap is read.
    nvim.command("cgetfile small.err")
        .await
        .expect("nvim_command");
    let entries = nvim
        .call_function("getqflist", vec![])
        .await
        .expect("getqflist");
    assert_eq!(entries.as_array().map(Vec::len), Some(1), "{entries:?}");

    let _ = nvim.command("qa!").await;
    let _ = child.wait().await;
}

/// A fake `rustfmt` first on `PATH` leaves a marker if anything starts it.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn nvim_api_write_starts_no_formatter_without_allow_shell() {
    use std::os::unix::fs::PermissionsExt;

    let bin = tempfile::tempdir().expect("bin tempdir");
    let marker = bin.path().join("started");
    let fake = bin.path().join("rustfmt");
    std::fs::write(
        &fake,
        format!(
            "#!/bin/sh\necho x >> '{}'\nprintf 'formatted\\n'\n",
            marker.display()
        ),
    )
    .expect("write fake rustfmt");
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let path = std::env::join_paths(std::iter::once(bin.path().to_path_buf()).chain(
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()),
    ))
    .expect("join PATH");

    for allow_shell in [false, true] {
        let root = tempfile::tempdir().expect("tempdir");
        let mut cmd = Command::from(common::hjkl());
        cmd.arg("--nvim-api");
        if allow_shell {
            cmd.arg("--allow-shell");
        }
        cmd.current_dir(root.path()).env("PATH", &path);
        let (nvim, _io, mut child) = create::new_child_cmd(&mut cmd, NoopHandler)
            .await
            .expect("spawn hjkl --nvim-api");
        let buf = nvim.get_current_buf().await.expect("get_current_buf");
        buf.set_lines(0, -1, false, vec!["fn  main() {}".to_owned()])
            .await
            .expect("set_lines");
        nvim.command("w main.rs").await.expect("nvim_command");
        let _ = nvim.command("qa!").await;
        let _ = child.wait().await;

        let saved = std::fs::read_to_string(root.path().join("main.rs")).expect("read main.rs");
        if allow_shell {
            // Control: the fake is reachable, so its absence above means
            // something.
            assert!(marker.exists(), "the fake formatter never ran");
            assert_eq!(saved, "formatted\n");
        } else {
            assert!(!marker.exists(), "a formatter process started");
            assert_eq!(saved, "fn  main() {}\n");
        }
    }
}

/// Keeps the developer's or the runner's git config out of a test: the
/// environment for every git process, `hjkl`'s own included. `empty` is an
/// empty file.
fn isolated_git_env(empty: &std::path::Path) -> [(&'static str, &std::ffi::OsStr); 2] {
    [
        ("GIT_CONFIG_GLOBAL", empty.as_os_str()),
        ("GIT_CONFIG_NOSYSTEM", std::ffi::OsStr::new("1")),
    ]
}

fn git(dir: &std::path::Path, config: &std::path::Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .args(["-c", "user.name=test", "-c", "user.email=test@example.com"])
        .args(args)
        .current_dir(dir)
        .envs(isolated_git_env(config))
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).expect("utf-8 git output")
}

/// Runs a hunk command in `--nvim-api` on a buffer holding "inside line" and
/// named after `f.txt` of a repository, and returns what that file then holds
/// in the index and in the worktree. Before the command it is committed as
/// "committed", staged as `staged` and holds "inside line" in the worktree.
/// The repository is the working directory, or lies `outside` it.
async fn run_hunk_command(
    cmd: &str,
    staged: &str,
    allow_shell: bool,
    outside: bool,
) -> (String, String) {
    let (root, other) = root_and_outside();
    let repo = if outside { other.path() } else { root.path() };
    let config_dir = tempfile::tempdir().expect("config tempdir");
    let config = config_dir.path().join("gitconfig");
    std::fs::write(&config, "").expect("write gitconfig");
    let file = repo.join("f.txt");
    git(repo, &config, &["init", "-q"]);
    git(repo, &config, &["config", "core.autocrlf", "false"]);
    std::fs::write(&file, "committed\n").expect("write f.txt");
    git(repo, &config, &["add", "f.txt"]);
    git(repo, &config, &["commit", "-q", "-m", "init"]);
    std::fs::write(&file, staged).expect("write f.txt");
    git(repo, &config, &["add", "f.txt"]);
    std::fs::write(&file, "inside line\n").expect("write f.txt");

    let mut hjkl = Command::from(common::hjkl());
    hjkl.arg("--nvim-api");
    if allow_shell {
        hjkl.arg("--allow-shell");
    }
    hjkl.current_dir(root.path())
        .envs(isolated_git_env(&config));
    let (nvim, _io, mut child) = create::new_child_cmd(&mut hjkl, NoopHandler)
        .await
        .expect("spawn hjkl --nvim-api");
    nvim.command("e ok.txt").await.expect("e ok.txt");
    let name = if outside {
        file.to_str().expect("utf-8 path")
    } else {
        "f.txt"
    };
    let buf = nvim.get_current_buf().await.expect("get_current_buf");
    buf.set_name(name).await.expect("set_name");
    let result = nvim.command(cmd).await;
    if allow_shell && !outside {
        result.expect("nvim_command");
    } else {
        assert!(
            result.is_err(),
            ":{cmd} must report the refusal as an error"
        );
    }
    let _ = nvim.command("qa!").await;
    let _ = child.wait().await;

    (
        git(repo, &config, &["show", ":f.txt"]),
        std::fs::read_to_string(&file).expect("read f.txt"),
    )
}

/// Each hunk command with what is staged before it, and the index and worktree
/// it leaves when it runs.
const HUNK_COMMANDS: [(&str, &str, &str, &str); 3] = [
    ("GitStage", "committed\n", "inside line\n", "inside line\n"),
    ("GitUnstage", "staged\n", "committed\n", "inside line\n"),
    ("GitRevert", "committed\n", "committed\n", "committed\n"),
];

#[tokio::test(flavor = "multi_thread")]
async fn nvim_api_git_hunk_commands_change_nothing_without_allow_shell() {
    for (cmd, staged, index, worktree) in HUNK_COMMANDS {
        let (got_index, got_worktree) = run_hunk_command(cmd, staged, false, false).await;
        assert_eq!(got_index, staged, ":{cmd} changed the index");
        assert_eq!(got_worktree, "inside line\n", ":{cmd} changed the file");
        // Control: with shell commands on, the same command does its work.
        let (got_index, got_worktree) = run_hunk_command(cmd, staged, true, false).await;
        assert_eq!(got_index, index, ":{cmd} index");
        assert_eq!(got_worktree, worktree, ":{cmd} file");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn nvim_api_git_hunk_commands_leave_a_repository_outside_cwd_alone() {
    for (cmd, staged, _, _) in HUNK_COMMANDS {
        let (got_index, got_worktree) = run_hunk_command(cmd, staged, true, true).await;
        assert_eq!(got_index, staged, ":{cmd} changed an outside index");
        assert_eq!(
            got_worktree, "inside line\n",
            ":{cmd} changed an outside file"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn nvim_api_write_into_a_git_directory_is_refused() {
    for allow_shell in [false, true] {
        let (root, _outside) = root_and_outside();
        let git_dir = root.path().join(".git");
        std::fs::create_dir(&git_dir).expect("create .git");
        let config = git_dir.join("config");
        std::fs::write(&config, "original\n").expect("write config");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&git_dir, root.path().join("link")).expect("symlink");
        let mut hjkl = Command::from(common::hjkl());
        hjkl.arg("--nvim-api").current_dir(root.path());
        if allow_shell {
            hjkl.arg("--allow-shell");
        }
        let (nvim, _io, mut child) = create::new_child_cmd(&mut hjkl, NoopHandler)
            .await
            .expect("spawn hjkl --nvim-api");
        nvim.command("e ok.txt").await.expect("e ok.txt");

        let mut commands = vec![
            "w! .git/config",
            "w .GIT/new",
            "saveas .git/new",
            "w sub/.Git/hooks/new",
            "w sub/.git",
        ];
        if cfg!(unix) {
            commands.push("w! link/config");
        }
        for cmd in commands {
            expect_command_error(&nvim, cmd).await;
        }
        // A buffer read from there with `:e`, then written back.
        nvim.command("e .git/config").await.expect("e .git/config");
        assert_eq!(current_lines(&nvim).await, ["original"]);
        let buf = nvim.get_current_buf().await.expect("get_current_buf");
        buf.set_lines(0, -1, false, vec!["changed".to_owned()])
            .await
            .expect("set_lines");
        expect_command_error(&nvim, "w").await;
        // A stored absolute name.
        nvim.command("e ok.txt").await.expect("e ok.txt");
        assert_eq!(current_lines(&nvim).await, ["inside line"]);
        let buf = nvim.get_current_buf().await.expect("get_current_buf");
        buf.set_name(config.to_str().expect("utf-8 path"))
            .await
            .expect("set_name");
        expect_command_error(&nvim, "w!").await;

        assert_eq!(
            std::fs::read_to_string(&config).expect("read config"),
            "original\n",
            "allow_shell: {allow_shell}"
        );
        assert_eq!(
            std::fs::read_dir(&git_dir).expect("read .git").count(),
            1,
            "a refused write added to .git"
        );
        assert!(!root.path().join("sub").exists());

        // Control: a name that only starts like it is written.
        nvim.command("w .gitignore").await.expect("nvim_command");
        assert!(root.path().join(".gitignore").exists());

        let _ = nvim.command("qa!").await;
        let _ = child.wait().await;
    }
}

/// `:set nomouse` / `:set mouse=a` in a non-interactive App must not write
/// terminal capture sequences to stdout — that is the msgpack-rpc stream. A
/// write there would desync the stream and the following calls would fail.
#[tokio::test(flavor = "multi_thread")]
async fn nvim_api_mouse_tokens_keep_the_rpc_stream_clean() {
    let (nvim, _io, mut child) = spawn_hjkl_nvim_api().await.expect("spawn hjkl --nvim-api");

    nvim.command("set nomouse").await.expect("set nomouse");
    nvim.command("set mouse=a").await.expect("set mouse=a");
    let buf = nvim
        .get_current_buf()
        .await
        .expect("get_current_buf after mouse tokens");
    buf.set_lines(0, -1, false, vec!["still in sync".to_string()])
        .await
        .expect("set_lines");
    let lines = buf.get_lines(0, -1, false).await.expect("get_lines");
    assert_eq!(
        lines,
        vec!["still in sync"],
        "the RPC stream must stay intact across :set mouse tokens"
    );

    let _ = nvim.command("qa!").await;
    let _ = child.wait().await;
}

/// `:set explorer.open=…` is a no-op in a non-interactive App: no explorer
/// dock window is opened, checked both after `true` (before any undo) and
/// after `false`.
#[tokio::test(flavor = "multi_thread")]
async fn nvim_api_explorer_open_is_a_noop() {
    let (nvim, _io, mut child) = spawn_hjkl_nvim_api().await.expect("spawn hjkl --nvim-api");
    let wins_before = nvim.list_wins().await.expect("list_wins before");
    let bufs_before = nvim.list_bufs().await.expect("list_bufs before");
    let buf = nvim.get_current_buf().await.expect("get_current_buf");
    let name_before = buf.get_name().await.expect("buf_get_name before");

    nvim.command("set explorer.open=true")
        .await
        .expect("set explorer.open=true");
    let wins_open = nvim.list_wins().await.expect("list_wins after open");
    let bufs_open = nvim.list_bufs().await.expect("list_bufs after open");
    let buf = nvim
        .get_current_buf()
        .await
        .expect("get_current_buf after open");
    let name_open = buf.get_name().await.expect("buf_get_name after open");
    assert_eq!(
        wins_open.len(),
        wins_before.len(),
        "explorer.open=true must not open a window: {} before, {} after",
        wins_before.len(),
        wins_open.len()
    );
    assert_eq!(
        bufs_open.len(),
        bufs_before.len(),
        "explorer.open=true must not create a buffer: {} before, {} after",
        bufs_before.len(),
        bufs_open.len()
    );
    assert_eq!(
        name_open, name_before,
        "explorer.open=true must not change the current buffer"
    );

    nvim.command("set explorer.open=false")
        .await
        .expect("set explorer.open=false");
    let wins_closed = nvim.list_wins().await.expect("list_wins after close");
    let bufs_closed = nvim.list_bufs().await.expect("list_bufs after close");
    let buf = nvim
        .get_current_buf()
        .await
        .expect("get_current_buf after close");
    let name_closed = buf.get_name().await.expect("buf_get_name after close");
    assert_eq!(
        wins_closed.len(),
        wins_before.len(),
        "explorer.open=false must leave the window count unchanged"
    );
    assert_eq!(
        bufs_closed.len(),
        bufs_before.len(),
        "explorer.open=false must leave the buffer count unchanged"
    );
    assert_eq!(
        name_closed, name_before,
        "explorer.open=false must not change the current buffer"
    );

    let _ = nvim.command("qa!").await;
    let _ = child.wait().await;
}
