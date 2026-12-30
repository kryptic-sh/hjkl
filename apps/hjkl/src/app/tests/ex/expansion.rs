//! App-level ex command-line filename expansion (`%`, `#`) tests.

use super::super::*;
use super::app_with_file;

// ── Phase 7: filename expansion (`%`, `#`) integration tests ────────────────

/// `dispatch_ex("e %")` with a current filename set must re-open the same
/// file (no error) — the `%` expands to the current buffer path at dispatch
/// time.
#[test]
fn colon_e_percent_expands_to_current_file() {
    let path = tmp_path("hjkl_phase7_percent_test.txt");
    std::fs::write(&path, "phase7 percent\n").unwrap();

    let mut app = App::new(None, false, None, None).unwrap();
    // Open the file by path first so active().filename is set.
    app.dispatch_ex(&format!("e {}", path.display()));
    let active_after_first_open = app
        .active()
        .filename
        .as_deref()
        .unwrap_or_else(|| std::path::Path::new(""))
        .to_path_buf();

    // Now dispatch `e %` — should expand to the same path and re-open.
    app.dispatch_ex("e %");

    let active_after_percent = app
        .active()
        .filename
        .as_deref()
        .unwrap_or_else(|| std::path::Path::new(""))
        .to_path_buf();

    assert_eq!(
        active_after_percent, active_after_first_open,
        "`:e %%` must expand to the current file path; got {active_after_percent:?}"
    );
    // No error message — expansion and re-open succeeded.
    assert!(
        app.bus.last_body_or_empty().is_empty() || !app.bus.last_body_or_empty().starts_with('E'),
        "`:e %%` must not produce an error; got: {:?}",
        app.bus.last_body_or_empty()
    );

    let _ = std::fs::remove_file(&path);
}

/// `dispatch_ex("e #")` after opening two files must switch back to the
/// first file (alternate buffer expansion).
#[test]
fn colon_e_hash_expands_to_alt() {
    let path_a = tmp_path("hjkl_phase7_hash_a.txt");
    let path_b = tmp_path("hjkl_phase7_hash_b.txt");
    std::fs::write(&path_a, "file a\n").unwrap();
    std::fs::write(&path_b, "file b\n").unwrap();

    let mut app = App::new(None, false, None, None).unwrap();
    // Open file A.
    app.dispatch_ex(&format!("e {}", path_a.display()));
    // Open file B — now A becomes the alternate buffer (prev_active).
    app.dispatch_ex(&format!("e {}", path_b.display()));

    let active_before = app
        .active()
        .filename
        .as_deref()
        .map(|p| p.to_path_buf())
        .unwrap();
    assert!(
        active_before.ends_with("hjkl_phase7_hash_b.txt"),
        "sanity: active must be B; got {active_before:?}"
    );

    // `e #` must expand to file A and open it.
    app.dispatch_ex("e #");

    let active_after = app
        .active()
        .filename
        .as_deref()
        .map(|p| p.to_path_buf())
        .unwrap();
    assert!(
        active_after.ends_with("hjkl_phase7_hash_a.txt"),
        "`:e #` must expand to alt (file A); got {active_after:?}"
    );

    let _ = std::fs::remove_file(&path_a);
    let _ = std::fs::remove_file(&path_b);
}

#[test]
fn set_errorformat_percent_stays_literal() {
    // `:set` takes literal option values: `%f`, `%l`, `%m` are errorformat
    // placeholders, not the current file name.
    let (mut app, _td) = app_with_file("x\n");
    app.dispatch_ex("set errorformat=%f:%l:%m");
    assert_eq!(
        app.active_editor().settings().errorformat,
        "%f:%l:%m",
        "`:set` must not expand `%` in its argument"
    );
}

#[test]
fn map_rhs_percent_stays_literal() {
    // A mapping's right-hand side is keystrokes, not a file argument: `5%`
    // stays `5%`.
    let (mut app, _td) = app_with_file("x\n");
    app.dispatch_ex("nnoremap x 5%");
    let rendered = crate::app::keymap::format_user_map_list(
        &app.user_keymap_records,
        &[crate::app::keymap::MapMode::Normal],
    );
    assert!(
        rendered.contains("noremap x 5%"),
        "`:nnoremap` must not expand `%` in its rhs; listing:\n{rendered}"
    );
}

#[test]
fn escaped_percent_stays_literal_after_expansion() {
    // `\%` unescapes to a literal `%` in the expanded argument, as vim does.
    let td = tempfile::tempdir().unwrap();
    let literal = td.path().join("%.txt");
    std::fs::write(&literal, "literal\n").unwrap();
    let mut app = App::new(None, false, None, None).unwrap();
    let cmd = format!("e {}", literal.display()).replace('%', "\\%");

    app.dispatch_ex(&cmd);

    assert_eq!(
        app.active().filename.as_deref(),
        Some(literal.as_path()),
        "`:e \\%.txt` must unescape `\\%` to a literal `%` in the path"
    );
}

#[test]
fn write_percent_writes_the_current_file() {
    let td = tempfile::tempdir().unwrap();
    let path = td.path().join("write_percent.txt");
    std::fs::write(&path, "old\n").unwrap();
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();
    seed_buffer(&mut app, "changed");
    edit_focused(&mut app);

    app.dispatch_ex("w %");

    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "changed\n",
        "`:w %` must expand `%` to the current file"
    );
    assert_eq!(app.active().filename.as_deref(), Some(path.as_path()));
}

#[test]
fn read_percent_reads_the_current_file() {
    let (mut app, _td) = app_with_file("alpha\n");

    app.dispatch_ex("r %");

    let content = app.active_editor().buffer().content_joined();
    let lines: Vec<&str> = content.lines().collect();
    assert_eq!(
        lines,
        vec!["alpha", "alpha"],
        "`:r %` must read the current file"
    );
}

#[test]
fn split_percent_opens_the_current_file() {
    let td = tempfile::tempdir().unwrap();
    let path = td.path().join("split_percent.txt");
    std::fs::write(&path, "split\n").unwrap();
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();

    app.dispatch_ex("sp %");
    assert_eq!(app.layout().leaves().len(), 2, "`:sp %` must split");
    assert_eq!(app.active().filename.as_deref(), Some(path.as_path()));

    app.dispatch_ex("vsp %");
    assert_eq!(app.layout().leaves().len(), 3, "`:vsp %` must split");
    assert_eq!(app.active().filename.as_deref(), Some(path.as_path()));

    app.dispatch_ex("tabnew %");
    assert_eq!(app.tabs.len(), 2, "`:tabnew %` must open a tab");
    assert_eq!(app.active().filename.as_deref(), Some(path.as_path()));
}

#[test]
fn b_argument_expands_percent_and_hash() {
    let td = tempfile::tempdir().unwrap();
    let a = td.path().join("a.txt");
    let b = td.path().join("b.txt");
    std::fs::write(&a, "a\n").unwrap();
    std::fs::write(&b, "b\n").unwrap();
    let mut app = App::new(Some(a), false, None, None).unwrap();
    app.dispatch_ex(&format!("e {}", b.display()));
    assert_eq!(app.active_index(), 1);

    app.dispatch_ex("b #");
    assert_eq!(
        app.active_index(),
        0,
        "`:b #` must expand `#` to the alternate buffer"
    );

    app.dispatch_ex("b %");
    assert_eq!(
        app.active_index(),
        0,
        "`:b %` must expand `%` to the current file"
    );
    let msg = app.bus.last_body_or_empty().to_string();
    assert!(
        !msg.contains("E94"),
        "`:b %` must not report no matching buffer: {msg}"
    );
}

#[test]
fn bang_shell_command_expands_percent() {
    let (mut app, _td) = app_with_file("x\n");
    let path = app
        .active()
        .filename
        .as_deref()
        .expect("current file")
        .display()
        .to_string();

    app.dispatch_ex("!echo %");

    let msg = app.bus.last_body_or_empty().to_string();
    assert_eq!(
        msg.trim(),
        path,
        "`:!echo %` must expand `%` in the shell command"
    );
}

#[test]
fn put_delete_and_normal_keep_percent_literal() {
    // `:put %` uses the `%` register (the current file name), not the
    // expanded argument path (whose first character is the register selector).
    let (mut app, _td) = app_with_file("alpha\n");
    let path = app
        .active()
        .filename
        .as_deref()
        .expect("current file")
        .display()
        .to_string();
    app.dispatch_ex("put %");
    let content = app.active_editor().buffer().content_joined();
    assert!(
        content.contains(&path),
        "`:put %` must put the `%` register, got: {content:?}"
    );
    assert!(
        content.contains("alpha"),
        "`:put %` must keep the buffer text, got: {content:?}"
    );

    // `:delete %` uses the `%` register, not the current file name: it deletes
    // the cursor line rather than failing to parse the expanded path as a
    // register/count.
    let (mut app, _td) = app_with_file("first\nsecond");
    app.dispatch_ex("delete %");
    assert_eq!(
        app.active_editor().buffer().content_joined().trim_end(),
        "second",
        "`:delete %` must delete the cursor line using the literal `%` register"
    );

    // `:normal A%` types `%` as a keystroke.
    let (mut app, _td) = app_with_file("x");
    app.dispatch_ex("normal A%");
    assert_eq!(
        app.active_editor().buffer().content_joined().trim_end(),
        "x%",
        "`:normal A%` must keep `%` as a keystroke"
    );
}

#[test]
fn global_percent_pattern_stays_literal() {
    // `%` in a `:global` pattern is a literal regex character.
    let (mut app, _td) = app_with_file("%\nkeep\n");
    app.dispatch_ex("%g/%/d");
    assert_eq!(
        app.active_editor().buffer().content_joined().trim_end(),
        "keep",
        "`:g/%/d` must treat `%` as a literal pattern"
    );
}

#[test]
fn glued_e_hash_switches_to_the_alternate_file() {
    let td = tempfile::tempdir().unwrap();
    let a = td.path().join("a.txt");
    let b = td.path().join("b.txt");
    std::fs::write(&a, "a\n").unwrap();
    std::fs::write(&b, "b\n").unwrap();
    let mut app = App::new(Some(a.clone()), false, None, None).unwrap();
    app.dispatch_ex(&format!("e {}", b.display()));
    assert_eq!(app.active_index(), 1);

    app.dispatch_ex("e#");

    assert_eq!(
        app.active_index(),
        0,
        "`:e#` must switch to the alternate file"
    );
    assert_eq!(app.active().filename.as_deref(), Some(a.as_path()));
}

#[test]
fn glued_e_percent_opens_the_suffixed_file() {
    let td = tempfile::tempdir().unwrap();
    let cur = td.path().join("cur.txt");
    let bak = td.path().join("cur.txt.bak");
    std::fs::write(&cur, "cur\n").unwrap();
    std::fs::write(&bak, "bak\n").unwrap();
    let mut app = App::new(Some(cur), false, None, None).unwrap();

    app.dispatch_ex("e%.bak");

    assert_eq!(
        app.active().filename.as_deref(),
        Some(bak.as_path()),
        "`:e%.bak` must expand the glued `%` and open `cur.txt.bak`"
    );
}

#[test]
fn glued_w_percent_writes_the_current_file() {
    let td = tempfile::tempdir().unwrap();
    let path = td.path().join("write_glued.txt");
    std::fs::write(&path, "old\n").unwrap();
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();
    seed_buffer(&mut app, "changed");
    edit_focused(&mut app);

    app.dispatch_ex("w%");

    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "changed\n",
        "`:w%` must expand the glued `%` and write the current file"
    );
    assert!(
        !td.path().join("%").exists() && !std::path::Path::new("%").exists(),
        "`:w%` must not write a file named `%`"
    );
}

#[test]
fn glued_r_percent_reads_the_current_file() {
    let (mut app, _td) = app_with_file("alpha\n");

    app.dispatch_ex("r%");

    let content = app.active_editor().buffer().content_joined();
    let lines: Vec<&str> = content.lines().collect();
    assert_eq!(
        lines,
        vec!["alpha", "alpha"],
        "`:r%` must expand the glued `%` and read the current file"
    );
}

#[test]
fn glued_cfile_percent_fills_the_quicklist() {
    let td = tempfile::tempdir().unwrap();
    let path = td.path().join("errs.txt");
    std::fs::write(&path, "errs.txt:1:hello\n").unwrap();
    let mut app = App::new(Some(path), false, None, None).unwrap();
    app.dispatch_ex("set errorformat=%f:%l:%m");

    app.dispatch_ex("cfile%");

    assert_eq!(
        app.quickfix.len(),
        1,
        "`:cfile%` must expand the glued `%` and read the current file"
    );
    let entry = app.quickfix.current().unwrap();
    assert_eq!(entry.message, "hello");
}

/// A relative current filename expands to text that starts with an ASCII
/// alphanumeric, which must not glue onto the command word: `:w%` would
/// otherwise become `wrel.txt` and read back as the command `wrel`. Covers the
/// glued boundary for `:e%`, `:r%`, `:w%` and `:e#` (and drive-letter Windows
/// paths, which start alphanumeric too).
#[test]
fn glued_expansion_with_relative_paths_keeps_the_command_word() {
    let td = tempfile::tempdir().unwrap();
    let _cwd = crate::test_cwd::CwdGuard::enter(td.path());
    let cur = std::path::PathBuf::from("rel.txt");
    let alt = std::path::PathBuf::from("alt.txt");
    std::fs::write(td.path().join(&cur), "initial\n").unwrap();
    std::fs::write(td.path().join(&alt), "beta\n").unwrap();
    let mut app = App::new(Some(cur.clone()), false, None, None).unwrap();
    // Change the file on disk after the initial load so a reload is visible.
    std::fs::write(td.path().join(&cur), "alpha\n").unwrap();

    app.dispatch_ex("e%");
    assert_eq!(
        app.active().filename.as_deref(),
        Some(cur.as_path()),
        "`:e%` must expand `%` to the relative current file"
    );
    assert_eq!(
        app.active_editor().buffer().content_joined().trim_end(),
        "alpha",
        "`:e%` must reopen the relative current file"
    );

    app.dispatch_ex("r%");
    let content = app.active_editor().buffer().content_joined();
    let lines: Vec<&str> = content.lines().collect();
    assert_eq!(
        lines,
        vec!["alpha", "alpha"],
        "`:r%` must expand `%` to the relative current file and read it"
    );

    seed_buffer(&mut app, "changed");
    edit_focused(&mut app);
    app.dispatch_ex("w%");
    assert_eq!(
        std::fs::read_to_string(td.path().join(&cur)).unwrap(),
        "changed\n",
        "`:w%` must expand `%` to the relative current file and write it"
    );

    app.dispatch_ex(&format!("e {}", alt.display()));
    assert_eq!(app.active().filename.as_deref(), Some(alt.as_path()));
    app.dispatch_ex("e#");
    assert_eq!(
        app.active().filename.as_deref(),
        Some(cur.as_path()),
        "`:e#` must expand `#` to the relative alternate file"
    );
}

/// An unnamed buffer has no `%`, so `:e%` reports vim's E499 instead of
/// opening a file named `%`.
#[test]
fn glued_e_percent_unnamed_buffer_reports_e499() {
    let mut app = App::new(None, false, None, None).unwrap();

    app.dispatch_ex("e%");

    let msg = app.bus.last_body_or_empty().to_string();
    assert!(msg.contains("E499"), "expected E499, got: {msg}");
}

/// With no alternate file, `#` has nothing to expand to: `:e#` keeps the
/// literal `#` argument as before the expansion gate.
#[test]
fn glued_e_hash_without_an_alternate_keeps_the_literal_hash() {
    let (mut app, _td) = app_with_file("alpha\n");

    app.dispatch_ex("e#");

    assert_eq!(
        app.active().filename.as_deref(),
        Some(std::path::Path::new("#")),
        "`:e#` with no alternate must not expand `#` to another path"
    );
    let msg = app.bus.last_body_or_empty().to_string();
    assert!(!msg.contains("E499"), "no `%`, so no E499; got: {msg}");
}

#[test]
fn edit_percent_still_expands_to_filename() {
    // Guard the OTHER side: `%` as a FILE ARGUMENT (`:e %`) must still expand —
    // the fix must not over-suppress expansion for file commands.
    let (mut app, _td) = app_with_file("hello\n");
    // `:e %` reloads the current file; it must not error with an unexpanded
    // `%` path. Dirty the buffer first so the reload is observable, then
    // force-edit to discard.
    seed_buffer(&mut app, "changed\n");
    edit_focused(&mut app);
    app.dispatch_ex("e! %");
    let content = app.active_editor().buffer().content_joined();
    assert_eq!(
        content.trim_end(),
        "hello",
        "`:e! %` must expand `%` to the current file and reload it, got: {content:?}"
    );
    assert!(
        !content.contains("changed"),
        "reload must replace the dirty buffer, got: {content:?}"
    );
}
