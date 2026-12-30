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
