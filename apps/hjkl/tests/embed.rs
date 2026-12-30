//! Integration tests for `hjkl --embed` JSON-RPC 2.0 server mode.
//!
//! Spawns the compiled binary, writes JSON-RPC requests to its stdin,
//! reads newline-delimited responses from stdout.

use std::io::{
    BufRead,
    BufReader,
    BufWriter,
    Write,
};
use std::process::{
    Child,
    ChildStdin,
    ChildStdout,
    Stdio,
};

use serde_json::{
    Value,
    json,
};

mod common;

// ---------------------------------------------------------------------------
// EmbedSession helper
// ---------------------------------------------------------------------------

struct EmbedSession {
    child: Child,
    stdin: BufWriter<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
}

impl EmbedSession {
    fn spawn() -> Self {
        Self::spawn_in(std::path::Path::new("."))
    }

    fn spawn_in(dir: &std::path::Path) -> Self {
        Self::spawn_config(dir, None, &[], &[])
    }

    /// Spawn with `dir` as working directory, `args` after `--embed`, optional
    /// XDG dirs under `home`, and extra `env` pairs.
    fn spawn_config(
        dir: &std::path::Path,
        home: Option<&std::path::Path>,
        args: &[&str],
        env: &[(&str, &str)],
    ) -> Self {
        let mut cmd = common::hjkl();
        cmd.arg("--embed")
            .args(args)
            .current_dir(dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        if let Some(home) = home {
            cmd.env("XDG_CACHE_HOME", home.join("cache"))
                .env("XDG_STATE_HOME", home.join("state"))
                .env("XDG_DATA_HOME", home.join("data"))
                .env("XDG_CONFIG_HOME", home.join("config"));
        }
        for (key, value) in env {
            cmd.env(key, value);
        }
        Self::from_child(cmd.spawn().expect("spawn hjkl --embed"))
    }

    fn from_child(mut child: Child) -> Self {
        let stdin = BufWriter::new(child.stdin.take().expect("child stdin"));
        let stdout = BufReader::new(child.stdout.take().expect("child stdout"));

        Self {
            child,
            stdin,
            stdout,
            next_id: 1,
        }
    }

    /// Send a request and read the response line (blocks).
    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        let req = json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
            "id": id,
        });
        let mut line = serde_json::to_string(&req).expect("serialize");
        line.push('\n');
        self.stdin
            .write_all(line.as_bytes())
            .expect("write request");
        self.stdin.flush().expect("flush");

        let mut resp_line = String::new();
        self.stdout
            .read_line(&mut resp_line)
            .expect("read response");
        serde_json::from_str(resp_line.trim()).expect("parse response JSON")
    }

    /// Run an ex command that must succeed.
    fn ok_command(&mut self, cmd: &str) -> Value {
        let r = self.request("hjkl_command", json!([cmd]));
        assert!(r.get("error").is_none(), "`{cmd}` failed: {r}");
        r
    }

    /// Run an ex command that must fail with the ex-command error code and
    /// return its message.
    fn err_command(&mut self, cmd: &str) -> String {
        let r = self.request("hjkl_command", json!([cmd]));
        assert_eq!(
            r["error"]["code"].as_i64(),
            Some(-32000),
            "`{cmd}` must fail with the ex-command error code: {r}"
        );
        r["error"]["message"]
            .as_str()
            .unwrap_or_else(|| panic!("`{cmd}` error has no message: {r}"))
            .to_string()
    }

    /// Wait up to 2 seconds for the child to exit and return its status.
    fn wait_exit(&mut self, what: &str) -> std::process::ExitStatus {
        let start = std::time::Instant::now();
        loop {
            match self.child.try_wait().expect("try_wait") {
                Some(status) => return status,
                None => {
                    if start.elapsed().as_secs() >= 2 {
                        let _ = self.child.kill();
                        panic!("{what}: hjkl --embed did not exit within 2 seconds");
                    }
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
            }
        }
    }
}

impl Drop for EmbedSession {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

/// Input "iHello" (insert mode, type Hello), then get_buffer → ["Hello"].
#[test]
fn embed_input_then_get_buffer() {
    let mut s = EmbedSession::spawn();

    let r = s.request("hjkl_input", json!(["iHello"]));
    assert!(r.get("error").is_none(), "hjkl_input failed: {r}");

    let r = s.request("hjkl_get_buffer", json!([]));
    let lines = r["result"].as_array().expect("result is array");
    assert_eq!(lines.len(), 1, "expected 1 line, got {lines:?}");
    assert_eq!(lines[0], "Hello", "buffer mismatch: {lines:?}");
}

/// Pre-load file with "foo bar foo", substitute via hjkl_command, verify.
#[test]
fn embed_command_substitute() {
    let mut f = tempfile::NamedTempFile::new().unwrap();
    use std::io::Write as _;
    f.write_all(b"foo bar foo\n").unwrap();
    let path = f.path().to_path_buf();

    // Spawn with the file path.
    let mut child = common::hjkl()
        .arg("--embed")
        .arg(&path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn");

    let stdin = BufWriter::new(child.stdin.take().unwrap());
    let stdout = BufReader::new(child.stdout.take().unwrap());
    let mut s = EmbedSession {
        child,
        stdin,
        stdout,
        next_id: 1,
    };

    let r = s.request("hjkl_command", json!([":%s/foo/baz/g"]));
    assert!(r.get("error").is_none(), "hjkl_command failed: {r}");

    let r = s.request("hjkl_get_buffer", json!([]));
    let lines = r["result"].as_array().expect("result is array");
    assert_eq!(lines[0], "baz bar baz", "substitution mismatch: {lines:?}");
}

// ── `hjkl_input` takes the typed key route ───────────────────────────────────

/// `hjkl_input(":w\r")` opens the command line through the key route and
/// writes the buffer's file.
#[test]
fn embed_input_runs_the_command_line_command() {
    let (mut s, dir, home) = session_with_file("input_write.txt", "a\n");

    s.ok_command("s/a/b/");
    let r = s.request("hjkl_input", json!([":w\r"]));
    assert!(r.get("error").is_none(), "hjkl_input failed: {r}");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("input_write.txt")).unwrap(),
        "b\n",
        "hjkl_input(':w\\r') must write the file"
    );
    drop(home);
}

/// A mapping is expanded for keys `hjkl_input` feeds, as for typed keys.
#[test]
fn embed_input_expands_a_mapping() {
    let (mut s, dir, home) = session_with_file("input_map.txt", "a\n");

    s.ok_command("s/a/b/");
    s.ok_command("nnoremap Q :w<CR>");
    let r = s.request("hjkl_input", json!(["Q"]));
    assert!(r.get("error").is_none(), "hjkl_input failed: {r}");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("input_map.txt")).unwrap(),
        "b\n",
        "hjkl_input('Q') must run the mapped `:w<CR>`"
    );
    drop(home);
}

/// A mapping triggered by `hjkl_input` replays its rhs as `Origin::Mapping`,
/// so it may open a prompt that the next `hjkl_input` key answers.
#[test]
fn embed_input_mapping_may_answer_its_own_prompt() {
    let (mut s, _dir, home) = session_with_file("input_map_prompt.txt", "a\n");

    s.ok_command("nnoremap Q :s/a/b/c<CR>");
    let r = s.request("hjkl_input", json!(["Q"]));
    assert!(r.get("error").is_none(), "hjkl_input failed: {r}");
    let r = s.request("hjkl_get_buffer", json!([]));
    assert_eq!(
        r["result"],
        json!(["a"]),
        "nothing is substituted before the prompt is answered: {r}"
    );

    let r = s.request("hjkl_input", json!(["y"]));
    assert!(r.get("error").is_none(), "hjkl_input failed: {r}");
    let r = s.request("hjkl_get_buffer", json!([]));
    assert_eq!(
        r["result"],
        json!(["b"]),
        "the RPC key 'y' must answer the mapping's confirm prompt: {r}"
    );
    drop(home);
}

/// A quit requested by keys `hjkl_input` feeds ends the session.
#[test]
fn embed_input_quit_ends_the_session() {
    let (mut s, _dir, home) = session_with_file("input_quit.txt", "a\n");

    let r = s.request("hjkl_input", json!([":q\r"]));
    assert!(r.get("error").is_none(), "hjkl_input failed: {r}");
    let status = s.wait_exit("hjkl_input :q");
    assert_eq!(
        status.code(),
        Some(0),
        "`:q` fed through hjkl_input must exit 0: {status}"
    );
    drop(home);
}

// ── vim `'endofline'` / `'fixendofline'` parity ──────────────────────────────
//
// Ground truth measured against nvim 0.12. Same rows as
// `save::eol_state_tests`, driven here through the `--embed` write path.

/// Open `input` in an embed session, run `commands`, and return the bytes on
/// disk afterwards.
fn embed_eol_round_trip(input: &[u8], commands: &[&str]) -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("eol_case.txt");
    std::fs::write(&path, input).unwrap();

    // Embed mode confines writes to the working directory, so run the child
    // inside the tempdir and address the file relatively.
    let mut child = common::hjkl()
        .arg("--embed")
        .arg("eol_case.txt")
        .current_dir(dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn");
    let stdin = BufWriter::new(child.stdin.take().unwrap());
    let stdout = BufReader::new(child.stdout.take().unwrap());
    let mut s = EmbedSession {
        child,
        stdin,
        stdout,
        next_id: 1,
    };
    for c in commands {
        let r = s.request("hjkl_command", json!([c]));
        assert!(r.get("error").is_none(), "`{c}` failed: {r}");
    }
    std::fs::read(&path).unwrap()
}

#[test]
fn embed_write_matches_nvim_with_fixendofline_on() {
    for (input, want) in [
        ("", ""),
        ("\n", "\n"),
        ("abc", "abc\n"),
        ("abc\n", "abc\n"),
        ("a\n\n", "a\n\n"),
    ] {
        let got = embed_eol_round_trip(input.as_bytes(), &[":w"]);
        assert_eq!(
            got,
            want.as_bytes(),
            "fixeol: {input:?} must save as {want:?}, got {:?}",
            String::from_utf8_lossy(&got)
        );
    }
}

#[test]
fn embed_write_matches_nvim_with_nofixendofline() {
    for (input, want) in [
        ("", ""),
        ("\n", "\n"),
        ("abc", "abc"),
        ("abc\n", "abc\n"),
        ("a\n\n", "a\n\n"),
    ] {
        let got = embed_eol_round_trip(input.as_bytes(), &[":set nofixeol", ":w"]);
        assert_eq!(
            got,
            want.as_bytes(),
            "nofixeol: {input:?} must save as {want:?}, got {:?}",
            String::from_utf8_lossy(&got)
        );
    }
}

/// After "ihello world<Esc>0w" the cursor should be at col 6.
#[test]
fn embed_get_cursor_after_motion() {
    let mut s = EmbedSession::spawn();

    // Type in insert mode, escape, go to start, then word-forward.
    s.request("hjkl_input", json!(["ihello world<Esc>"]));
    s.request("hjkl_input", json!(["0w"]));

    let r = s.request("hjkl_get_cursor", json!([]));
    let arr = r["result"].as_array().expect("result is array");
    assert_eq!(arr[0], 0, "row should be 0, got {arr:?}");
    assert_eq!(arr[1], 6, "col should be 6 (start of 'world'), got {arr:?}");
}

/// get_mode transitions: normal → insert after "i" → normal after "<Esc>".
#[test]
fn embed_get_mode_transitions() {
    let mut s = EmbedSession::spawn();

    let r = s.request("hjkl_get_mode", json!([]));
    assert_eq!(r["result"], "normal", "initial mode: {r}");

    s.request("hjkl_input", json!(["i"]));
    let r = s.request("hjkl_get_mode", json!([]));
    assert_eq!(r["result"], "insert", "after 'i': {r}");

    s.request("hjkl_input", json!(["<Esc>"]));
    let r = s.request("hjkl_get_mode", json!([]));
    assert_eq!(r["result"], "normal", "after '<Esc>': {r}");
}

/// Yank with "0v$y" then read unnamed register — text should contain "Hello".
#[test]
fn embed_register_after_yank() {
    let mut s = EmbedSession::spawn();

    s.request("hjkl_input", json!(["iHello<Esc>"]));
    // Go to col 0, visual select to end of line, yank.
    s.request("hjkl_input", json!(["0v$y"]));

    let r = s.request("hjkl_get_register", json!(["\""]));
    let obj = &r["result"];
    assert!(!obj.is_null(), "register should not be null: {r}");
    let text = obj["text"].as_str().expect("text field");
    assert!(
        text.contains("Hello"),
        "unnamed register text should contain 'Hello', got: {text:?}"
    );
}

/// Unknown method → error.code == -32601.
#[test]
fn embed_unknown_method_returns_jsonrpc_error() {
    let mut s = EmbedSession::spawn();

    let r = s.request("hjkl_nonexistent", json!([]));
    let code = r["error"]["code"].as_i64().expect("error.code");
    assert_eq!(code, -32601, "expected method-not-found: {r}");
}

/// Malformed JSON → parse error (-32700), then next valid request succeeds.
#[test]
fn embed_malformed_json_keeps_loop_alive() {
    let mut s = EmbedSession::spawn();

    // Send bad JSON directly.
    s.stdin.write_all(b"not json\n").expect("write bad line");
    s.stdin.flush().expect("flush");

    // Read the parse-error response.
    let mut resp_line = String::new();
    s.stdout.read_line(&mut resp_line).expect("read error resp");
    let err_resp: Value = serde_json::from_str(resp_line.trim()).expect("parse error resp");
    let code = err_resp["error"]["code"].as_i64().expect("error.code");
    assert_eq!(code, -32700, "expected parse error: {err_resp}");

    // Send a valid request — server must still be alive.
    let r = s.request("hjkl_get_mode", json!([]));
    assert_eq!(r["result"], "normal", "server died after bad JSON: {r}");
}

/// Close stdin → server exits cleanly with code 0 within 2 s.
#[test]
fn embed_eof_exits_clean() {
    let mut child = common::hjkl()
        .arg("--embed")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn");

    // Take ownership of stdin/stdout.
    let mut stdin = BufWriter::new(child.stdin.take().expect("stdin"));
    let mut stdout = BufReader::new(child.stdout.take().expect("stdout"));

    // Send a couple of requests manually.
    let req1 = "{\"jsonrpc\":\"2.0\",\"method\":\"hjkl_get_mode\",\"params\":[],\"id\":1}\n";
    stdin.write_all(req1.as_bytes()).expect("write req1");
    stdin.flush().expect("flush");
    let mut _buf = String::new();
    stdout.read_line(&mut _buf).expect("read resp1");

    let req2 = "{\"jsonrpc\":\"2.0\",\"method\":\"hjkl_input\",\"params\":[\"iHi\"],\"id\":2}\n";
    stdin.write_all(req2.as_bytes()).expect("write req2");
    stdin.flush().expect("flush");
    _buf.clear();
    stdout.read_line(&mut _buf).expect("read resp2");

    // Drop stdin → EOF signal.
    drop(stdin);

    // Wait up to 2 seconds for clean exit.
    let start = std::time::Instant::now();
    loop {
        match child.try_wait().expect("try_wait") {
            Some(status) => {
                assert_eq!(status.code(), Some(0), "expected exit 0, got: {status}");
                return;
            }
            None => {
                if start.elapsed().as_secs() >= 2 {
                    let _ = child.kill();
                    panic!("hjkl --embed did not exit within 2 seconds after EOF");
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
    }
}

#[test]
fn embed_write_into_a_git_directory_is_refused() {
    let root = tempfile::tempdir().expect("tempdir");
    let git_dir = root.path().join(".git");
    std::fs::create_dir(&git_dir).expect("create .git");
    let config = git_dir.join("config");
    std::fs::write(&config, "original\n").expect("write config");
    let mut session = EmbedSession::spawn_in(root.path());
    session.request("hjkl_set_buffer", json!([["changed"]]));

    for cmd in ["w .git/config", "w .GIT/new", "saveas .git/new"] {
        let resp = session.request("hjkl_command", json!([cmd]));
        assert!(resp.get("error").is_some(), "{cmd}: {resp}");
    }
    // A bare `:w` of a buffer read from there.
    session.request("hjkl_command", json!(["e .git/config"]));
    session.request("hjkl_set_buffer", json!([["changed"]]));
    let resp = session.request("hjkl_command", json!(["w"]));
    assert!(resp.get("error").is_some(), "w: {resp}");

    assert_eq!(
        std::fs::read_to_string(&config).expect("read config"),
        "original\n"
    );
    assert_eq!(std::fs::read_dir(&git_dir).expect("read .git").count(), 1);

    // Control: the same session writes elsewhere.
    let resp = session.request("hjkl_command", json!(["w .gitignore"]));
    assert!(resp.get("error").is_none(), "{resp}");
    assert!(root.path().join(".gitignore").exists());
}

// ---------------------------------------------------------------------------
// The App seam: bar splitting, expansion, the command table, saves and quits
// ---------------------------------------------------------------------------

/// Every path below `dir`, files and directories alike.
fn all_entries(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut found = Vec::new();
    let Ok(read) = std::fs::read_dir(dir) else {
        return found;
    };
    for entry in read.flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.push(path.clone());
            found.extend(all_entries(&path));
        } else {
            found.push(path);
        }
    }
    found
}

/// Spawn an embed session in a tempdir with a single file, returning the
/// session, the directory and the home (XDG) directory.
fn session_with_file(
    name: &str,
    contents: &str,
) -> (EmbedSession, tempfile::TempDir, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(name), contents).unwrap();
    let session = EmbedSession::spawn_config(dir.path(), Some(home.path()), &[name], &[]);
    (session, dir, home)
}

/// `|` splits an ex line: the substitution runs, the write lands and the quit
/// ends the session, with no stray file named after the bar text.
#[test]
fn embed_command_bar_split_runs_every_segment() {
    let (mut s, dir, home) = session_with_file("bar.txt", "a\n");

    s.ok_command("s/a/b/ | w | q");
    let status = s.wait_exit("bar split");
    assert_eq!(status.code(), Some(0), "`:w | q` must exit 0: {status}");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("bar.txt")).unwrap(),
        "b\n",
        "`s/a/b/ | w` must substitute and write"
    );
    let names: Vec<String> = std::fs::read_dir(dir.path())
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, vec!["bar.txt".to_string()], "stray files: {names:?}");
    drop(home);
}

/// `%` in a file argument expands to the current file's name: `:w %` writes
/// the buffer's own file and creates no file called `%`.
#[test]
fn embed_command_percent_argument_expands_to_current_file() {
    let (mut s, dir, home) = session_with_file("percent.txt", "a\n");

    s.ok_command("s/a/b/");
    s.ok_command("w %");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("percent.txt")).unwrap(),
        "b\n",
        "`:w %` must write the current file"
    );
    let names: Vec<String> = std::fs::read_dir(dir.path())
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        names,
        vec!["percent.txt".to_string()],
        "no literal `%` file: {names:?}"
    );
    drop(home);
}

/// An app-table command (`:tabnext` is not in the `hjkl-ex` registry) runs
/// instead of reporting an unknown command.
#[test]
fn embed_command_runs_an_app_table_command() {
    let (mut s, _dir, home) = session_with_file("appcmd.txt", "a\n");

    s.ok_command("tabnext");
    let r = s.request("hjkl_get_mode", json!([]));
    assert_eq!(r["result"], "normal", "session must stay alive: {r}");
    drop(home);
}

/// `:Anvil` is an app-table command gated on the shell policy: embed without
/// `--allow-shell` refuses it with the shared needs-gate text.
#[test]
fn embed_anvil_is_refused_while_shell_is_disabled() {
    let (mut s, _dir, home) = session_with_file("anvil.txt", "a\n");

    let msg = s.err_command("Anvil install");
    assert!(
        msg.contains("shell commands are disabled"),
        "error must carry the shell-policy refusal; got: {msg:?}"
    );
    drop(home);
}

/// Unknown ex command reports E492 with the app's error text.
#[test]
fn embed_unknown_command_reports_e492() {
    let (mut s, _dir, home) = session_with_file("unknown.txt", "a\n");

    let msg = s.err_command("doesnotexist");
    assert!(
        msg.contains("E492: Not an editor command: :doesnotexist"),
        "error must carry the E492 text; got: {msg:?}"
    );
    // The session keeps serving after a failed command.
    let r = s.request("hjkl_get_mode", json!([]));
    assert_eq!(r["result"], "normal", "session died after bad command: {r}");
    drop(home);
}

/// `:s///c` needs a prompt, which an RPC origin cannot show: the command
/// errors and the buffer is unchanged.
#[test]
fn embed_refuses_substitute_confirm_without_a_prompt() {
    let (mut s, dir, home) = session_with_file("confirm.txt", "a\n");

    let msg = s.err_command("s/a/b/c");
    assert!(
        msg.contains("needs a prompt"),
        "error must explain the prompt refusal; got: {msg:?}"
    );
    let r = s.request("hjkl_get_buffer", json!([]));
    assert_eq!(r["result"], json!(["a"]), "buffer must be unchanged: {r}");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("confirm.txt")).unwrap(),
        "a\n"
    );
    drop(home);
}

/// `:set readonly` then `:w` refuses with E45 and leaves the disk alone.
#[test]
fn embed_refuses_write_to_a_readonly_buffer() {
    let (mut s, dir, home) = session_with_file("readonly.txt", "a\n");

    s.ok_command("set readonly");
    s.ok_command("s/a/b/");
    let msg = s.err_command("w");
    assert!(msg.contains("E45"), "error must carry E45; got: {msg:?}");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("readonly.txt")).unwrap(),
        "a\n",
        "a refused :w must leave the file unchanged"
    );
    drop(home);
}

/// A file changed on disk after load refuses `:w` with E13 and is not
/// overwritten.
#[test]
fn embed_refuses_write_when_file_changed_on_disk() {
    let (mut s, dir, home) = session_with_file("disk.txt", "original\n");
    // Wait until the child has loaded the original content before changing it.
    let r = s.request("hjkl_get_buffer", json!([]));
    assert_eq!(r["result"], json!(["original"]), "load: {r}");
    let path = dir.path().join("disk.txt");
    std::fs::write(&path, "changed on disk by someone else\n").unwrap();

    let msg = s.err_command("w");
    assert!(msg.contains("E13"), "error must carry E13; got: {msg:?}");
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "changed on disk by someone else\n",
        "a refused write must leave the changed file alone"
    );
    drop(home);
}

/// A dirty `:q` refuses with E37 and the session stays alive; `:q!` exits 0.
#[test]
fn embed_dirty_quit_refuses_and_force_quit_discards() {
    let (mut s, dir, home) = session_with_file("quit.txt", "a\n");

    s.ok_command("s/a/b/");
    let msg = s.err_command("q");
    assert!(msg.contains("E37"), "error must carry E37; got: {msg:?}");
    let r = s.request("hjkl_get_mode", json!([]));
    assert_eq!(r["result"], "normal", "refused :q must keep serving: {r}");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("quit.txt")).unwrap(),
        "a\n"
    );

    s.ok_command("q!");
    let status = s.wait_exit("q!");
    assert_eq!(status.code(), Some(0), "`:q!` must exit 0: {status}");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("quit.txt")).unwrap(),
        "a\n",
        "`:q!` discards the change"
    );
    drop(home);
}

/// `:x` writes only when the buffer is dirty: a clean `:x` quits without
/// touching a file that changed on disk, a dirty `:x` writes and exits.
#[test]
fn embed_x_writes_only_when_dirty() {
    // Clean: the disk file changed after load, and :x must not overwrite it.
    let (mut s, dir, home) = session_with_file("xclean.txt", "a\n");
    let r = s.request("hjkl_get_buffer", json!([]));
    assert_eq!(r["result"], json!(["a"]), "load: {r}");
    let clean_path = dir.path().join("xclean.txt");
    std::fs::write(&clean_path, "changed on disk\n").unwrap();
    s.ok_command("x");
    let status = s.wait_exit("clean :x");
    assert_eq!(status.code(), Some(0), "clean :x must exit 0: {status}");
    assert_eq!(
        std::fs::read_to_string(&clean_path).unwrap(),
        "changed on disk\n",
        "clean :x must not write"
    );
    drop(home);

    // Dirty: :x writes the change and exits.
    let (mut s, dir, home) = session_with_file("xdirty.txt", "a\n");
    s.ok_command("s/a/b/");
    s.ok_command("x");
    let status = s.wait_exit("dirty :x");
    assert_eq!(status.code(), Some(0), "dirty :x must exit 0: {status}");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("xdirty.txt")).unwrap(),
        "b\n",
        "dirty :x must write"
    );
    drop(home);
}

/// `:e other` opens the other file as a second buffer and switches to it:
/// the substitution and write land on the second file, and `:bprevious`
/// switches back to the first.
#[test]
fn embed_edit_opens_a_second_buffer() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("first.txt"), "a\n").unwrap();
    std::fs::write(dir.path().join("second.txt"), "x\n").unwrap();
    let mut s = EmbedSession::spawn_config(dir.path(), Some(home.path()), &["first.txt"], &[]);

    s.ok_command("e second.txt");
    let r = s.request("hjkl_get_buffer", json!([]));
    assert_eq!(r["result"], json!(["x"]), "`:e` must switch buffer: {r}");
    s.ok_command("s/x/y/");
    s.ok_command("w");
    s.ok_command("bprevious");
    s.ok_command("s/a/b/");
    s.ok_command("w");

    assert_eq!(
        std::fs::read_to_string(dir.path().join("second.txt")).unwrap(),
        "y\n",
        "commands after :e must edit the second buffer"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("first.txt")).unwrap(),
        "b\n",
        ":bprevious must switch back to the first buffer"
    );
    drop(home);
}

/// An embed App writes no swap file, creates no swap directory, and leaves no
/// cursor-store or undo file under the isolated XDG directories.
#[test]
fn embed_writes_no_swap_or_cursor_state() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("nostate.txt"), "a\n").unwrap();
    let mut s = EmbedSession::spawn_config(dir.path(), Some(home.path()), &["nostate.txt"], &[]);

    s.ok_command("s/a/b/");
    s.ok_command("w");
    s.ok_command("q");
    let status = s.wait_exit("clean quit");
    assert_eq!(status.code(), Some(0), "exit: {status}");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("nostate.txt")).unwrap(),
        "b\n"
    );

    let cache = all_entries(&home.path().join("cache"));
    let swaps: Vec<_> = cache
        .iter()
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().ends_with(".swp") || n == "swap")
        })
        .collect();
    assert!(swaps.is_empty(), "swap state written: {swaps:?}");
    let state = all_entries(&home.path().join("state"));
    assert!(state.is_empty(), "cross-session state written: {state:?}");
    drop(home);
}

/// The file named on the command line is opened wherever it is, even outside
/// the working directory (the launcher named it, not the RPC client).
#[test]
fn embed_opens_a_command_line_file_outside_the_cwd() {
    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let path = outside.path().join("outside.txt");
    std::fs::write(&path, "outside content\n").unwrap();

    let mut s = EmbedSession::spawn_config(
        dir.path(),
        Some(home.path()),
        &[path.to_str().unwrap()],
        &[],
    );

    let r = s.request("hjkl_get_buffer", json!([]));
    assert_eq!(
        r["result"],
        json!(["outside content"]),
        "the command-line file must open wherever it is: {r}"
    );
    drop(home);
}

/// A typed absolute path in `:e` is still refused under the RPC fs policy.
#[test]
fn embed_edit_refuses_a_typed_absolute_path() {
    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("inside.txt"), "inside\n").unwrap();
    let secret = outside.path().join("secret.txt");
    std::fs::write(&secret, "TOP SECRET\n").unwrap();
    let mut s = EmbedSession::spawn_config(dir.path(), Some(home.path()), &["inside.txt"], &[]);

    let msg = s.err_command(&format!("e {}", secret.display()));
    assert!(
        msg.contains("outside the working directory"),
        "error must carry the fs-policy refusal; got: {msg:?}"
    );
    let r = s.request("hjkl_get_buffer", json!([]));
    assert_eq!(
        r["result"],
        json!(["inside"]),
        "a refused :e must leave the buffer untouched: {r}"
    );
    drop(home);
}

/// The command-line file is read whole even under the RPC read cap, while a
/// later `:e` read is capped (so the capped file never becomes the buffer).
#[test]
fn embed_reads_the_command_line_file_whole_and_caps_later_opens() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let big = "x".repeat(256);
    let other = "y".repeat(256);
    std::fs::write(dir.path().join("big.txt"), format!("{big}\n")).unwrap();
    std::fs::write(dir.path().join("other.txt"), format!("{other}\n")).unwrap();
    let cap = "64";
    let mut s = EmbedSession::spawn_config(
        dir.path(),
        Some(home.path()),
        &["big.txt"],
        &[("HJKL_RPC_READ_CAP", cap)],
    );

    let r = s.request("hjkl_get_buffer", json!([]));
    assert_eq!(
        r["result"],
        json!([big]),
        "the command-line file must be read whole: {r}"
    );
    let msg = s.err_command("e other.txt");
    assert!(
        msg.contains("E484"),
        "a failed :e must report the open error; got: {msg:?}"
    );
    let r = s.request("hjkl_get_buffer", json!([]));
    assert_eq!(
        r["result"],
        json!([big]),
        "a later :e read must stay capped and leave the buffer on the first file: {r}"
    );
    drop(home);
}

/// An absolute command-line file inside the working directory is writable by a
/// bare `:w` (the App/nvim-api stored-name rule).
#[test]
fn embed_writes_back_an_absolute_command_line_file_inside_the_cwd() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let path = dir.path().join("abs_inside.txt");
    std::fs::write(&path, "a\n").unwrap();
    let mut s = EmbedSession::spawn_config(
        dir.path(),
        Some(home.path()),
        &[path.to_str().unwrap()],
        &[],
    );

    s.ok_command("s/a/b/");
    s.ok_command("w");
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "b\n",
        "a bare :w must write a stored absolute name inside the cwd"
    );
    drop(home);
}

/// A bare `:w` of an absolute command-line file outside the working directory
/// is refused and the file is left alone.
#[test]
fn embed_refuses_write_of_an_absolute_command_line_file_outside_the_cwd() {
    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let path = outside.path().join("abs_outside.txt");
    std::fs::write(&path, "a\n").unwrap();
    let mut s = EmbedSession::spawn_config(
        dir.path(),
        Some(home.path()),
        &[path.to_str().unwrap()],
        &[],
    );

    s.ok_command("s/a/b/");
    s.err_command("w");
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "a\n",
        "a refused bare :w must leave the outside file alone"
    );
    drop(home);
}

/// `:bd` on the last buffer replaces it with an empty `[No Name]` buffer and
/// keeps the session alive; the replaced buffer has no file to write.
#[test]
fn embed_bd_on_last_buffer_replaces_it_and_keeps_serving() {
    let (mut s, dir, home) = session_with_file("bd.txt", "a\n");

    s.ok_command("bd");
    let r = s.request("hjkl_get_buffer", json!([]));
    assert_eq!(
        r["result"],
        json!([""]),
        ":bd on the last buffer must leave an empty [No Name] buffer: {r}"
    );
    let msg = s.err_command("w");
    assert!(
        msg.contains("E32"),
        "the replaced [No Name] buffer has no file to write; got: {msg:?}"
    );
    let r = s.request("hjkl_get_mode", json!([]));
    assert_eq!(r["result"], "normal", "session must stay alive: {r}");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("bd.txt")).unwrap(),
        "a\n",
        "`:bd` must not touch the closed file"
    );
    drop(home);
}
