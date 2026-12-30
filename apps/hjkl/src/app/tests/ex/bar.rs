//! `|`-separated ex commands in app dispatch (vim's `:help :bar`).

use super::super::*;
use super::app_with_file;

/// `:w | q` on a dirty named buffer writes the buffer's file and asks to
/// exit; nothing is written to a file named `| q` and the buffer keeps its
/// name.
#[test]
fn write_bar_quit_writes_the_file_and_exits() {
    let td = tempfile::tempdir().unwrap();
    let path = td.path().join("bar_write.txt");
    std::fs::write(&path, "original\n").unwrap();
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();
    seed_buffer(&mut app, "changed");
    assert!(app.is_dirty(0), "precondition: the buffer is modified");

    let outcome = app.dispatch_ex("w | q");

    assert_eq!(outcome.error, None, "`:w | q` must not error");
    assert!(outcome.exit, "the `q` segment must ask for exit");
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "changed\n",
        "the `w` segment must write the buffer's file"
    );
    assert_eq!(
        app.active().filename.as_deref(),
        Some(path.as_path()),
        "the buffer must keep its own name"
    );
    assert!(
        !td.path().join("| q").exists() && !std::path::Path::new("| q").exists(),
        "no file named `| q` may be written"
    );
}

/// `:set nu | set rnu` runs both `:set` commands; before `|` splitting the
/// second token line was parsed as one `:set` argument.
#[test]
fn set_then_set_after_a_bar_sets_both_options() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.active_editor_mut().settings_mut().number = false;
    app.active_editor_mut().settings_mut().relativenumber = false;

    let outcome = app.dispatch_ex("set nu | set rnu");

    assert_eq!(outcome.error, None, "`:set nu | set rnu` must not error");
    let settings = app.active_editor().settings();
    assert!(settings.number, "`:set nu` must run");
    assert!(settings.relativenumber, "`:set rnu` must run");
}

/// `:b 2 | bnext` runs both switches in order: `b 2` lands on buffer 2 and
/// `bnext` then moves to buffer 3. Dropping either segment would end on
/// buffer 2 or 1.
#[test]
fn buffer_switches_after_a_bar_run_in_order() {
    let td = tempfile::tempdir().unwrap();
    let a = td.path().join("one.txt");
    let b = td.path().join("two.txt");
    let c = td.path().join("three.txt");
    std::fs::write(&a, "one\n").unwrap();
    std::fs::write(&b, "two\n").unwrap();
    std::fs::write(&c, "three\n").unwrap();
    let mut app = App::new(Some(a), false, None, None).unwrap();
    app.dispatch_ex(&format!("e {}", b.display()));
    app.dispatch_ex(&format!("e {}", c.display()));
    app.dispatch_ex("b 1");
    assert_eq!(app.focused_slot_idx(), 0, "precondition: buffer 1");

    let outcome = app.dispatch_ex("b 2 | bnext");

    assert_eq!(outcome.error, None, "`:b 2 | bnext` must not error");
    assert_eq!(
        app.focused_slot_idx(),
        2,
        "the line must end on buffer 3: both switches ran, in order"
    );
    assert_eq!(app.active().filename.as_deref(), Some(c.as_path()));
}

/// `:s/a/b/ | w` substitutes and then writes the substituted buffer.
#[test]
fn substitute_bar_write_substitutes_and_writes() {
    let (mut app, td) = app_with_file("a\n");
    seed_buffer(&mut app, "a");

    let outcome = app.dispatch_ex("s/a/b/ | w");

    assert_eq!(outcome.error, None, "`:s/a/b/ | w` must not error");
    assert_eq!(
        rope_to_lines_vec(&app.active_editor().buffer().rope())[0],
        "b",
        "the substitute must apply"
    );
    assert_eq!(
        std::fs::read_to_string(td.path().join("sed_compat.txt")).unwrap(),
        "b\n",
        "the write must follow the substitute"
    );
}

/// A `|` inside the substitute pattern or replacement is literal, and a
/// substitute argument with flags still splits after its closing delimiter.
#[test]
fn substitute_keeps_bars_inside_its_delimiters() {
    let (mut app, _td) = app_with_file("a|b");
    let outcome = app.dispatch_ex("s/a|b/Y/g");
    assert_eq!(outcome.error, None, "`:s/a|b/Y/g` must not split");
    assert_eq!(
        rope_to_lines_vec(&app.active_editor().buffer().rope()),
        vec!["Y"]
    );

    let (mut app, _td) = app_with_file("a");
    let outcome = app.dispatch_ex("s/a/X|Y/");
    assert_eq!(outcome.error, None, "the replacement bar must be literal");
    assert_eq!(
        rope_to_lines_vec(&app.active_editor().buffer().rope()),
        vec!["X|Y"]
    );

    let (mut app, td) = app_with_file("a|b\n");
    seed_buffer(&mut app, "a|b");
    let outcome = app.dispatch_ex("s/a|b/Y/g | w");
    assert_eq!(outcome.error, None);
    assert_eq!(
        std::fs::read_to_string(td.path().join("sed_compat.txt")).unwrap(),
        "Y\n",
        "the segment after the closing flags must run"
    );
}

/// `:g/x/normal A|Z` keeps the bar inside the global command's argument, so
/// the normal-mode keys it replays append `|Z`.
#[test]
fn global_keeps_the_bar_in_its_normal_keys() {
    let (mut app, _td) = app_with_file("x\nx");

    let outcome = app.dispatch_ex("g/x/normal A|Z");

    assert_eq!(outcome.error, None);
    assert_eq!(
        rope_to_lines_vec(&app.active_editor().buffer().rope()),
        vec!["x|Z", "x|Z"],
        "the bar must stay in the keys of the inner `:normal`"
    );
}

/// `:normal A|x` inserts the bar as keys, not as a command separator.
#[test]
fn normal_keeps_the_bar_as_keys() {
    let (mut app, _td) = app_with_file("abc");

    let outcome = app.dispatch_ex("normal A|x");

    assert_eq!(outcome.error, None);
    assert_eq!(
        rope_to_lines_vec(&app.active_editor().buffer().rope()),
        vec!["abc|x"]
    );
}

/// `:!cmd | cat > file` reaches the shell as one command, pipe included: the
/// `!` rule must be `InArgument`, or the segment after the bar would be parsed
/// as an ex command (`:cat > …`), giving E492 and a bare `sh -c echo hi`.
///
/// Unix only: the shell is `sh` on `PATH`, observed through the stub-PATH
/// harness from `needs_walk` (it records each spawn's argv and never runs a
/// real tool). On Windows the shell is `%COMSPEC%` by absolute path, so the
/// stub cannot see the spawn; the segment text is pinned by
/// `split_ex_line_keeps_in_argument_commands_whole` instead.
#[cfg(unix)]
#[test]
fn shell_filter_reaches_the_shell_with_its_pipe() {
    use super::super::stubs::StubPath;

    let stubs = StubPath::new();
    let td = tempfile::tempdir().unwrap();
    let target = td.path().join("out.txt");
    let cmd = format!("echo hi | cat > {}", target.display());
    let mut app = App::new(None, false, None, None).unwrap();

    let outcome = app.dispatch_ex(&format!("!{cmd}"));

    assert_eq!(outcome.error, None, "the shell stub exits 0");
    assert_eq!(
        stubs.lines(),
        vec![format!("sh -c {cmd}")],
        "the shell must receive the whole `:!` line as one command, pipe included"
    );
}

/// `split_ex_line` classifies each command through the app table and the
/// `hjkl-ex` registry: commands whose argument keeps the line stay one
/// segment, and app entries still split. Guards against an app-table
/// prefix-match entry shadowing a registry rule (`s`, `su`, `norm`, `g`).
#[test]
fn split_ex_line_keeps_in_argument_commands_whole() {
    use crate::app::ex_dispatch::split_ex_line;

    assert_eq!(split_ex_line("s/a|b/Y/"), vec!["s/a|b/Y/"]);
    assert_eq!(split_ex_line("su/a|b/Y/"), vec!["su/a|b/Y/"]);
    assert_eq!(split_ex_line("norm A|Z"), vec!["norm A|Z"]);
    assert_eq!(split_ex_line("g/x/d | w"), vec!["g/x/d | w"]);
    assert_eq!(split_ex_line("!echo hi | cat"), vec!["!echo hi | cat"]);
    assert_eq!(
        split_ex_line("read !echo hi | cat"),
        vec!["read !echo hi | cat"]
    );
    assert_eq!(split_ex_line("b# | b 2"), vec!["b#", "b 2"]);
    assert_eq!(split_ex_line("sp f | q"), vec!["sp f", "q"]);
    assert_eq!(split_ex_line("%s/a/b/ | 2,3d"), vec!["%s/a/b/", "2,3d"]);
}

/// An error stops the rest of the line, as vim's `:help :bar` says.
#[test]
fn an_error_stops_the_rest_of_the_line() {
    let mut app = App::new(None, false, None, None).unwrap();

    let outcome = app.dispatch_ex("Notacmd123 | set rnu");

    assert_eq!(
        outcome.error_text(),
        Some("E492: Not an editor command: :Notacmd123"),
        "only the failing segment may reach E492"
    );
    assert!(
        !app.active_editor().settings().relativenumber,
        "`:set rnu` after an error must not run"
    );
    assert!(!outcome.exit);
}

/// A write before an error still lands, and the outcome carries the error.
#[test]
fn write_before_an_error_writes_and_reports_the_error() {
    let td = tempfile::tempdir().unwrap();
    let path = td.path().join("bar_write_error.txt");
    std::fs::write(&path, "original\n").unwrap();
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();
    seed_buffer(&mut app, "changed");

    let outcome = app.dispatch_ex("w | Notacmd123");

    assert!(
        outcome.error_text().is_some_and(|e| e.contains("E492")),
        "the second segment must report E492, got {:?}",
        outcome.error
    );
    assert!(!outcome.exit);
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "changed\n",
        "the write before the error must have landed"
    );
}

/// Quitting stops the rest of the line; a command before the quit still runs.
#[test]
fn a_quit_stops_the_rest_of_the_line() {
    let mut app = App::new(None, false, None, None).unwrap();
    let outcome = app.dispatch_ex("q | set rnu");
    assert!(outcome.exit, "`:q` must ask to exit");
    assert!(
        !app.active_editor().settings().relativenumber,
        "`:set rnu` after `:q` must not run"
    );

    let mut app = App::new(None, false, None, None).unwrap();
    let outcome = app.dispatch_ex("set rnu | q");
    assert!(outcome.exit, "the trailing `:q` must ask to exit");
    assert!(
        app.active_editor().settings().relativenumber,
        "`:set rnu` before `:q` must run"
    );
}

/// The outcome aggregates every segment: messages from the ones that ran, the
/// error from the failing one, and `exit` when a segment asked for it.
#[test]
fn the_outcome_aggregates_every_segment() {
    let mut app = App::new(None, false, None, None).unwrap();
    let outcome = app.dispatch_ex("set background=dark | Notacmd123 | q");
    assert!(
        outcome.messages.iter().any(|m| m.text == "background=dark"),
        "the first segment's message must be in the outcome; got {:?}",
        outcome.messages
    );
    assert!(
        outcome.error_text().is_some_and(|e| e.contains("E492")),
        "the failing segment's error must be in the outcome"
    );
    assert!(!outcome.exit, "the `:q` after the error must not have run");

    let mut app = App::new(None, false, None, None).unwrap();
    let outcome = app.dispatch_ex("set background=dark | q");
    assert!(outcome.messages.iter().any(|m| m.text == "background=dark"));
    assert_eq!(outcome.error, None);
    assert!(outcome.exit);
}

/// An error identical to the bus's tail entry collapses into it (no new id);
/// the stop check must still see it and skip the rest of the line.
#[test]
fn a_repeated_error_collapsed_into_the_bus_tail_still_stops_the_line() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.active_editor_mut().settings_mut().number = false;
    let first = app.dispatch_ex("Notacmd123");
    assert!(first.error.is_some(), "precondition: the error is the tail");

    let outcome = app.dispatch_ex("set rnu | Notacmd123 | set nu");

    assert!(
        outcome.error_text().is_some_and(|e| e.contains("E492")),
        "the collapsed error must still be reported"
    );
    assert!(
        app.active_editor().settings().relativenumber,
        "`:set rnu` before the error must run"
    );
    assert!(
        !app.active_editor().settings().number,
        "`:set nu` after the collapsed error must not run"
    );
}

/// A split line is recorded once as the raw typed line, and `@:` replays that
/// line, splitting it again.
#[test]
fn a_split_line_is_recorded_raw_and_replayed_whole() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.active_editor_mut().settings_mut().number = false;
    app.active_editor_mut().settings_mut().relativenumber = false;
    let raw = "set nu | set rnu";
    app.dispatch_ex(raw);

    assert_eq!(app.last_ex_command.as_deref(), Some(raw));
    assert_eq!(
        app.ex_history.last().map(String::as_str),
        Some(raw),
        "the raw line must enter the history once"
    );
    assert_eq!(app.ex_history.len(), 1, "one line is one history entry");

    app.active_editor_mut().settings_mut().number = false;
    app.active_editor_mut().settings_mut().relativenumber = false;

    app.replay_last_ex();

    let settings = app.active_editor().settings();
    assert!(settings.number, "`@:` must replay the first segment");
    assert!(
        settings.relativenumber,
        "`@:` must replay the second segment"
    );
    assert_eq!(
        app.last_ex_command.as_deref(),
        Some(raw),
        "a replay must not rewrite the recorded line"
    );
}
