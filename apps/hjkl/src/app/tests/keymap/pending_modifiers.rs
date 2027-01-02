//! The key that completes a pending chord, when it carries a modifier or is not
//! a character. Keys go the way typed ones do. Expected text is neovim's.

use super::super::*;

const TEXT: &str = "one two three\nfour five six\nseven eight nine";

fn app_at(row: usize, col: usize) -> App {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, TEXT);
    app.active_editor_mut().jump_cursor(row, col);
    app
}

fn typed(app: &mut App, keys: &str) {
    for c in keys.chars() {
        macro_key_seq(app, &[ck(c)]);
    }
}

fn press(app: &mut App, code: KeyCode, modifiers: KeyModifiers) {
    macro_key_seq(app, &[KeyEvent::new(code, modifiers)]);
}

fn text(app: &App) -> String {
    app.active_editor().buffer().as_string()
}

fn register(app: &App, name: char) -> Option<String> {
    app.active_editor()
        .with_registers(|r| r.read(name).map(|s| s.text.clone()))
        .filter(|text| !text.is_empty())
}

#[test]
fn an_operator_takes_a_cursor_key_as_its_motion() {
    for (keys, code, modifiers, want) in [
        (
            "d",
            KeyCode::Right,
            KeyModifiers::NONE,
            "one wo three\nfour five six\nseven eight nine",
        ),
        (
            "2d",
            KeyCode::Right,
            KeyModifiers::NONE,
            "one o three\nfour five six\nseven eight nine",
        ),
        (
            "d",
            KeyCode::Left,
            KeyModifiers::NONE,
            "onetwo three\nfour five six\nseven eight nine",
        ),
        ("d", KeyCode::Down, KeyModifiers::NONE, "seven eight nine"),
        (
            "d",
            KeyCode::End,
            KeyModifiers::NONE,
            "one \nfour five six\nseven eight nine",
        ),
        (
            "d",
            KeyCode::Home,
            KeyModifiers::NONE,
            "two three\nfour five six\nseven eight nine",
        ),
        (
            "d",
            KeyCode::Right,
            KeyModifiers::SHIFT,
            "one three\nfour five six\nseven eight nine",
        ),
    ] {
        let mut app = app_at(0, 4);
        typed(&mut app, keys);
        press(&mut app, code, modifiers);
        assert_eq!(text(&app), want, "{keys}{code:?}");
        assert!(app.pending_state.is_none(), "{keys}{code:?}");
        assert_eq!(app.active_editor().vim_mode(), VimMode::Normal);
    }
}

#[test]
fn a_change_over_an_arrow_enters_insert() {
    let mut app = app_at(0, 4);
    typed(&mut app, "c");
    press(&mut app, KeyCode::Right, KeyModifiers::NONE);
    assert_eq!(app.active_editor().vim_mode(), VimMode::Insert);
    typed(&mut app, "Z");
    assert_eq!(text(&app), "one Zwo three\nfour five six\nseven eight nine");
}

#[test]
fn a_cancelled_operator_drops_its_counts_and_register() {
    for (code, modifiers) in [
        (KeyCode::Char('d'), KeyModifiers::CONTROL),
        (KeyCode::Char('x'), KeyModifiers::CONTROL),
        (KeyCode::Char('w'), KeyModifiers::ALT),
        (KeyCode::F(5), KeyModifiers::NONE),
        (KeyCode::PageDown, KeyModifiers::NONE),
        (KeyCode::Delete, KeyModifiers::NONE),
        (KeyCode::Tab, KeyModifiers::NONE),
    ] {
        let mut app = app_at(0, 4);
        typed(&mut app, "\"a3d2");
        press(&mut app, code, modifiers);
        assert!(app.pending_state.is_none(), "{code:?}");
        assert_eq!(text(&app), TEXT, "{code:?}");
        assert_eq!(app.active_editor().cursor(), (0, 4), "{code:?}");
        assert_eq!(app.active_editor().vim_mode(), VimMode::Normal);

        // `x` is a fresh command: one character, into no named register.
        typed(&mut app, "x");
        assert_eq!(
            text(&app),
            "one wo three\nfour five six\nseven eight nine",
            "{code:?}"
        );
        assert_eq!(register(&app, 'a'), None, "{code:?}");
    }
}

#[test]
fn a_cancel_drops_the_count_typed_before_a_register() {
    let mut app = app_at(0, 4);
    typed(&mut app, "3\"");
    press(&mut app, KeyCode::Char('r'), KeyModifiers::CONTROL);
    typed(&mut app, "x");
    assert_eq!(text(&app), "one wo three\nfour five six\nseven eight nine");
}

#[test]
fn esc_drops_a_named_register() {
    let mut app = app_at(0, 4);
    typed(&mut app, "\"a");
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    typed(&mut app, "x");
    assert_eq!(register(&app, 'a'), None);
}

#[test]
fn r_writes_the_control_character_and_not_the_letter() {
    let mut app = app_at(0, 4);
    typed(&mut app, "r");
    press(&mut app, KeyCode::Char('x'), KeyModifiers::CONTROL);
    assert_eq!(
        text(&app),
        "one \u{18}wo three\nfour five six\nseven eight nine"
    );
}

#[test]
fn r_tab_follows_expandtab() {
    for (set, want) in [
        // Two tab stops of spaces after the one typed in the text.
        (
            "set expandtab softtabstop=4 tabstop=4",
            "one         o three",
        ),
        ("set noexpandtab", "one \t\to three"),
    ] {
        let mut app = app_at(0, 4);
        run_typed_ex(&mut app, set);
        typed(&mut app, "2r");
        press(&mut app, KeyCode::Tab, KeyModifiers::NONE);
        assert_eq!(
            text(&app),
            format!("{want}\nfour five six\nseven eight nine"),
            "{set}"
        );
    }
}

#[test]
fn find_takes_a_control_character_and_not_the_letter() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "axb\u{18}c");
    typed(&mut app, "f");
    press(&mut app, KeyCode::Char('x'), KeyModifiers::CONTROL);
    assert_eq!(app.active_editor().cursor(), (0, 3));
}

#[test]
fn a_register_chord_does_not_take_a_ctrl_letter() {
    let mut app = app_at(0, 4);
    typed(&mut app, "\"");
    press(&mut app, KeyCode::Char('r'), KeyModifiers::CONTROL);
    typed(&mut app, "x");
    assert_eq!(register(&app, 'r'), None);
}

#[test]
fn a_recorded_arrow_motion_replays() {
    for (modifiers, want) in [
        (KeyModifiers::NONE, "e two three"),
        (KeyModifiers::CONTROL, "three"),
    ] {
        let mut app = app_at(0, 0);
        typed(&mut app, "qad");
        press(&mut app, KeyCode::Right, modifiers);
        typed(&mut app, "q@a");
        assert_eq!(
            text(&app),
            format!("{want}\nfour five six\nseven eight nine")
        );
    }
}

#[test]
fn a_recorded_cancel_replays_as_a_cancel() {
    let mut app = app_at(0, 4);
    typed(&mut app, "qad");
    press(&mut app, KeyCode::Char('x'), KeyModifiers::CONTROL);
    typed(&mut app, "xq@a");
    assert_eq!(text(&app), "one o three\nfour five six\nseven eight nine");
}

#[test]
fn an_rpc_backspace_is_an_operator_motion() {
    let mut app = app_at(0, 4);
    app.feed_rpc_keys("d<BS>");
    assert_eq!(text(&app), "onetwo three\nfour five six\nseven eight nine");
}

#[test]
fn g_ctrl_a_counts_up_a_visual_selection() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "v 1\nv 1\nv 1");
    app.active_editor_mut().jump_cursor(0, 2);
    typed(&mut app, "Vjg");
    press(&mut app, KeyCode::Char('a'), KeyModifiers::CONTROL);
    assert_eq!(text(&app), "v 2\nv 3\nv 1");
    assert_eq!(app.active_editor().vim_mode(), VimMode::Normal);
    // The next key is a Normal command, and `gv` takes the same two lines.
    typed(&mut app, "jgv");
    assert_eq!(app.active_editor().vim_mode(), VimMode::VisualLine);
    typed(&mut app, "d");
    assert_eq!(text(&app), "v 1");
}

#[test]
fn a_cancel_on_an_unknown_motion_drops_the_register() {
    let mut app = app_at(0, 4);
    typed(&mut app, "\"adzx");
    assert_eq!(register(&app, 'a'), None);
}
