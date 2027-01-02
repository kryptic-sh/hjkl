//! Termcode, exec2, feedkeys, keymap, and visual getpos/line/col tests.

use super::super::input::replace_termcodes;
use super::super::params::map_get;
use super::*;
use hjkl_vim::VimEditorExt;
use rmpv::Value;

// ── Phase C3 tests ────────────────────────────────────────────────────────

// ── nvim_replace_termcodes ─────────────────────────────────────────────

#[test]
fn test_replace_termcodes_cr() {
    assert_eq!(replace_termcodes("<CR>"), "\r");
    assert_eq!(replace_termcodes("<Enter>"), "\r");
    assert_eq!(replace_termcodes("<Return>"), "\r");
    // Case-insensitive.
    assert_eq!(replace_termcodes("<cr>"), "\r");
}

#[test]
fn test_replace_termcodes_esc() {
    assert_eq!(replace_termcodes("<Esc>"), "\x1b");
    assert_eq!(replace_termcodes("<ESC>"), "\x1b");
}

#[test]
fn test_replace_termcodes_lt() {
    // "<lt>" → literal "<"; "a<lt>b" → "a<b"
    assert_eq!(replace_termcodes("a<lt>b"), "a<b");
}

#[test]
fn test_replace_termcodes_ctrl_a() {
    // <C-a> → 0x01
    assert_eq!(replace_termcodes("<C-a>"), "\x01");
    // <C-z> → 0x1A
    assert_eq!(replace_termcodes("<C-z>"), "\x1a");
}

#[test]
fn test_replace_termcodes_unknown_tag_passthrough() {
    // Unrecognised tags are left as-is.
    assert_eq!(replace_termcodes("<F1>"), "<F1>");
    assert_eq!(replace_termcodes("<M-a>"), "<M-a>");
}

// via dispatch
#[test]
fn test_nvim_replace_termcodes_via_api() {
    let mut app = build_app(None).unwrap();

    let resp = call(
        &mut app,
        "nvim_replace_termcodes",
        vec![
            Value::from("<CR>"),
            Value::Boolean(false),
            Value::Boolean(false),
            Value::Boolean(true),
        ],
    );
    let result = match assert_ok(resp) {
        Value::String(s) => s.as_str().unwrap_or("").to_owned(),
        other => panic!("expected string, got {other:?}"),
    };
    assert_eq!(result, "\r", "nvim_replace_termcodes('<CR>') should be \\r");
}

// ── nvim_exec2 ────────────────────────────────────────────────────────

#[test]
fn test_nvim_exec2_set_options() {
    let mut app = build_app(None).unwrap();

    // Execute two set commands via nvim_exec2.
    let resp = call(
        &mut app,
        "nvim_exec2",
        vec![Value::from("set shiftwidth=4\nset number"), Value::Nil],
    );
    // nvim_exec2 returns a dict, not Nil.
    assert_ok(resp);

    // Verify shiftwidth=4 via nvim_get_option_value.
    let sw = assert_ok(call(
        &mut app,
        "nvim_get_option_value",
        vec![Value::from("shiftwidth"), Value::Nil],
    ));
    assert_eq!(
        sw,
        Value::Integer(rmpv::Integer::from(4i64)),
        "shiftwidth should be 4 after nvim_exec2"
    );

    // Verify number=true via nvim_get_option_value.
    let nu = assert_ok(call(
        &mut app,
        "nvim_get_option_value",
        vec![Value::from("number"), Value::Nil],
    ));
    assert_eq!(
        nu,
        Value::Boolean(true),
        "number should be true after nvim_exec2"
    );
}

#[test]
fn test_nvim_exec2_returns_dict() {
    let mut app = build_app(None).unwrap();

    // Without output option → empty map.
    let result = assert_ok(call(
        &mut app,
        "nvim_exec2",
        vec![Value::from("set tabstop=2"), Value::Nil],
    ));
    match &result {
        Value::Map(m) => assert!(m.is_empty(), "no opts → empty map"),
        other => panic!("expected map, got {other:?}"),
    }

    // With output=true → map with "output" key.
    let result2 = assert_ok(call(
        &mut app,
        "nvim_exec2",
        vec![
            Value::from("set tabstop=2"),
            Value::Map(vec![(Value::from("output"), Value::Boolean(true))]),
        ],
    ));
    match &result2 {
        Value::Map(m) => {
            let out = map_get(m, "output");
            assert!(
                out.is_some(),
                "opts.output=true → 'output' key should be present"
            );
        }
        other => panic!("expected map, got {other:?}"),
    }
}

// ── nvim_command error reporting ─────────────────────────────────────

/// `nvim_command` must answer with an RPC error when the command failed: an
/// unknown command and a `:w` on an unnamed buffer are both failures.
#[test]
fn nvim_command_reports_command_errors() {
    let mut app = build_app(None).unwrap();

    let resp = call(
        &mut app,
        "nvim_command",
        vec![Value::from("definitely_not_a_command")],
    );
    let msg = match &resp[2] {
        Value::Array(a) => a[1].as_str().unwrap_or_default().to_string(),
        other => panic!("expected an error array, got {other:?}"),
    };
    assert!(
        msg.contains("E492"),
        "unknown command must report E492, got: {msg:?}"
    );

    let resp = call(&mut app, "nvim_command", vec![Value::from("w")]);
    let msg = match &resp[2] {
        Value::Array(a) => a[1].as_str().unwrap_or_default().to_string(),
        other => panic!("expected an error array for failing :w, got {other:?}"),
    };
    assert!(
        msg.contains("E32"),
        "unnamed :w must report E32, got: {msg:?}"
    );

    let resp = call(&mut app, "nvim_command", vec![Value::from("set number")]);
    assert_eq!(resp[2], Value::Nil, "a successful command must not error");
    assert!(
        app.active_editor().settings().number,
        "the successful command must still run"
    );
}

/// `nvim_command` splits a bar-separated line and runs every command.
#[test]
fn nvim_command_runs_bar_separated_commands() {
    let mut app = build_app(None).unwrap();

    let resp = call(
        &mut app,
        "nvim_command",
        vec![Value::from("set number | set relativenumber")],
    );

    assert_eq!(
        resp[2],
        Value::Nil,
        "a successful split line must not error"
    );
    assert!(app.active_editor().settings().number);
    assert!(app.active_editor().settings().relativenumber);
}

// ── nvim_exec2 stops on exit and on an error ────────────────────────

/// `nvim_exec2` stops a bar-separated line at an error: the segment after the
/// failing one must not run, and a split line with no error runs both.
#[test]
fn nvim_exec2_splits_bar_separated_lines_and_stops_at_an_error() {
    let mut app = build_app(None).unwrap();

    let resp = call(
        &mut app,
        "nvim_exec2",
        vec![
            Value::from("set number | definitely_not_a_command | set relativenumber"),
            Value::Nil,
        ],
    );
    let msg = match &resp[2] {
        Value::Array(a) => a[1].as_str().unwrap_or_default().to_string(),
        other => panic!("expected an error array, got {other:?}"),
    };
    assert!(msg.contains("E492"), "expected E492, got: {msg:?}");
    assert!(
        app.active_editor().settings().number,
        "the segment before the error must run"
    );
    assert!(
        !app.active_editor().settings().relativenumber,
        "the segment after the error must not run"
    );

    let mut app = build_app(None).unwrap();
    assert_ok(call(
        &mut app,
        "nvim_exec2",
        vec![Value::from("set number | set relativenumber"), Value::Nil],
    ));
    assert!(app.active_editor().settings().number);
    assert!(app.active_editor().settings().relativenumber);
}

/// `nvim_exec2` stops at the first line that asks for exit: the lines after
/// `:q` must not run.
#[test]
fn nvim_exec2_stops_after_quit() {
    let mut app = build_app(None).unwrap();
    let before = app.active_editor().settings().shiftwidth;

    let mut out: Vec<u8> = Vec::new();
    let mut quit = false;
    dispatch(
        &mut app,
        &mut quit,
        "nvim_exec2",
        &Value::Array(vec![Value::from("q\nset shiftwidth=9"), Value::Nil]),
        &mut out,
        1,
    )
    .expect("dispatch error");
    let resp = decode_response(&out);
    assert_ok(resp);
    assert!(quit, "exec2 must report the quit to the run loop");
    assert_eq!(
        app.active_editor().settings().shiftwidth,
        before,
        "the line after :q must not run"
    );
}

// ── nvim_feedkeys ─────────────────────────────────────────────────────

#[test]
fn test_nvim_feedkeys_insert_x_then_escape() {
    // Start in Normal mode; feed "ix<Esc>" → insert 'x' then return to Normal.
    // The buffer's first line should gain an 'x' at the start.
    let mut app = build_app(None).unwrap();

    // Set a known initial buffer content.
    let buf = assert_ok(call(&mut app, "nvim_get_current_buf", vec![]));
    assert_ok(call(
        &mut app,
        "nvim_buf_set_lines",
        vec![
            buf,
            Value::from(0i64),
            Value::from(-1i64),
            Value::Boolean(false),
            Value::Array(vec![Value::from("hello")]),
        ],
    ));

    // Feed "ix<Esc>" — enter insert, type 'x', escape back to normal.
    let resp = call(
        &mut app,
        "nvim_feedkeys",
        vec![
            Value::from("ix<Esc>"),
            Value::from("n"),
            Value::Boolean(false),
        ],
    );
    assert_ok(resp);

    // The first line should now start with 'x'.
    let line_resp = call(&mut app, "nvim_get_current_line", vec![]);
    let line = match assert_ok(line_resp) {
        Value::String(s) => s.as_str().unwrap_or("").to_owned(),
        other => panic!("expected string, got {other:?}"),
    };
    assert!(
        line.contains('x'),
        "line should contain 'x' after feedkeys('ix<Esc>'), got: {line:?}"
    );
}

// ── nvim_input / nvim_feedkeys take the key route ─────────────────────

/// `nvim_input(":w\r")` opens the command line through the key route and
/// writes the buffer's file; the call still reports `keys.len()` bytes.
#[test]
fn nvim_input_runs_a_command_line_command() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nvim_input_write.txt");
    std::fs::write(&path, "old\n").unwrap();
    let mut app = build_app(Some(path.clone())).unwrap();

    assert_ok(call(
        &mut app,
        "nvim_command",
        vec![Value::from("s/old/new/")],
    ));
    let len = assert_ok(call(&mut app, "nvim_input", vec![Value::from(":w\r")]));
    assert_eq!(
        len,
        Value::from(3i64),
        "nvim_input must report the bytes accepted"
    );
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "new\n",
        "nvim_input(':w\\r') must write the file"
    );
}

/// `nvim_input(":s/a/b/c\r")` runs as `Origin::Rpc`, which cannot show the
/// confirm prompt: the call itself succeeds (nvim_input reports no command
/// errors), the prompt never opens and the buffer is unchanged.
#[test]
fn nvim_input_refuses_a_substitute_prompt() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nvim_input_prompt.txt");
    std::fs::write(&path, "a\n").unwrap();
    let mut app = build_app(Some(path)).unwrap();
    let before = app.active_editor().buffer().as_string();

    assert_ok(call(
        &mut app,
        "nvim_input",
        vec![Value::from(":s/a/b/c\r")],
    ));

    assert!(
        app.confirming_substitute.is_none(),
        "nvim_input must not open a confirm prompt"
    );
    assert!(
        app.command_field.is_none(),
        "the command prompt must close on its <CR>"
    );
    assert_eq!(
        app.active_editor().buffer().as_string(),
        before,
        "the refused substitute must leave the buffer unchanged"
    );
    let msgs: Vec<&str> = app.bus.history().map(|h| h.body.as_str()).collect();
    assert!(
        msgs.iter().any(|m| m.contains("needs a prompt")),
        "the refusal must be reported; got: {msgs:?}"
    );
}

/// A mapping is expanded for keys `nvim_input` feeds, as for typed keys.
#[test]
fn nvim_input_expands_a_mapping() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nvim_input_map.txt");
    std::fs::write(&path, "old\n").unwrap();
    let mut app = build_app(Some(path.clone())).unwrap();

    assert_ok(call(
        &mut app,
        "nvim_command",
        vec![Value::from("s/old/new/")],
    ));
    assert_ok(call(
        &mut app,
        "nvim_set_keymap",
        vec![
            Value::from("n"),
            Value::from("Q"),
            Value::from(":w<CR>"),
            Value::Map(vec![]),
        ],
    ));
    assert_ok(call(&mut app, "nvim_input", vec![Value::from("Q")]));
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "new\n",
        "nvim_input('Q') must run the mapped `:w<CR>`"
    );
}

/// A LF byte in the key string commits the command line like CR: nvim treats
/// `\n` as `\r`.
#[test]
fn nvim_input_runs_a_command_line_command_ending_in_lf() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nvim_input_lf_write.txt");
    std::fs::write(&path, "old\n").unwrap();
    let mut app = build_app(Some(path.clone())).unwrap();

    assert_ok(call(
        &mut app,
        "nvim_command",
        vec![Value::from("s/old/new/")],
    ));
    let len = assert_ok(call(&mut app, "nvim_input", vec![Value::from(":w\n")]));
    assert_eq!(len, Value::from(3i64), "nvim_input reports bytes accepted");
    assert!(
        app.command_field.is_none(),
        "the command prompt must close on its LF"
    );
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "new\n",
        "nvim_input(':w\\n') must write the file"
    );
}

/// A LF in insert mode is Enter: it splits the line and applies autoindent,
/// rather than being inserted as a literal character.
#[test]
fn nvim_input_insert_lf_splits_with_autoindent() {
    let mut app = build_app(None).unwrap();

    assert_ok(call(
        &mut app,
        "nvim_input",
        vec![Value::from("i  foo\nbar<Esc>")],
    ));

    assert_eq!(
        app.active_editor().buffer().as_string(),
        "  foo\n  bar",
        "the LF must split the line and autoindent the new one"
    );
    assert_eq!(
        call_get_mode(&mut app),
        "n",
        "<Esc> must return to Normal mode"
    );
}

/// A mapping triggered by an RPC key replays its rhs as `Origin::Mapping`:
/// it may open a prompt, and the next RPC key answers it.
#[test]
fn nvim_input_mapping_may_answer_its_own_prompt() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nvim_input_map_prompt.txt");
    std::fs::write(&path, "a\n").unwrap();
    let mut app = build_app(Some(path)).unwrap();

    assert_ok(call(
        &mut app,
        "nvim_set_keymap",
        vec![
            Value::from("n"),
            Value::from("Q"),
            Value::from(":s/a/b/c<CR>"),
            Value::Map(vec![]),
        ],
    ));
    assert_ok(call(&mut app, "nvim_input", vec![Value::from("Q")]));
    assert!(
        app.confirming_substitute.is_some(),
        "the mapping's rhs runs as Origin::Mapping and opens the confirm prompt"
    );
    assert_eq!(
        app.active_editor().buffer().as_string(),
        "a",
        "nothing is substituted before the prompt is answered"
    );

    assert_ok(call(&mut app, "nvim_input", vec![Value::from("y")]));
    assert!(app.confirming_substitute.is_none());
    assert_eq!(
        app.active_editor().buffer().as_string(),
        "b",
        "the RPC key 'y' answers the mapping's confirm prompt"
    );
}

/// A quit requested by keys `nvim_input` feeds ends the loop and the keys
/// after the quit do not run.
#[test]
fn nvim_input_reports_a_quit_and_stops() {
    let mut app = build_app(None).unwrap();
    let before = app.active_editor().settings().shiftwidth;

    let mut out: Vec<u8> = Vec::new();
    let mut quit = false;
    dispatch(
        &mut app,
        &mut quit,
        "nvim_input",
        &Value::Array(vec![Value::from(":q\r:set shiftwidth=9\r")]),
        &mut out,
        1,
    )
    .expect("dispatch error");
    assert_ok(decode_response(&out));
    assert!(quit, "nvim_input must report the quit to the run loop");
    assert_eq!(
        app.active_editor().settings().shiftwidth,
        before,
        "the keys after :q must not run"
    );
}

/// `nvim_feedkeys(":w\r")` runs the command line through the key route and
/// writes the buffer's file.
#[test]
fn nvim_feedkeys_runs_a_command_line_command() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nvim_feedkeys_write.txt");
    std::fs::write(&path, "old\n").unwrap();
    let mut app = build_app(Some(path.clone())).unwrap();

    assert_ok(call(
        &mut app,
        "nvim_command",
        vec![Value::from("s/old/new/")],
    ));
    assert_ok(call(
        &mut app,
        "nvim_feedkeys",
        vec![Value::from(":w\r"), Value::from("n"), Value::Boolean(false)],
    ));
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "new\n",
        "nvim_feedkeys(':w\\r') must write the file"
    );
}

/// `nvim_feedkeys` expands a mapping, and a quit it requests ends the loop.
#[test]
fn nvim_feedkeys_expands_a_mapping_and_reports_a_quit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nvim_feedkeys_map.txt");
    std::fs::write(&path, "old\n").unwrap();
    let mut app = build_app(Some(path.clone())).unwrap();

    assert_ok(call(
        &mut app,
        "nvim_command",
        vec![Value::from("s/old/new/")],
    ));
    assert_ok(call(
        &mut app,
        "nvim_set_keymap",
        vec![
            Value::from("n"),
            Value::from("Q"),
            Value::from(":w<CR>"),
            Value::Map(vec![]),
        ],
    ));
    assert_ok(call(
        &mut app,
        "nvim_feedkeys",
        vec![Value::from("Q"), Value::from("n"), Value::Boolean(false)],
    ));
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "new\n",
        "nvim_feedkeys('Q') must run the mapped `:w<CR>`"
    );

    let mut app = build_app(None).unwrap();
    let mut out: Vec<u8> = Vec::new();
    let mut quit = false;
    dispatch(
        &mut app,
        &mut quit,
        "nvim_feedkeys",
        &Value::Array(vec![
            Value::from(":q\r"),
            Value::from("n"),
            Value::Boolean(false),
        ]),
        &mut out,
        1,
    )
    .expect("dispatch error");
    assert_ok(decode_response(&out));
    assert!(quit, "nvim_feedkeys must report the quit to the run loop");
}

// ── nvim_set_keymap / nvim_del_keymap ────────────────────────────────

#[test]
fn test_nvim_set_keymap_returns_ok() {
    let mut app = build_app(None).unwrap();

    // nvim_set_keymap("n", "Q", "dd", {}) → ok(Nil)
    let resp = call(
        &mut app,
        "nvim_set_keymap",
        vec![
            Value::from("n"),
            Value::from("Q"),
            Value::from("dd"),
            Value::Map(vec![]),
        ],
    );
    assert_ok(resp);
}

#[test]
fn test_nvim_set_keymap_noremap_and_del() {
    let mut app = build_app(None).unwrap();

    // Set a noremap.
    let set_resp = call(
        &mut app,
        "nvim_set_keymap",
        vec![
            Value::from("n"),
            Value::from("Q"),
            Value::from("dd"),
            Value::Map(vec![(Value::from("noremap"), Value::Boolean(true))]),
        ],
    );
    assert_ok(set_resp);

    // The mapping should have been registered (user_keymap_records contains it).
    assert!(
        app.user_keymap_records
            .iter()
            .any(|r| matches!(r.mode, crate::app::keymap::MapMode::Normal)),
        "Normal mode record should exist after set_keymap"
    );

    // Delete the mapping.
    let del_resp = call(
        &mut app,
        "nvim_del_keymap",
        vec![Value::from("n"), Value::from("Q")],
    );
    assert_ok(del_resp);
}

/// A `|` in the arguments is a key of the mapping, not the end of a command.
#[test]
fn nvim_set_keymap_keeps_a_bar_in_the_mapping() {
    let mut app = build_app(None).unwrap();

    let resp = call(
        &mut app,
        "nvim_set_keymap",
        vec![
            Value::from("n"),
            Value::from("g|"),
            Value::from("a|set ts=3"),
            Value::Map(vec![]),
        ],
    );
    assert_ok(resp);
    assert_ne!(app.active_editor().settings().tabstop, 3);
    assert_eq!(app.user_keymap_records.len(), 1);
    assert_eq!(app.user_keymap_records[0].rhs.len(), "a|set ts=3".len());

    let resp = call(
        &mut app,
        "nvim_del_keymap",
        vec![Value::from("n"), Value::from("g|")],
    );
    assert_ok(resp);
    assert!(app.user_keymap_records.is_empty());
}

/// Deleting a mapping that does not exist reports the dispatcher's E31 error
/// over RPC instead of answering success.
#[test]
fn nvim_del_keymap_missing_mapping_reports_error() {
    let mut app = build_app(None).unwrap();

    let resp = call(
        &mut app,
        "nvim_del_keymap",
        vec![Value::from("n"), Value::from("zzz")],
    );
    let msg = match &resp[2] {
        Value::Array(a) => a[1].as_str().unwrap_or_default().to_string(),
        other => panic!("expected an error array, got {other:?}"),
    };
    assert!(
        msg.contains("E31"),
        "deleting a missing mapping must report E31, got: {msg:?}"
    );
}

#[test]
fn test_nvim_set_keymap_insert_mode() {
    let mut app = build_app(None).unwrap();

    let resp = call(
        &mut app,
        "nvim_set_keymap",
        vec![
            Value::from("i"),
            Value::from("<C-s>"),
            Value::from("<Esc>:w<CR>"),
            Value::Map(vec![]),
        ],
    );
    assert_ok(resp);

    // Insert-mode record exists.
    assert!(
        app.user_keymap_records
            .iter()
            .any(|r| matches!(r.mode, crate::app::keymap::MapMode::Insert)),
        "Insert mode record should exist"
    );
}

// ── getpos / line("v") / col("v") ─────────────────────────────────────

/// Helper: decode `getpos` result into (bufnum, lnum, col, off).
fn decode_getpos(v: Value) -> (i64, i64, i64, i64) {
    match v {
        Value::Array(arr) if arr.len() == 4 => {
            let n = |v: &Value| match v {
                Value::Integer(i) => i.as_i64().unwrap_or(0),
                _ => panic!("expected integer in getpos result, got {v:?}"),
            };
            (n(&arr[0]), n(&arr[1]), n(&arr[2]), n(&arr[3]))
        }
        other => panic!("getpos: expected 4-element array, got {other:?}"),
    }
}

fn call_getpos(app: &mut crate::app::App, expr: &str) -> (i64, i64, i64, i64) {
    let resp = call(
        app,
        "nvim_call_function",
        vec![Value::from("getpos"), Value::Array(vec![Value::from(expr)])],
    );
    decode_getpos(assert_ok(resp))
}

fn call_line(app: &mut crate::app::App, expr: &str) -> i64 {
    let resp = call(
        app,
        "nvim_call_function",
        vec![Value::from("line"), Value::Array(vec![Value::from(expr)])],
    );
    match assert_ok(resp) {
        Value::Integer(n) => n.as_i64().unwrap(),
        other => panic!("line({expr}): expected integer, got {other:?}"),
    }
}

fn call_col(app: &mut crate::app::App, expr: &str) -> i64 {
    let resp = call(
        app,
        "nvim_call_function",
        vec![Value::from("col"), Value::Array(vec![Value::from(expr)])],
    );
    match assert_ok(resp) {
        Value::Integer(n) => n.as_i64().unwrap(),
        other => panic!("col({expr}): expected integer, got {other:?}"),
    }
}

fn call_get_mode(app: &mut crate::app::App) -> String {
    let resp = call(app, "nvim_get_mode", vec![]);
    match assert_ok(resp) {
        Value::Map(pairs) => {
            for (k, v) in pairs {
                if k == Value::from("mode") {
                    return match v {
                        Value::String(s) => s.as_str().unwrap_or("").to_owned(),
                        other => panic!("mode is not a string: {other:?}"),
                    };
                }
            }
            panic!("nvim_get_mode: no 'mode' key");
        }
        other => panic!("nvim_get_mode: expected map, got {other:?}"),
    }
}

/// Set up a 3-line buffer via nvim_buf_set_lines so we have text to
/// position the cursor on.
fn setup_buffer(app: &mut crate::app::App) {
    let buf = {
        let resp = call(app, "nvim_get_current_buf", vec![]);
        assert_ok(resp)
    };
    let lines = Value::Array(vec![
        Value::from("hello world"),
        Value::from("second line"),
        Value::from("third"),
    ]);
    let resp = call(
        app,
        "nvim_buf_set_lines",
        vec![
            buf,
            Value::from(0i64),
            Value::from(-1i64),
            Value::Boolean(false),
            lines,
        ],
    );
    assert_ok(resp);
}

#[test]
fn test_getpos_no_selection_equals_cursor() {
    // With no active visual selection, getpos("v") must equal getpos(".").
    let mut app = build_app(None).unwrap();
    setup_buffer(&mut app);

    // Move cursor to row=1 (2nd line, 0-based), col=3 (0-based).
    // nvim_win_set_cursor takes [lnum(1-based), byte-col].
    // Col 3 is ASCII so byte-col == char-col.
    let win = {
        let resp = call(&mut app, "nvim_get_current_win", vec![]);
        assert_ok(resp)
    };
    {
        let resp = call(
            &mut app,
            "nvim_win_set_cursor",
            vec![
                win,
                Value::Array(vec![Value::from(2i64), Value::from(3i64)]),
            ],
        );
        assert_ok(resp);
    }

    // Normal mode: getpos("v") == getpos(".") == [0, 2, 4, 0] (1-based)
    let pos_dot = call_getpos(&mut app, ".");
    let pos_v = call_getpos(&mut app, "v");
    assert_eq!(pos_dot, (0, 2, 4, 0), "getpos('.') mismatch");
    assert_eq!(
        pos_v, pos_dot,
        "getpos('v') should equal getpos('.') when not in visual"
    );

    // line("v") and col("v") should also agree
    assert_eq!(
        call_line(&mut app, "v"),
        2,
        "line('v') should equal line('.') outside visual"
    );
    assert_eq!(
        call_col(&mut app, "v"),
        4,
        "col('v') should equal col('.') outside visual"
    );
}

#[test]
fn test_getpos_active_visual_selection() {
    // Drive the engine directly into charwise Visual mode:
    //   anchor at (0, 2) → getpos("v") = [0, 1, 3, 0]
    //   cursor at (0, 5) → getpos(".") = [0, 1, 6, 0]
    let mut app = build_app(None).unwrap();
    setup_buffer(&mut app);

    {
        let ed = app.active_editor_mut();
        // Place cursor at (0, 2) and enter Visual — this becomes the anchor.
        ed.set_cursor_doc(0, 2);
        ed.enter_visual_char();
        // Now move the caret to (0, 5); anchor stays at (0, 2).
        ed.set_cursor_doc(0, 5);
    }

    // Verify mode is "v".
    assert_eq!(
        call_get_mode(&mut app),
        "v",
        "nvim_get_mode should return 'v' in Visual"
    );

    // getpos(".") → cursor (0-based row=0, char-col=5) → [0, 1, 6, 0]
    let pos_dot = call_getpos(&mut app, ".");
    assert_eq!(
        pos_dot,
        (0, 1, 6, 0),
        "getpos('.') should be cursor position"
    );

    // getpos("v") → anchor (0-based row=0, char-col=2) → [0, 1, 3, 0]
    let pos_v = call_getpos(&mut app, "v");
    assert_eq!(pos_v, (0, 1, 3, 0), "getpos('v') should be visual anchor");

    // line("v") / col("v") must agree with getpos("v")
    assert_eq!(
        call_line(&mut app, "v"),
        1,
        "line('v') should be anchor row (1-based)"
    );
    assert_eq!(
        call_col(&mut app, "v"),
        3,
        "col('v') should be anchor col (1-based char-col)"
    );

    // Sanity: line(".") / col(".") still agree with getpos(".")
    assert_eq!(
        call_line(&mut app, "."),
        1,
        "line('.') should be cursor row"
    );
    assert_eq!(call_col(&mut app, "."), 6, "col('.') should be cursor col");
}
