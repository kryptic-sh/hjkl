//! App-level `:substitute` and `:global` ex-command tests.

use super::super::*;
use super::app_with_file;

// ── Substitute ex-command tests ──────────────────────────────────────────────

/// `:%s/foo/bar/g` over a multi-line buffer replaces all occurrences.
#[test]
fn substitute_percent_global_multi_line() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "foo foo\nfoo");
    app.dispatch_ex("%s/foo/bar/g");
    let lines = rope_to_lines_vec(&app.active_editor().buffer().rope());
    assert_eq!(
        lines,
        vec!["bar bar", "bar"],
        "buffer should be fully substituted"
    );
    let msg = app.bus.last_body_or_empty().to_string();
    assert_eq!(msg, "3 substitutions on 2 lines", "status: {msg}");
}

/// `:s/foo/bar/` on the current line replaces only the first occurrence.
#[test]
fn substitute_current_line_first_only() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "foo foo\nfoo");
    app.dispatch_ex("s/foo/bar/");
    let lines = rope_to_lines_vec(&app.active_editor().buffer().rope());
    assert_eq!(lines[0], "bar foo", "only first occurrence on current line");
    assert_eq!(lines[1], "foo", "second line unchanged");
    let msg = app.bus.last_body_or_empty().to_string();
    assert_eq!(msg, "1 substitutions on 1 lines", "status: {msg}");
}

/// `:s//xxx/` after a `/foo` search reuses the last pattern.
#[test]
fn substitute_empty_pattern_reuses_last_search() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "hello world");
    // Simulate a prior search by setting last_search directly.
    app.active_editor_mut()
        .set_last_search(Some("world".to_string()), true);
    app.dispatch_ex("s//planet/");
    let lines = rope_to_lines_vec(&app.active_editor().buffer().rope());
    assert_eq!(
        lines[0], "hello planet",
        "should replace using last search pattern"
    );
    let msg = app.bus.last_body_or_empty().to_string();
    assert_eq!(msg, "1 substitutions on 1 lines", "status: {msg}");
}

/// `:s/foo/bar/` with no match leaves the buffer unchanged and shows "Pattern not found".
#[test]
fn substitute_no_match_shows_pattern_not_found() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "hello world");
    app.dispatch_ex("s/xyz/bar/");
    let lines = rope_to_lines_vec(&app.active_editor().buffer().rope());
    assert_eq!(lines[0], "hello world", "buffer should be unchanged");
    let msg = app.bus.last_body_or_empty().to_string();
    assert_eq!(msg, "Pattern not found", "status: {msg}");
}

// ── sed-style ex commands: vim-compat (range + %/# literal-in-body) ───────────
//
// These run through the full `dispatch_ex` path WITH A CURRENT FILE so the
// command-line `%`/`#` filename expansion is live. The bug class: the leading
// range `%` (`:%s/…`) and any `%`/`#` inside a substitute/global body were
// being rewritten to the current filename, breaking the command. Vim expands
// `%`/`#` only in file-argument/shell commands — never the range, never the
// substitute/global body.

#[test]
fn percent_substitute_replaces_all_lines() {
    // The reported bug: `:%s/foo/bar/g` did nothing because the leading `%`
    // range was expanded to the current filename before dispatch.
    let (mut app, _td) = app_with_file("foo foo\nbar\nfoo\n");
    app.dispatch_ex("%s/foo/bar/g");
    let content = app.active_editor().buffer().content_joined();
    assert_eq!(
        &**content, "bar bar\nbar\nbar\n",
        "`:%s/foo/bar/g` must replace every match on every line, got: {content:?}"
    );
}

#[test]
fn substitute_literal_percent_in_pattern() {
    // `%` inside the substitute pattern is a literal char, NOT the current-file
    // token — vim never expands `%`/`#` in a substitute body.
    let (mut app, _td) = app_with_file("50% done\n");
    // Cursor is on line 0; no range → current line.
    app.dispatch_ex("s/50%/half/");
    let content = app.active_editor().buffer().content_joined();
    assert_eq!(
        &**content, "half done\n",
        "`%` in the substitute pattern must stay literal, got: {content:?}"
    );
}

#[test]
fn substitute_literal_hash_in_replacement() {
    // `#` (alternate-file token) must also stay literal in a substitute body.
    let (mut app, _td) = app_with_file("count: N\n");
    app.dispatch_ex(r"s/N/#42/");
    let content = app.active_editor().buffer().content_joined();
    assert_eq!(
        &**content, "count: #42\n",
        "`#` in the replacement must stay literal, got: {content:?}"
    );
}

#[test]
fn percent_global_delete_matching_lines() {
    // `:%g/pat/d` — range `%` + global; the leading `%` must not expand.
    let (mut app, _td) = app_with_file("keep\ndrop me\nkeep2\ndrop again\n");
    app.dispatch_ex("%g/drop/d");
    let content = app.active_editor().buffer().content_joined();
    assert_eq!(
        &**content, "keep\nkeep2\n",
        "`:%g/drop/d` must delete every matching line, got: {content:?}"
    );
}

#[test]
fn numeric_range_substitute_still_works() {
    // Control: a numeric range (no `%`) was never affected; guard it stays so.
    let (mut app, _td) = app_with_file("a\nx\nx\nx\nb\n");
    app.dispatch_ex("2,3s/x/y/");
    let content = app.active_editor().buffer().content_joined();
    assert_eq!(
        &**content, "a\ny\ny\nx\nb\n",
        "`:2,3s/x/y/` must touch only lines 2-3, got: {content:?}"
    );
}

// ── Prompt policy for `:s///c` ────────────────────────────────────────────────

/// The refusal a `:s///c` reaches the bus with when its origin cannot show a
/// prompt.
const CONFIRM_REFUSED: &str = "E: :s///c needs a prompt, which this caller cannot show";

/// A `:s///c` from an origin that cannot show a prompt refuses with an error,
/// leaves the buffer unchanged and opens no confirm session.
#[test]
fn substitute_confirm_from_an_origin_without_a_prompt_refuses() {
    for cmd in ["s/a/b/c", "%s/a/b/c", "s/a/b/gc"] {
        for origin in [Origin::Script, Origin::Internal, Origin::Rpc] {
            let mut app = App::new(None, false, None, None).unwrap();
            seed_buffer(&mut app, "a a");
            let outcome = app.dispatch_ex_from(cmd, origin);
            assert_eq!(
                outcome.error_text(),
                Some(CONFIRM_REFUSED),
                "{origin:?} running {cmd:?} must report the refusal"
            );
            assert!(
                app.confirming_substitute.is_none(),
                "{origin:?} running {cmd:?} must not open the confirm prompt"
            );
            assert_eq!(
                rope_to_lines_vec(&app.active_editor().buffer().rope()),
                vec!["a a"],
                "{origin:?} running {cmd:?} must leave the buffer unchanged"
            );
        }
    }
}

/// A typed `:s///c` still opens the confirm prompt and leaves the buffer alone
/// until the user answers it.
#[test]
fn typed_substitute_confirm_opens_the_prompt() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "a");
    let outcome = app.dispatch_ex("s/a/b/c");
    assert_eq!(outcome.error, None);
    let cs = app
        .confirming_substitute
        .as_ref()
        .expect("a typed :s///c must open the confirm prompt");
    assert_eq!(cs.matches.len(), 1, "one match must be prompted");
    assert!(!cs.accepted[0], "no match is accepted before the answer");
    assert_eq!(
        rope_to_lines_vec(&app.active_editor().buffer().rope()),
        vec!["a"],
        "the buffer changes only when the prompt is answered"
    );
}

/// A mapping-origin `:s///c` opens the same confirm prompt: the mapping's
/// remaining keys take the key route and can answer it.
#[test]
fn mapping_substitute_confirm_opens_the_prompt() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "a");
    let outcome = app.dispatch_ex_from("s/a/b/c", Origin::Mapping);
    assert_eq!(outcome.error, None);
    assert!(
        app.confirming_substitute.is_some(),
        "a mapping :s///c must open the confirm prompt"
    );
    app.handle_confirm_substitute_key(key(KeyCode::Char('y')));
    assert!(
        app.confirming_substitute.is_none(),
        "the answer replies to the prompt"
    );
    assert_eq!(
        rope_to_lines_vec(&app.active_editor().buffer().rope()),
        vec!["b"],
        "accepting the match applies the substitute"
    );
}

/// `@:` replays as `Origin::Internal`, so a typed `:s///c` in the `@:` slot
/// refuses on replay instead of reopening the prompt.
#[test]
fn replaying_a_typed_substitute_confirm_refuses() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "a");
    let typed = app.dispatch_ex("s/a/b/c");
    assert_eq!(typed.error, None);
    // Answer the prompt with Esc (abort) so no session is left open.
    app.handle_confirm_substitute_key(key(KeyCode::Esc));
    assert!(app.confirming_substitute.is_none());
    assert_eq!(app.last_ex_command.as_deref(), Some("s/a/b/c"));

    let replay = app.replay_last_ex();
    assert_eq!(
        replay.error_text(),
        Some(CONFIRM_REFUSED),
        "@: must refuse a prompt it cannot show"
    );
    assert!(
        app.confirming_substitute.is_none(),
        "@: must not reopen the prompt"
    );
    assert_eq!(
        rope_to_lines_vec(&app.active_editor().buffer().rope()),
        vec!["a"],
        "@: must leave the buffer unchanged"
    );
}
