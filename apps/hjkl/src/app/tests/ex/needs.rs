//! What the `hjkl-ex` needs gate refuses from the app: commands that change
//! the buffer on a `nomodifiable` buffer or in the read-only blame view, and
//! commands that start a process when shell-out is disabled.

use super::super::*;

/// (content, setup, command): every command changes the buffer when it is
/// modifiable — the first assertion of each test below proves the row is not
/// vacuous — and needs `modifiable` to do it.
const CHANGING: &[(&str, &str, &str)] = &[
    ("a\nb", "", "s/a/X/"),
    ("b\na", "", "sort"),
    ("a\nb", "", "2m0"),
    ("a\nb", "", "d"),
    ("a\nb", "", ">"),
    ("a", "set commentstring=//", "comment"),
    ("\ta", "set expandtab tabstop=4", "retab"),
    ("ab", "", "normal x"),
];

fn buffer_lines(app: &App) -> Vec<String> {
    rope_to_lines_vec(&app.active_editor().buffer().rope())
}

fn seeded(content: &str, setup: &str) -> App {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, content);
    if !setup.is_empty() {
        app.dispatch_ex(setup);
    }
    app
}

/// Every changing command changes a modifiable buffer and is refused with
/// E21 on a `nomodifiable` one, leaving the text and the undo stack alone.
#[test]
fn changing_commands_are_refused_on_a_nomodifiable_buffer() {
    for &(content, setup, cmd) in CHANGING {
        let mut app = seeded(content, setup);
        app.dispatch_ex(cmd);
        assert_ne!(
            buffer_lines(&app),
            rope_to_lines_vec(&hjkl_buffer::View::from_str(content).rope()),
            "`:{}` must change a modifiable buffer (precondition; setup `:{}`)",
            cmd,
            setup
        );

        let mut app = seeded(content, setup);
        app.dispatch_ex("set nomodifiable");
        assert!(
            !app.active_editor().is_modifiable(),
            "precondition: buffer is nomodifiable"
        );
        app.dispatch_ex(cmd);
        assert_eq!(
            buffer_lines(&app),
            rope_to_lines_vec(&hjkl_buffer::View::from_str(content).rope()),
            "`:{}` must leave a nomodifiable buffer unchanged",
            cmd
        );
        assert_eq!(
            app.bus.last_body_or_empty(),
            "E21: Cannot make changes, 'modifiable' is off",
            "`:{}` must report E21",
            cmd
        );
        assert_eq!(
            app.active_editor().undo_stack_len(),
            0,
            "`:{}` must push no undo entry",
            cmd
        );
    }
}

/// The same commands are refused in the read-only blame view, with its own
/// E21 text, leaving the text and the undo stack alone.
#[test]
fn changing_commands_are_refused_in_the_blame_view() {
    for &(content, setup, cmd) in CHANGING {
        let mut app = seeded(content, setup);
        app.active_editor_mut().enter_blame();
        assert_eq!(
            app.active_editor().view_mode(),
            hjkl_engine::ViewMode::Blame,
            "precondition: blame view is active"
        );
        app.dispatch_ex(cmd);
        assert_eq!(
            buffer_lines(&app),
            rope_to_lines_vec(&hjkl_buffer::View::from_str(content).rope()),
            "`:{}` must leave the blame view unchanged",
            cmd
        );
        assert_eq!(
            app.bus.last_body_or_empty(),
            "E21: Cannot make changes in the read-only blame view",
            "`:{}` must report E21",
            cmd
        );
        assert_eq!(
            app.active_editor().undo_stack_len(),
            0,
            "`:{}` must push no undo entry",
            cmd
        );
    }
}

/// `:!`, `:r !cmd`, `:%!cmd`, `:grep`, `:lgrep`, `:make` and `:lmake` all
/// need a shell: each is refused with the `E: `-prefixed message while
/// shell-out is disabled, and none of them runs, changes the buffer or fills a
/// list.
#[test]
fn shell_commands_are_refused_while_shell_out_is_disabled() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "a\nb");
    hjkl_engine::policy::with_shell_disabled_for_test(|| {
        for cmd in [
            "!echo hi",
            "%!cat",
            "r !echo hi",
            "grep needle",
            "lgrep needle",
            "make",
            "lmake",
        ] {
            app.dispatch_ex(cmd);
            assert_eq!(
                app.bus.last_body_or_empty(),
                "E: shell commands are disabled in this mode (pass --allow-shell to enable)",
                "`:{}`",
                cmd
            );
            assert!(
                app.quickfix.is_empty(),
                "`:{}` must not fill the quickfix list",
                cmd
            );
            assert!(
                app.loclist.is_empty(),
                "`:{}` must not fill the location list",
                cmd
            );
        }
        assert_eq!(
            buffer_lines(&app),
            vec!["a".to_string(), "b".to_string()],
            "no refused shell command changed the buffer"
        );
    });
}

/// `:%!cmd` is refused with the same message `:!` prints — the gate's text is
/// the one `:!`'s handler printed before the needs gate took the check.
#[test]
fn the_range_filter_is_refused_like_bang() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "a");
    hjkl_engine::policy::with_shell_disabled_for_test(|| {
        app.dispatch_ex("!true");
        let bang = app.bus.last_body_or_empty().to_string();
        app.dispatch_ex("%!cat");
        let filter = app.bus.last_body_or_empty().to_string();
        assert_eq!(filter, bang, "`:%!` and `:!` must refuse alike");
        assert_eq!(
            bang,
            "E: shell commands are disabled in this mode (pass --allow-shell to enable)"
        );
    });
}

/// `:undo` and `:redo` refuse a `nomodifiable` buffer and the blame view with
/// E21, as vim refuses them, leaving the text alone; a modifiable buffer still
/// undoes.
#[test]
fn undo_and_redo_are_refused_on_a_nomodifiable_buffer() {
    // Positive control: `:undo` reverts a change on a modifiable buffer.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "a\nb");
    app.dispatch_ex("s/a/X/");
    assert_eq!(buffer_lines(&app), vec!["X".to_string(), "b".to_string()]);
    app.dispatch_ex("undo");
    assert_eq!(
        buffer_lines(&app),
        vec!["a".to_string(), "b".to_string()],
        "`:undo` must revert a change on a modifiable buffer"
    );

    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "a\nb");
    app.dispatch_ex("s/a/X/");
    app.dispatch_ex("set nomodifiable");
    app.dispatch_ex("undo");
    assert_eq!(
        buffer_lines(&app),
        vec!["X".to_string(), "b".to_string()],
        "a refused `:undo` must leave the buffer unchanged"
    );
    assert_eq!(
        app.bus.last_body_or_empty(),
        "E21: Cannot make changes, 'modifiable' is off"
    );

    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "a\nb");
    app.dispatch_ex("s/a/X/");
    app.dispatch_ex("undo");
    app.dispatch_ex("set nomodifiable");
    app.dispatch_ex("redo");
    assert_eq!(
        buffer_lines(&app),
        vec!["a".to_string(), "b".to_string()],
        "a refused `:redo` must leave the buffer unchanged"
    );
    assert_eq!(
        app.bus.last_body_or_empty(),
        "E21: Cannot make changes, 'modifiable' is off"
    );

    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "a\nb");
    app.dispatch_ex("s/a/X/");
    app.active_editor_mut().enter_blame();
    app.dispatch_ex("undo");
    assert_eq!(
        buffer_lines(&app),
        vec!["X".to_string(), "b".to_string()],
        "a refused `:undo` must leave the blame view unchanged"
    );
    assert_eq!(
        app.bus.last_body_or_empty(),
        "E21: Cannot make changes in the read-only blame view"
    );
}

/// `:earlier` and `:later` still travel on a `nomodifiable` buffer, as vim
/// allows, and leave the blame view alone.
#[test]
fn earlier_and_later_still_travel_on_a_nomodifiable_buffer() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "a");
    app.dispatch_ex("s/a/X/");
    app.dispatch_ex("set nomodifiable");
    app.dispatch_ex("earlier 1");
    assert_eq!(
        buffer_lines(&app),
        vec!["a".to_string()],
        "`:earlier` must travel on a nomodifiable buffer"
    );
    app.dispatch_ex("later 1");
    assert_eq!(
        buffer_lines(&app),
        vec!["X".to_string()],
        "`:later` must travel on a nomodifiable buffer"
    );

    app.active_editor_mut().enter_blame();
    app.dispatch_ex("earlier 1");
    assert_eq!(
        buffer_lines(&app),
        vec!["X".to_string()],
        "`:earlier` must leave the blame view unchanged"
    );
}

/// A message that already carries the `E: ` prefix is not prefixed again.
#[test]
fn coded_errors_are_not_prefixed_twice() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "a");
    app.dispatch_ex("resize bogus");
    assert_eq!(app.bus.last_body_or_empty(), "E: invalid resize argument");
}
