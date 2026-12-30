//! RPC origin: `nvim_command`, `nvim_set_keymap`, `nvim_del_keymap` and
//! `nvim_exec2` run commands as `Origin::Rpc`, so they never overwrite the
//! typed `@:` target or enter the ex history.

use super::*;
use rmpv::Value;

#[test]
fn rpc_commands_do_not_become_the_last_ex_command() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rpc_origin.txt");
    std::fs::write(&path, "a\nb\nc\nd\ne").unwrap();
    let mut app = build_app(Some(path)).unwrap();

    // A typed command is the `@:` target.
    app.dispatch_ex("3");
    assert_eq!(app.last_ex_command.as_deref(), Some("3"));
    assert_eq!(app.active_editor().cursor().0, 2, "typed :3 lands on row 2");

    // Move away and run RPC commands, the first of which moves the cursor.
    app.active_editor_mut().jump_cursor(0, 0);
    assert_ok(call(&mut app, "nvim_command", vec![Value::from("4")]));
    assert_eq!(app.active_editor().cursor().0, 3, "nvim_command must run");
    assert_ok(call(
        &mut app,
        "nvim_set_keymap",
        vec![
            Value::from("n"),
            Value::from("<leader>x"),
            Value::from(":4<CR>"),
            Value::Map(vec![]),
        ],
    ));
    assert_ok(call(
        &mut app,
        "nvim_del_keymap",
        vec![Value::from("n"), Value::from("<leader>x")],
    ));
    assert_ok(call(
        &mut app,
        "nvim_exec2",
        vec![Value::from("4"), Value::Map(vec![])],
    ));

    assert_eq!(
        app.last_ex_command.as_deref(),
        Some("3"),
        "RPC commands must not become the @: target"
    );
    assert_eq!(app.ex_history, vec!["3".to_string()]);
    assert_eq!(
        app.registers
            .lock()
            .unwrap()
            .read(':')
            .map(|s| s.text.clone()),
        Some("3".to_string()),
        "RPC commands must not overwrite the \": register"
    );

    // `@:` still repeats the typed command, not an RPC one.
    app.active_editor_mut().jump_cursor(0, 0);
    app.sync_viewport_from_editor();
    app.replay_last_ex();
    assert_eq!(
        app.active_editor().cursor().0,
        2,
        "@: must replay the typed :3"
    );
}

/// `nvim_command("s/a/b/c")` runs as `Origin::Rpc`, which cannot show the
/// confirm prompt: the call returns an error, no prompt opens and the buffer
/// is unchanged.
#[test]
fn rpc_command_refuses_a_substitute_prompt() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rpc_prompt.txt");
    std::fs::write(&path, "a\n").unwrap();
    let mut app = build_app(Some(path)).unwrap();
    let before = app.active_editor().buffer().as_string();

    let resp = call(&mut app, "nvim_command", vec![Value::from("s/a/b/c")]);

    let error = match &resp[2] {
        Value::Array(a) => a,
        other => panic!("expected an RPC error array, got {other:?}"),
    };
    assert_eq!(
        error[1].as_str(),
        Some("E: :s///c needs a prompt, which this caller cannot show"),
        "nvim_command must report the refusal"
    );
    assert!(
        app.confirming_substitute.is_none(),
        "an RPC command must not open a confirm prompt"
    );
    assert_eq!(
        app.active_editor().buffer().as_string(),
        before,
        "the buffer must be unchanged"
    );
}

/// `nvim_exec2("s/a/b/c")` refuses the same way: an error response, no prompt
/// and an unchanged buffer.
#[test]
fn rpc_exec2_refuses_a_substitute_prompt() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rpc_exec2_prompt.txt");
    std::fs::write(&path, "a\n").unwrap();
    let mut app = build_app(Some(path)).unwrap();
    let before = app.active_editor().buffer().as_string();

    let resp = call(
        &mut app,
        "nvim_exec2",
        vec![Value::from("s/a/b/c"), Value::Map(vec![])],
    );

    let error = match &resp[2] {
        Value::Array(a) => a,
        other => panic!("expected an RPC error array, got {other:?}"),
    };
    assert_eq!(
        error[1].as_str(),
        Some("E: :s///c needs a prompt, which this caller cannot show"),
        "nvim_exec2 must report the refusal"
    );
    assert!(
        app.confirming_substitute.is_none(),
        "nvim_exec2 must not open a confirm prompt"
    );
    assert_eq!(
        app.active_editor().buffer().as_string(),
        before,
        "the buffer must be unchanged"
    );
}
