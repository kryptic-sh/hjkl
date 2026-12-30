use super::*;
use hjkl_vim::OperatorKind;

// ── Command palette (`:`) tests ─────────────────────────────────────────

#[test]
fn palette_open_and_submit_runs_dispatch_and_closes() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.open_command_prompt();
    assert!(app.command_field.is_some());
    // Type a unique command that has no ambiguity — "quit" → only "quit"
    // matches so popup has exactly one candidate, and we can dismiss
    // it cleanly.  With the new popup flow, Enter while popup is open
    // accepts the selected candidate; a second Enter executes.
    type_str(&mut app, "quit");
    // Dismiss popup (Esc), then the command is exactly "quit" with no popup.
    app.handle_command_field_key(key(KeyCode::Esc));
    assert!(app.completion.is_none(), "popup must be dismissed");
    // Now Enter executes "quit".
    app.handle_command_field_key(key(KeyCode::Enter));
    assert!(app.command_field.is_none());
    assert!(app.exit_requested);
}

#[test]
fn wq_no_filename_does_not_exit() {
    // :wq on a [No Name] buffer with content must NOT quit — the save
    // fails with E32 and the user would lose their work otherwise.
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "unsaved work");
    edit_focused(&mut app);
    app.dispatch_ex("wq");
    assert!(!app.exit_requested, "wq must not exit when save fails");
    let msg = app.bus.last_body_or_empty().to_string();
    assert!(msg.contains("E32"), "expected E32, got: {msg}");
}

#[test]
fn wq_readonly_does_not_exit() {
    let mut app = App::new(None, true, None, None).unwrap();
    app.active_mut().filename = Some(tmp_path("hjkl_wq_ro_test.txt"));
    app.dispatch_ex("wq");
    assert!(!app.exit_requested, "wq must not exit when save fails");
    let msg = app.bus.last_body_or_empty().to_string();
    assert!(msg.contains("E45"), "expected E45, got: {msg}");
}

#[test]
fn palette_esc_in_insert_drops_to_normal_then_motions_apply() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.open_command_prompt();
    // Use "xyz" — a prefix that matches no registered commands, so no popup opens.
    type_str(&mut app, "xyz");
    // First Esc: popup is open (typed "xyz" matches no commands → popup is None).
    // "xyz" has no matching commands so popup should be None.
    // If popup is Some, Esc dismisses popup. If None, Esc drops to Normal.
    // Either way we need Normal mode — press Esc until we get there.
    if app.completion.is_some() {
        // Dismiss popup first.
        app.handle_command_field_key(key(KeyCode::Esc));
        assert!(app.completion.is_none());
    }
    // Now Esc drops to Normal.
    app.handle_command_field_key(key(KeyCode::Esc));
    assert!(app.command_field.is_some());
    let f = app.command_field.as_ref().unwrap();
    assert_eq!(f.coarse_mode(), hjkl_form::CoarseMode::Normal);
    assert_eq!(f.text(), "xyz");
    app.handle_command_field_key(key(KeyCode::Char('b')));
    app.handle_command_field_key(key(KeyCode::Char('d')));
    app.handle_command_field_key(key(KeyCode::Char('w')));
    let f = app.command_field.as_ref().unwrap();
    assert_eq!(f.text(), "");
    app.handle_command_field_key(key(KeyCode::Esc));
    assert!(app.command_field.is_none());
}

#[test]
fn palette_ctrl_c_cancels_without_quitting_app() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.open_command_prompt();
    type_str(&mut app, "wq");
    let cc = ctrl_key('c');
    if app.command_field.is_some()
        && cc.key == KeyCode::Char('c')
        && cc.modifiers.contains(KeyModifiers::CONTROL)
    {
        app.command_field = None;
    }
    assert!(app.command_field.is_none());
    assert!(!app.exit_requested);
}

// ── Search prompt (`/` `?`) tests ───────────────────────────────────────

#[test]
fn search_open_and_type_drives_live_preview() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "foo bar foo baz");
    app.open_search_prompt(SearchDir::Forward);
    assert!(app.search_field.is_some());
    type_search(&mut app, "foo");
    assert_eq!(app.search_field.as_ref().unwrap().text(), "foo");
    assert!(app.active_editor().search_state().pattern.is_some());
}

#[test]
fn search_more_typing_updates_pattern() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "foobar foozle");
    app.open_search_prompt(SearchDir::Forward);
    type_search(&mut app, "foo");
    let p1 = app
        .active_editor()
        .search_state()
        .pattern
        .as_ref()
        .unwrap()
        .as_str()
        .to_string();
    type_search(&mut app, "z");
    let p2 = app
        .active_editor()
        .search_state()
        .pattern
        .as_ref()
        .unwrap()
        .as_str()
        .to_string();
    assert_ne!(p1, p2, "pattern must update on further typing");
}

#[test]
fn search_motion_in_normal_edits_prompt_and_updates_highlight() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "alpha beta\ngamma");
    app.open_search_prompt(SearchDir::Forward);
    type_search(&mut app, "alpha beta");
    app.handle_search_field_key(key(KeyCode::Esc));
    assert_eq!(
        app.search_field.as_ref().unwrap().coarse_mode(),
        hjkl_form::CoarseMode::Normal
    );
    app.handle_search_field_key(key(KeyCode::Char('b')));
    app.handle_search_field_key(key(KeyCode::Char('d')));
    app.handle_search_field_key(key(KeyCode::Char('b')));
    let new_text = app.search_field.as_ref().unwrap().text();
    assert!(
        new_text.len() < "alpha beta".len(),
        "prompt text shrank: {new_text:?}"
    );
}

#[test]
fn search_enter_commits_and_advances_cursor() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "alpha\nbeta\nfoo here\ndone");
    app.open_search_prompt(SearchDir::Forward);
    type_search(&mut app, "foo");
    app.handle_search_field_key(key(KeyCode::Enter));
    assert!(app.search_field.is_none());
    let (row, col) = app.active_editor().cursor();
    assert_eq!(row, 2);
    assert_eq!(col, 0);
    assert_eq!(app.active_editor().last_search(), Some("foo".to_string()));
    assert!(app.active_editor().last_search_forward());
}

#[test]
fn search_esc_twice_cancels_and_clears_when_no_prior_search() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "abc def");
    app.open_search_prompt(SearchDir::Forward);
    type_search(&mut app, "abc");
    app.handle_search_field_key(key(KeyCode::Esc));
    assert!(app.search_field.is_some());
    app.handle_search_field_key(key(KeyCode::Esc));
    assert!(app.search_field.is_none());
    assert!(app.active_editor().search_state().pattern.is_none());
}

#[test]
fn search_backward_prompt_uses_question_dir() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "foo here\nbar there\nfoo again");
    app.active_editor_mut().goto_line(3);
    app.open_search_prompt(SearchDir::Backward);
    type_search(&mut app, "foo");
    app.handle_search_field_key(key(KeyCode::Enter));
    let (row, _) = app.active_editor().cursor();
    assert_eq!(row, 0);
    assert!(!app.active_editor().last_search_forward());
}

/// `\c` forces a case-insensitive search even though `smartcase` would make
/// the uppercase `Foo` sensitive — the app prompt resolves case the same way
/// the engine's search commit does.
#[test]
fn search_lower_c_override_finds_uppercase_under_smartcase() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "bar\nFOO\nbaz");
    feed_keys(&mut app, ":set ignorecase smartcase\r");
    feed_keys(&mut app, "/\\cFoo\r");
    assert_eq!(app.active_editor().cursor(), (1, 0));
    assert_eq!(
        app.active_editor().last_search(),
        Some("\\cFoo".to_string())
    );
}

/// `\V` (very nomagic) makes `.` a literal, so the app prompt skips "acb"
/// and lands on the literal "a.b".
#[test]
fn search_very_nomagic_dot_is_literal() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "acb\na.b");
    feed_keys(&mut app, "/\\Va.b\r");
    assert_eq!(app.active_editor().cursor(), (1, 0));
    assert_eq!(
        app.active_editor().last_search(),
        Some("\\Va.b".to_string())
    );
}

/// `\v` (very magic) makes `\d+` a digit run, matching the engine's
/// translation rather than a vertical-tab escape that matches nothing.
#[test]
fn search_very_magic_digit_run() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "abc 123 def");
    feed_keys(&mut app, "/\\v\\d+\r");
    assert_eq!(app.active_editor().cursor(), (0, 4));
    assert_eq!(
        app.active_editor().last_search(),
        Some("\\v\\d+".to_string())
    );
}

/// The live preview compiles with the same `\c` override as a committed
/// search, so highlights appear while typing.
#[test]
fn live_preview_search_honours_lower_c_override() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "bar\nFOO\nbaz");
    feed_keys(&mut app, ":set ignorecase smartcase\r");
    app.open_search_prompt(SearchDir::Forward);
    type_search(&mut app, "\\cFoo");
    let pattern = app
        .active_editor()
        .search_state()
        .pattern
        .clone()
        .expect("live preview must compile \\cFoo");
    assert!(pattern.is_match("FOO"));
}

/// Cancelling a search prompt restores the last committed pattern through the
/// same compile, so a `\c` pattern keeps its override instead of clearing the
/// highlight.
#[test]
fn cancelling_search_prompt_restores_last_search_with_case_override() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "bar\nFOO\nbaz");
    feed_keys(&mut app, ":set ignorecase smartcase\r");
    feed_keys(&mut app, "/\\cFoo\r");
    assert_eq!(app.active_editor().cursor(), (1, 0));

    feed_keys(&mut app, "/x");
    app.handle_search_field_key(key(KeyCode::Esc));
    app.handle_search_field_key(key(KeyCode::Esc));
    assert!(app.search_field.is_none(), "Esc Esc must close the prompt");
    let pattern = app
        .active_editor()
        .search_state()
        .pattern
        .clone()
        .expect("the restored last search must compile");
    assert!(pattern.is_match("FOO"));
}

// ── :set background= tests ───────────────────────────────────────────────

#[test]
fn colon_set_background_dark_swaps_theme() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("set background=dark");
    let msg = app.bus.last_body_or_empty().to_string();
    assert_eq!(
        msg, "background=dark",
        "expected background=dark, got: {msg}"
    );
}

#[test]
fn colon_set_background_light_swaps_theme() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("set background=light");
    let msg = app.bus.last_body_or_empty().to_string();
    assert_eq!(
        msg, "background=light",
        "expected background=light, got: {msg}"
    );
}

#[test]
fn colon_set_background_unknown_errors() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("set background=mauve");
    let msg = app.bus.last_body_or_empty().to_string();
    assert!(
        msg.starts_with("E:"),
        "expected E: error for unknown background, got: {msg}"
    );
}

#[test]
fn esc_on_empty_command_prompt_dismisses() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.open_command_prompt();
    assert!(app.command_field.is_some());
    // Empty field shows a popup with all commands. First Esc dismisses popup.
    if app.completion.is_some() {
        app.handle_command_field_key(key(KeyCode::Esc));
        assert!(app.completion.is_none(), "first Esc must dismiss popup");
        assert!(
            app.command_field.is_some(),
            "field stays open after popup Esc"
        );
    }
    // Second Esc (or first if no popup) closes the empty field.
    app.handle_command_field_key(key(KeyCode::Esc));
    assert!(
        app.command_field.is_none(),
        "empty : prompt should close on Esc"
    );
}

#[test]
fn esc_on_nonempty_command_drops_to_normal_then_closes() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.open_command_prompt();
    app.handle_command_field_key(key(KeyCode::Char('w')));
    // Esc1: a single press dismisses the popup AND leaves Insert mode.
    assert!(app.completion.is_some(), "popup must be open after 'w'");
    app.handle_command_field_key(key(KeyCode::Esc));
    assert!(app.completion.is_none(), "Esc must dismiss popup");
    assert!(app.command_field.is_some(), "field stays open after Esc");
    assert_eq!(
        app.command_field.as_ref().unwrap().coarse_mode(),
        hjkl_form::CoarseMode::Normal,
        "single Esc must also leave Insert mode"
    );
    // Esc2: from Normal, close the field.
    app.handle_command_field_key(key(KeyCode::Esc));
    assert!(app.command_field.is_none());
}

#[test]
fn esc_on_empty_search_prompt_dismisses() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.open_search_prompt(SearchDir::Forward);
    assert!(app.search_field.is_some());
    app.handle_search_field_key(key(KeyCode::Esc));
    assert!(
        app.search_field.is_none(),
        "empty / prompt should close on Esc"
    );
}

#[test]
fn edit_no_arg_no_filename_e32() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("e");
    let msg = app.bus.last_body_or_empty().to_string();
    assert!(msg.contains("E32"), "expected E32, got: {msg}");
}

// ── Command completion popup tests (new popup-based flow) ──────────────────

#[test]
fn colon_typing_opens_completion_popup() {
    // Typing in `:` prompt should open the completion popup live.
    let mut app = App::new(None, false, None, None).unwrap();
    app.open_command_prompt();
    type_str(&mut app, "w");
    // After typing "w", popup must be Some with at least one "w*" candidate.
    assert!(
        app.completion.is_some(),
        "completion popup must open after typing in : prompt"
    );
    let popup = app.completion.as_ref().unwrap();
    assert!(!popup.is_empty(), "popup must have candidates for 'w'");
    // All visible candidates must start with 'w'.
    for &idx in &popup.visible {
        let label = &popup.all_items[idx].label;
        assert!(
            label.starts_with('w'),
            "candidate {label:?} must start with 'w'"
        );
    }
}

#[test]
fn colon_popup_items_have_docs() {
    // Each candidate in the popup must have a detail string.
    let mut app = App::new(None, false, None, None).unwrap();
    app.open_command_prompt();
    type_str(&mut app, "e");
    let popup = app.completion.as_ref().expect("popup must be open");
    // Find the "edit" candidate and check it has a detail.
    let edit_item = popup
        .all_items
        .iter()
        .find(|i| i.label == "edit" || i.label.starts_with("edit"));
    assert!(edit_item.is_some(), "should find an 'edit*' candidate");
    let item = edit_item.unwrap();
    assert!(
        item.detail.is_some(),
        "command item must have a detail/doc string"
    );
}

#[test]
fn colon_colo_completes_to_colorscheme_command() {
    // `:colo<Tab>`-style: typing "colo" must surface the registered
    // `colorscheme` command as a candidate now that it lives in the host
    // registry.
    let mut app = App::new(None, false, None, None).unwrap();
    app.open_command_prompt();
    type_str(&mut app, "colo");
    let popup = app
        .completion
        .as_ref()
        .expect("popup must be open for 'colo'");
    assert!(
        popup.all_items.iter().any(|i| i.label == "colorscheme"),
        "typing 'colo' must offer the 'colorscheme' command candidate"
    );
}

#[test]
fn colon_map_completes_to_map_family_command() {
    // Issue #307: `:map` executes via a bespoke intercept (it lives in neither
    // ex registry), so command-name completion must inject it as a supplemental
    // candidate. Typing "map" must surface map-family verbs like `noremap`.
    let mut app = App::new(None, false, None, None).unwrap();
    app.open_command_prompt();
    type_str(&mut app, "map");
    let popup = app
        .completion
        .as_ref()
        .expect("popup must be open for 'map'");
    assert!(
        popup.all_items.iter().any(|i| i.label == "map"),
        "typing 'map' must offer the 'map' command candidate"
    );
}

#[test]
fn colon_debug_completes_to_debug_command() {
    // Issue #307: `:debug` is an app-intercepted, unregistered command; it must
    // still appear as a completion candidate.
    let mut app = App::new(None, false, None, None).unwrap();
    app.open_command_prompt();
    type_str(&mut app, "deb");
    let popup = app
        .completion
        .as_ref()
        .expect("popup must be open for 'deb'");
    assert!(
        popup.all_items.iter().any(|i| i.label == "debug"),
        "typing 'deb' must offer the 'debug' command candidate"
    );
}

#[test]
fn colon_debug_arg_completes_on_and_off_from_the_table() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.open_command_prompt();
    type_str(&mut app, "debug ");
    let popup = app
        .completion
        .as_ref()
        .expect("popup must be open for 'debug '");
    let labels: Vec<&str> = popup.all_items.iter().map(|i| i.label.as_str()).collect();
    assert_eq!(
        labels,
        vec!["off", "on"],
        "'debug ' must offer the table's on/off choices"
    );

    // Prefix filtering works on the table choices too.
    let mut app = App::new(None, false, None, None).unwrap();
    app.open_command_prompt();
    type_str(&mut app, "debug on");
    let popup = app
        .completion
        .as_ref()
        .expect("popup must be open for 'debug on'");
    let labels: Vec<&str> = popup.all_items.iter().map(|i| i.label.as_str()).collect();
    assert_eq!(labels, vec!["on"]);
}

#[test]
fn colon_syntax_arg_still_completes_host_enum_choices() {
    // `:syntax` is an `ArgKind::Enum` host command: its choices still come from
    // the command table's entry in the shared lookup.
    let mut app = App::new(None, false, None, None).unwrap();
    app.open_command_prompt();
    type_str(&mut app, "syntax ");
    let popup = app
        .completion
        .as_ref()
        .expect("popup must be open for 'syntax '");
    let labels: Vec<&str> = popup.all_items.iter().map(|i| i.label.as_str()).collect();
    assert_eq!(labels, vec!["disable", "enable", "off", "on"]);
}

#[test]
fn colon_app_only_candidates_carry_their_table_arg_usage() {
    for (typed, label, usage) in [("deb", "debug", "<value>"), ("map", "map", "<args>")] {
        let mut app = App::new(None, false, None, None).unwrap();
        app.open_command_prompt();
        type_str(&mut app, typed);
        let popup = app
            .completion
            .as_ref()
            .unwrap_or_else(|| panic!("popup must be open for '{typed}'"));
        let item = popup
            .all_items
            .iter()
            .find(|i| i.label == label)
            .unwrap_or_else(|| panic!("'{typed}' must offer '{label}'"));
        assert_eq!(
            item.detail.as_deref(),
            Some(usage),
            "'{label}' must show the table's argument usage"
        );
    }
}

#[test]
fn colon_abbreviation_completion_offers_the_lookup_target() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.open_command_prompt();
    type_str(&mut app, "wr");
    let popup = app
        .completion
        .as_ref()
        .expect("popup must be open for 'wr'");
    let labels: Vec<&str> = popup.all_items.iter().map(|i| i.label.as_str()).collect();
    assert!(
        labels.contains(&"write"),
        "typing 'wr' must offer 'write': {labels:?}"
    );
    assert!(
        labels.iter().all(|l| l.starts_with("wr")),
        "candidates must match the typed prefix: {labels:?}"
    );
    let write = popup
        .all_items
        .iter()
        .find(|i| i.label == "write")
        .expect("write candidate");
    assert_eq!(
        write.detail.as_deref(),
        Some("<path>"),
        "'write' takes its argument usage from the table"
    );
    assert_eq!(
        crate::app::command_table::resolve("wr").map(|c| c.name),
        Some("write"),
        "completion's lookup resolves the abbreviation like the table"
    );
    assert!(
        app.command_line_is_runnable(),
        "':wr' must resolve as a runnable command"
    );
}

/// The accept-text code must not append a command's trailing space to an
/// ARGUMENT candidate whose label happens to be a command name: a file named
/// `map` completed with `:e <Tab>` accepts as `e map`.
#[test]
fn accepting_a_path_candidate_named_like_a_command_adds_no_space() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("map"), b"x").unwrap();
    let _cwd = crate::test_cwd::CwdGuard::enter(tmp.path());

    let mut app = App::new(None, false, None, None).unwrap();
    app.open_command_prompt();
    type_str(&mut app, "e map");
    let popup = app
        .completion
        .as_ref()
        .expect("path completion popup must be open for 'e map'");
    assert_eq!(
        popup.selected_item().map(|i| i.label.as_str()),
        Some("map"),
        "precondition: the path candidate is the file named `map`"
    );
    assert!(
        app.command_completion_is_arg(),
        "precondition: the popup is completing the path argument"
    );
    assert!(
        crate::app::command_table::resolve("map").is_some(),
        "precondition: `map` is also a command table entry"
    );

    app.accept_command_completion();
    assert_eq!(
        app.command_field.as_ref().unwrap().text(),
        "e map",
        "an argument candidate must not get a command's trailing space"
    );
}

/// At the command position the table's argument kind still appends the
/// trailing space when accepting, while Enter on the exact runnable command
/// executes it directly instead of accepting.
#[test]
fn accepting_app_only_command_candidates_appends_their_table_space() {
    for typed in ["map", "debug"] {
        let mut app = App::new(None, false, None, None).unwrap();
        app.open_command_prompt();
        type_str(&mut app, typed);
        assert_eq!(
            app.completion
                .as_ref()
                .and_then(|p| p.selected_item().map(|i| i.label.as_str())),
            Some(typed),
            "precondition: `{typed}` is the selected command candidate"
        );
        assert!(!app.command_completion_is_arg(), "command position");
        assert!(
            app.command_line_is_runnable(),
            "`:{typed}` must resolve as a runnable command"
        );
        app.accept_command_completion();
        assert_eq!(
            app.command_field.as_ref().unwrap().text(),
            format!("{typed} "),
            "accepting `{typed}` at the command position must append its arg space"
        );
    }

    for typed in ["map", "debug"] {
        let mut app = App::new(None, false, None, None).unwrap();
        app.open_command_prompt();
        type_str(&mut app, typed);
        app.handle_command_field_key(key(KeyCode::Enter));
        assert!(
            app.command_field.is_none(),
            "`:{typed}<Enter>` must execute directly, not accept on navigated input"
        );
    }
}

#[test]
fn colon_colorscheme_arg_completes_theme_names() {
    // `:colorscheme tok` must complete to `tokyonight` (theme-name arg
    // completion driven by ArgSources.colorschemes).
    let mut app = App::new(None, false, None, None).unwrap();
    app.open_command_prompt();
    type_str(&mut app, "colorscheme tok");
    let popup = app
        .completion
        .as_ref()
        .expect("popup must be open for 'colorscheme tok'");
    assert!(
        popup.all_items.iter().any(|i| i.label == "tokyonight"),
        "'colorscheme tok' must complete to 'tokyonight'"
    );
    assert!(
        popup.all_items.iter().all(|i| i.label.starts_with("tok")),
        "arg candidates must all match the typed prefix"
    );
}

#[test]
fn colon_colorscheme_arg_completes_all_bundled_names() {
    // `:colorscheme ` (empty arg prefix) must offer every bundled scheme.
    let mut app = App::new(None, false, None, None).unwrap();
    app.open_command_prompt();
    type_str(&mut app, "colorscheme ");
    let popup = app
        .completion
        .as_ref()
        .expect("popup must be open for 'colorscheme '");
    for name in crate::theme::bundled_theme_names() {
        assert!(
            popup.all_items.iter().any(|i| i.label == name),
            "'colorscheme ' must offer bundled scheme {name:?}"
        );
    }
}

#[test]
fn colon_tab_navigates_popup_forward() {
    // "w" opens popup; Tab moves selection forward.
    let mut app = App::new(None, false, None, None).unwrap();
    app.open_command_prompt();
    type_str(&mut app, "w");
    assert!(app.completion.is_some());
    let initial_sel = app.completion.as_ref().unwrap().selected;
    app.handle_command_field_key(tab_key()); // select_next
    let after_tab = app.completion.as_ref().unwrap().selected;
    // selected should have moved
    let visible_len = app.completion.as_ref().unwrap().visible.len();
    if visible_len > 1 {
        assert_ne!(initial_sel, after_tab, "Tab must advance selection");
    }
}

#[test]
fn colon_shift_tab_navigates_popup_backward() {
    // "w" opens popup; Tab forward; S-Tab back.
    let mut app = App::new(None, false, None, None).unwrap();
    app.open_command_prompt();
    type_str(&mut app, "w");
    assert!(app.completion.is_some());
    let visible_len = app.completion.as_ref().unwrap().visible.len();
    if visible_len > 1 {
        app.handle_command_field_key(tab_key()); // move forward
        let after_tab = app.completion.as_ref().unwrap().selected;
        app.handle_command_field_key(shift_tab_key()); // move back
        let after_btab = app.completion.as_ref().unwrap().selected;
        assert_ne!(after_tab, after_btab, "S-Tab must move selection back");
    }
}

#[test]
fn colon_enter_accepts_selected_item_no_execute() {
    // Typing "e" resolves to a runnable command (`edit`), so a bare Enter would
    // execute it. But once the user NAVIGATES the popup, Enter must accept the
    // highlighted candidate (field stays open) rather than execute.
    let mut app = App::new(None, false, None, None).unwrap();
    app.open_command_prompt();
    type_str(&mut app, "e");
    assert!(
        app.completion.is_some(),
        "popup must be open after typing 'e'"
    );
    // Navigate off the auto-selected best match, then accept with Enter.
    app.handle_command_field_key(key(KeyCode::Tab));
    app.handle_command_field_key(key(KeyCode::Enter));
    // Popup must now be closed.
    assert!(
        app.completion.is_none(),
        "popup must close after Enter-accept"
    );
    // Command field must still be open (not yet executed).
    assert!(
        app.command_field.is_some(),
        "command field must stay open after Enter-accept"
    );
    // Field must now contain the accepted command name.
    let text = app.command_field.as_ref().unwrap().text();
    assert!(!text.is_empty(), "field must contain accepted text");
}

#[test]
fn colon_accept_arg_command_appends_space() {
    // Accepting an arg-taking command (`edit` → `ArgKind::Path`) appends a
    // trailing space so the user can type the argument. Drive the accept
    // mechanism directly (the Enter routing for a complete/runnable command is
    // covered separately by the alias/exact-match tests).
    let mut app = App::new(None, false, None, None).unwrap();
    app.open_command_prompt();
    type_str(&mut app, "edit");
    assert!(app.completion.is_some(), "popup must be open");
    // Find "edit" in the popup and select it.
    let popup = app.completion.as_ref().unwrap();
    let edit_vis_idx = popup
        .visible
        .iter()
        .position(|&idx| popup.all_items[idx].label == "edit");
    if let Some(vis_idx) = edit_vis_idx {
        app.completion.as_mut().unwrap().selected = vis_idx;
        app.accept_command_completion();
        let text = app.command_field.as_ref().unwrap().text();
        assert!(
            text.ends_with(' '),
            "arg-taking command 'edit' must have trailing space after accept: {text:?}"
        );
    }
    // If "edit" isn't in the popup candidates, we skip the rest of the assertion.
}

#[test]
fn colon_enter_exact_match_executes_directly() {
    // Typing a full no-arg command name (e.g. "wq") that exactly matches the
    // selected candidate must EXECUTE on the first Enter — accepting would be a
    // no-op (line already == candidate, no trailing space), so we skip the
    // accept step and run directly rather than requiring a second Enter.
    let mut app = App::new(None, false, None, None).unwrap();
    app.open_command_prompt();
    type_str(&mut app, "wq");
    // Popup is open with "wq" highlighted (it's a real command). Ensure "wq" is
    // the selected candidate so accept would be a no-op.
    let wq_vis_idx = app.completion.as_ref().and_then(|popup| {
        popup
            .visible
            .iter()
            .position(|&idx| popup.all_items[idx].label == "wq")
    });
    if let (Some(vis_idx), Some(popup)) = (wq_vis_idx, app.completion.as_mut()) {
        popup.selected = vis_idx;
        // accept-would-change must be false for an exact match.
        assert!(
            !app.command_accept_would_change_line(),
            "exact-match 'wq' should not change the line on accept"
        );
    }
    app.handle_command_field_key(key(KeyCode::Enter));
    // Single Enter executed: the command field is closed (not still awaiting a
    // second Enter).
    assert!(
        app.command_field.is_none(),
        "exact-match command must execute on the first Enter (field closed)"
    );
}

#[test]
fn colon_alias_command_executes_directly() {
    // ":w" is an alias of "write". The popup only lists canonical names
    // (write, wall, wnext…), so "w" is never an item — but typing ":w<Enter>"
    // must run write, NOT accept the top-ranked "wa*" candidate.
    let mut app = App::new(None, false, None, None).unwrap();
    app.open_command_prompt();
    type_str(&mut app, "w");
    // Popup is open and the typed line resolves to a runnable command.
    assert!(app.completion.is_some(), "popup should be open after 'w'");
    assert!(
        app.command_line_is_runnable(),
        "':w' must resolve as a runnable command via its alias"
    );
    app.handle_command_field_key(key(KeyCode::Enter));
    assert!(
        app.command_field.is_none(),
        "alias command ':w' must execute on the first Enter (field closed)"
    );
}

#[test]
fn colon_navigated_popup_still_accepts_over_runnable_alias() {
    // If the user actively navigates the popup away from the default, Enter
    // should accept the chosen candidate even when the typed prefix happens to
    // be a runnable alias.
    let mut app = App::new(None, false, None, None).unwrap();
    app.open_command_prompt();
    type_str(&mut app, "w");
    // Navigate off the auto-selected best match.
    app.handle_command_field_key(key(KeyCode::Tab));
    let selected_label = app
        .completion
        .as_ref()
        .and_then(|p| p.selected_item())
        .map(|i| i.label.clone());
    app.handle_command_field_key(key(KeyCode::Enter));
    // Accept replaces the line with the selected candidate; the field stays
    // open (awaiting the execute Enter) rather than running ":w".
    assert!(
        app.command_field.is_some(),
        "navigated accept must not execute the alias"
    );
    if let Some(label) = selected_label {
        let text = app.command_field.as_ref().unwrap().text();
        assert_eq!(
            text.trim_end(),
            label,
            "line must become the navigated candidate (modulo arg space)"
        );
    }
}

#[test]
fn colon_empty_prompt_has_no_popup_and_esc_closes_in_one_press() {
    // A bare `:` must not show the completion popup (it would dump every
    // command and force a second Esc). One Esc closes the empty prompt.
    let mut app = App::new(None, false, None, None).unwrap();
    app.open_command_prompt();
    assert!(app.command_field.is_some());
    assert!(
        app.completion.is_none(),
        "empty `:` prompt must not show a popup"
    );
    app.handle_command_field_key(key(KeyCode::Esc));
    assert!(
        app.command_field.is_none(),
        "single Esc must close an empty `:` prompt"
    );
}

#[test]
fn colon_esc_with_popup_open_clears_popup_and_propagates() {
    // "w" → popup opens → Esc → popup clears AND the Esc propagates to the
    // field's normal handling (a single Esc both dismisses the popup and steps
    // the prompt's vim mode out of Insert — it does NOT require a second Esc).
    let mut app = App::new(None, false, None, None).unwrap();
    app.open_command_prompt();
    type_str(&mut app, "w");
    let text_before = app.command_field.as_ref().unwrap().text();
    assert!(app.completion.is_some());
    assert_eq!(
        app.command_field.as_ref().unwrap().coarse_mode(),
        hjkl_form::CoarseMode::Insert,
        "prompt starts in Insert mode"
    );
    app.handle_command_field_key(key(KeyCode::Esc));
    assert!(
        app.completion.is_none(),
        "completion must be cleared after Esc with popup open"
    );
    assert!(
        app.command_field.is_some(),
        "command field must stay open (non-empty text → Normal, not closed)"
    );
    // Esc propagated: the field left Insert mode (no second Esc needed).
    assert_eq!(
        app.command_field.as_ref().unwrap().coarse_mode(),
        hjkl_form::CoarseMode::Normal,
        "Esc must also leave Insert mode, not only dismiss the popup"
    );
    // Text must be unchanged (Esc dismissed popup + changed mode, didn't edit).
    let text_after = app.command_field.as_ref().unwrap().text();
    assert_eq!(
        text_before, text_after,
        "Esc must keep typed text when dismissing popup"
    );
}

#[test]
fn colon_popup_closes_when_no_match() {
    // Type something that has no matching command → popup must be None.
    let mut app = App::new(None, false, None, None).unwrap();
    app.open_command_prompt();
    type_str(&mut app, "zzzzzzz_no_such_cmd");
    assert!(
        app.completion.is_none(),
        "popup must be None when no candidates match"
    );
}

#[test]
fn colon_ctrl_n_navigates_popup_when_open() {
    // When popup is open, C-n must move selection forward (not history nav).
    let mut app = App::new(None, false, None, None).unwrap();
    app.open_command_prompt();
    type_str(&mut app, "w");
    assert!(app.completion.is_some());
    let sel_before = app.completion.as_ref().unwrap().selected;
    let visible_len = app.completion.as_ref().unwrap().visible.len();
    app.handle_command_field_key(ctrl_key('n'));
    if visible_len > 1 {
        let sel_after = app.completion.as_ref().unwrap().selected;
        assert_ne!(sel_before, sel_after, "C-n must advance selection in popup");
    }
}

#[test]
fn tab_expands_percent_at_caret_not_eol() {
    // `%` must expand at the REAL caret, not end-of-line. Build a command line
    // with the caret parked in the MIDDLE (right after `%`), then Tab: the
    // `%` under the caret expands and the trailing text is preserved.
    let mut app = App::new(None, false, None, None).unwrap();
    app.active_mut().filename = Some(std::path::PathBuf::from("src/main.rs"));
    app.open_command_prompt();
    // Line "e % x"; caret lands at end (col 5) after typing.
    type_str(&mut app, "e % x");
    // Move caret left twice: col 5 → 3, i.e. onto the space right after `%`,
    // so the token under the caret is `%` (mid-line, NOT at EOL where it'd be `x`).
    app.handle_command_field_key(key(KeyCode::Left));
    app.handle_command_field_key(key(KeyCode::Left));
    assert_eq!(
        app.command_field.as_ref().unwrap().cursor().1,
        3,
        "caret must be parked mid-line before Tab"
    );
    app.handle_command_field_key(key(KeyCode::Tab));
    // `%` spliced at the caret; the trailing " x" is preserved verbatim.
    assert_eq!(
        app.command_field.as_ref().unwrap().text(),
        "e src/main.rs x",
        "mid-line % must expand at the caret, leaving the tail intact"
    );
}

#[test]
fn tab_expands_cfile_from_buffer_cursor() {
    // End-to-end: `<cfile>` on the command line expands to the path under the
    // ACTIVE BUFFER's cursor (not the command line's caret).
    let mut app = App::new(None, false, None, None).unwrap();
    let content = "see src/main.rs here";
    seed_buffer(&mut app, content);
    // Park the buffer cursor on the path (char col == byte col; line is ASCII).
    let col = content.find("main").unwrap();
    app.active_editor_mut().jump_cursor(0, col);
    app.open_command_prompt();
    type_str(&mut app, "e <cfile>");
    app.handle_command_field_key(key(KeyCode::Tab));
    assert_eq!(
        app.command_field.as_ref().unwrap().text(),
        "e src/main.rs",
        "<cfile> must expand to the filename under the buffer cursor"
    );
}

#[test]
fn tab_expands_cword_from_buffer_cursor() {
    // End-to-end: `<cword>` expands to the keyword-class word under the buffer
    // cursor — stopping at punctuation (here the path's `/` and `.`).
    let mut app = App::new(None, false, None, None).unwrap();
    let content = "let foo_bar = 1";
    seed_buffer(&mut app, content);
    let col = content.find("foo").unwrap();
    app.active_editor_mut().jump_cursor(0, col);
    app.open_command_prompt();
    type_str(&mut app, "e <cword>");
    app.handle_command_field_key(key(KeyCode::Tab));
    assert_eq!(
        app.command_field.as_ref().unwrap().text(),
        "e foo_bar",
        "<cword> must expand to the word under the buffer cursor"
    );
}

#[test]
fn tab_cfile_on_whitespace_leaves_token() {
    // Cursor on whitespace → `<cfile>` yields nothing, so the token is left in
    // place unchanged (vim parity).
    let mut app = App::new(None, false, None, None).unwrap();
    let content = "word   other";
    seed_buffer(&mut app, content);
    // Column 5 sits in the run of spaces.
    app.active_editor_mut().jump_cursor(0, 5);
    app.open_command_prompt();
    type_str(&mut app, "e <cfile>");
    app.handle_command_field_key(key(KeyCode::Tab));
    assert_eq!(
        app.command_field.as_ref().unwrap().text(),
        "e <cfile>",
        "off-token <cfile> must be left in place"
    );
}

// ── Enter over an ARGUMENT completion ───────────────────────────────────

/// Enter must accept the highlighted argument candidate, exactly like it does
/// for a command name. It used to run the half-typed line instead: the
/// "line is already runnable → execute" exit is there so `:w<Enter>` writes
/// rather than accepting `wall`, but an argument's leading word (`set`,
/// `colorscheme`, `e`) is runnable by construction, so that exit fired for
/// every argument popup and threw the selection away.
#[test]
fn enter_accepts_the_selected_option_argument() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.open_command_prompt();
    type_str(&mut app, "set foldmet");
    assert_eq!(
        app.completion
            .as_ref()
            .and_then(|p| p.selected_item().map(|i| i.label.clone())),
        Some("foldmethod".to_string()),
        "precondition: the popup must offer `foldmethod`"
    );
    assert_eq!(
        app.completion.as_ref().map(|p| p.selected),
        Some(0),
        "precondition: the first item is selected — the case that was broken"
    );

    app.handle_command_field_key(key(KeyCode::Enter));
    assert_eq!(
        app.command_field.as_ref().map(|f| f.text()),
        Some("set foldmethod".to_string()),
        "Enter must accept the candidate and keep the prompt open"
    );
    assert!(app.completion.is_none(), "accepting consumes the popup");

    // The second Enter runs it, as with command-name completion.
    app.handle_command_field_key(key(KeyCode::Enter));
    assert!(app.command_field.is_none(), "second Enter executes");
}

/// Same for a value argument sourced from the app (`:colorscheme <name>`).
#[test]
fn enter_accepts_the_selected_colorscheme_argument() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.open_command_prompt();
    type_str(&mut app, "colorscheme drac");
    assert_eq!(
        app.completion
            .as_ref()
            .and_then(|p| p.selected_item().map(|i| i.label.clone())),
        Some("dracula".to_string()),
        "precondition: the popup must offer `dracula`"
    );

    app.handle_command_field_key(key(KeyCode::Enter));
    assert_eq!(
        app.command_field.as_ref().map(|f| f.text()),
        Some("colorscheme dracula".to_string())
    );
}

/// The command-name rule is unchanged: a runnable line executes on the first
/// Enter instead of accepting a longer candidate off the popup.
#[test]
fn enter_still_runs_a_runnable_command_name_instead_of_accepting() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.open_command_prompt();
    // `w` is an alias for `write`; the popup lists `wall`, `wq`, … but Enter
    // must run `:w`, not accept one of them.
    type_str(&mut app, "w");
    assert!(app.completion.is_some(), "precondition: popup is open");
    app.handle_command_field_key(key(KeyCode::Enter));
    assert!(
        app.command_field.is_none(),
        "a runnable command name executes on the first Enter"
    );
}

/// `command_completion_is_arg` keys off the replace range, so it must not be
/// fooled by a leading range prefix: `:8,3d` completes a command NAME.
#[test]
fn command_completion_is_arg_is_false_for_a_ranged_command_name() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.open_command_prompt();
    type_str(&mut app, "8,3d");
    assert!(
        app.completion.is_some(),
        "precondition: ranged command names complete"
    );
    assert!(
        !app.command_completion_is_arg(),
        "the token after a range prefix is still the command name"
    );
}

// ── `:colorscheme` live preview ─────────────────────────────────────────

/// Open `:colorscheme ` and walk the popup until the highlighted candidate is
/// a scheme other than the active one, so the assertions do not depend on
/// where the current theme happens to sit in the alphabetical list. Returns
/// the scheme now highlighted.
fn preview_a_different_scheme(app: &mut App) -> String {
    let before = app.colorscheme.clone();
    app.open_command_prompt();
    type_str(app, "colorscheme ");
    assert!(
        app.completion.is_some(),
        "precondition: the popup must list the bundled schemes"
    );
    for _ in 0..16 {
        app.handle_command_field_key(key(KeyCode::Down));
        let sel = app
            .completion
            .as_ref()
            .and_then(|p| p.selected_item().map(|i| i.label.clone()))
            .expect("popup stays open while navigating");
        if sel != before {
            return sel;
        }
    }
    panic!("popup never highlighted a scheme other than {before}");
}

/// Moving through the `:colorscheme` popup applies each theme, so it can be
/// judged on the real buffer rather than by its name.
#[test]
fn colorscheme_popup_navigation_previews_the_theme() {
    let mut app = App::new(None, false, None, None).unwrap();
    let before = app.colorscheme.clone();
    let previewed = preview_a_different_scheme(&mut app);

    assert_ne!(previewed, before, "sanity: a different scheme is selected");
    assert_eq!(
        app.colorscheme, previewed,
        "the highlighted candidate must be the applied theme"
    );
    // The chrome follows too, not just the recorded name.
    assert_eq!(
        app.theme.ui.background,
        crate::theme::load_named(&previewed).unwrap().ui.background,
        "the UI theme must be the previewed scheme's"
    );
}

/// Leaving the prompt without running the command puts the original theme
/// back — a preview must never become permanent by accident.
#[test]
fn escaping_the_prompt_restores_the_pre_preview_theme() {
    let mut app = App::new(None, false, None, None).unwrap();
    let before = app.colorscheme.clone();
    preview_a_different_scheme(&mut app);
    assert_ne!(app.colorscheme, before, "precondition: preview applied");

    // First Esc dismisses the popup and leaves Insert; second closes the prompt.
    app.handle_command_field_key(key(KeyCode::Esc));
    app.handle_command_field_key(key(KeyCode::Esc));
    assert!(app.command_field.is_none(), "prompt must be closed");
    assert_eq!(app.colorscheme, before, "the original theme is restored");
    assert_eq!(
        app.theme.ui.background,
        crate::theme::load_named(&before).unwrap().ui.background,
        "the UI theme is restored too, not just the recorded name"
    );
    assert!(
        app.theme_preview_restore.is_none(),
        "the saved scheme is consumed"
    );
}

/// Running the command keeps the previewed theme — the accepted candidate is
/// what `:colorscheme` then applies for real.
#[test]
fn running_colorscheme_keeps_the_previewed_theme() {
    let mut app = App::new(None, false, None, None).unwrap();
    let picked = preview_a_different_scheme(&mut app);
    assert_eq!(
        app.colorscheme, picked,
        "precondition: the preview is applied before anything is run"
    );

    // Enter accepts the candidate into the line, the second Enter runs it.
    app.handle_command_field_key(key(KeyCode::Enter));
    assert_eq!(
        app.command_field.as_ref().map(|f| f.text()),
        Some(format!("colorscheme {picked}"))
    );
    app.handle_command_field_key(key(KeyCode::Enter));
    assert!(app.command_field.is_none(), "second Enter runs it");
    assert_eq!(app.colorscheme, picked, "the chosen scheme stays applied");
    assert!(app.theme_preview_restore.is_none());
}

/// Typing a DIFFERENT command after previewing must not leave the preview
/// applied: the theme goes back before the typed command runs.
#[test]
fn running_another_command_after_a_preview_restores_the_theme() {
    let mut app = App::new(None, false, None, None).unwrap();
    let before = app.colorscheme.clone();
    preview_a_different_scheme(&mut app);
    assert_ne!(app.colorscheme, before, "precondition: preview applied");

    // Replace the line with an unrelated command and run it.
    app.handle_command_field_key(key(KeyCode::Esc)); // dismiss popup, leave Insert
    app.command_field
        .as_mut()
        .expect("prompt still open")
        .set_text("nohlsearch");
    app.handle_command_field_key(key(KeyCode::Enter));
    assert!(app.command_field.is_none());
    assert_eq!(
        app.colorscheme, before,
        "a preview must not survive an unrelated command"
    );
}

/// <C-c> abandons the prompt outright; the preview goes with it.
#[test]
fn ctrl_c_on_the_prompt_restores_the_pre_preview_theme() {
    use ttyr::event::{
        KeyEvent,
        KeyModifiers,
    };
    let mut app = App::new(None, false, None, None).unwrap();
    let before = app.colorscheme.clone();
    preview_a_different_scheme(&mut app);
    assert_ne!(app.colorscheme, before, "precondition: preview applied");

    app.handle_keypress(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
    assert!(app.command_field.is_none(), "<C-c> closes the prompt");
    assert_eq!(app.colorscheme, before, "the original theme is restored");
}

/// The abbreviation vim users actually type (`:colo`) resolves to the same
/// command, so it previews too.
#[test]
fn colo_abbreviation_previews_as_well() {
    let mut app = App::new(None, false, None, None).unwrap();
    let before = app.colorscheme.clone();
    app.open_command_prompt();
    type_str(&mut app, "colo ");
    assert!(app.completion.is_some(), "precondition: popup is open");
    for _ in 0..16 {
        app.handle_command_field_key(key(KeyCode::Down));
        if app.colorscheme != before {
            return;
        }
    }
    panic!("`:colo ` never previewed a scheme (current {before})");
}

/// Only `:colorscheme` arguments preview. A `:set` value popup must not touch
/// the theme, however its candidates are named.
#[test]
fn other_argument_popups_do_not_preview_a_theme() {
    let mut app = App::new(None, false, None, None).unwrap();
    let before = app.colorscheme.clone();
    app.open_command_prompt();
    type_str(&mut app, "set foldm");
    assert!(app.completion.is_some(), "precondition: popup is open");
    app.handle_command_field_key(key(KeyCode::Down));
    assert_eq!(
        app.colorscheme, before,
        "no theme change from a `:set` popup"
    );
    assert!(app.theme_preview_restore.is_none());
}

/// Feed `keys` through the app's own key handling, as the event loop does,
/// with `\r` standing for `<CR>`.
fn feed_keys(app: &mut App, keys: &str) {
    for c in keys.chars() {
        let code = if c == '\r' {
            KeyCode::Enter
        } else {
            KeyCode::Char(c)
        };
        app.handle_key_event(key(code));
    }
}

#[test]
fn visual_search_extends_the_selection() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "foo bar baz qux");
    feed_keys(&mut app, "v/baz\rd");
    let lines = rope_to_lines_vec(&app.active_editor().buffer().rope());
    assert_eq!(lines[0], "az qux");
}

#[test]
fn visual_backward_search_extends_the_selection() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "foo bar baz qux");
    feed_keys(&mut app, "$v?bar\rd");
    let lines = rope_to_lines_vec(&app.active_editor().buffer().rope());
    assert_eq!(lines[0], "foo ");
}

#[test]
fn visual_line_search_extends_the_selection() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "foo\nbar\nbaz\nend");
    feed_keys(&mut app, "V/baz");
    app.handle_key_event(key(KeyCode::Enter));
    feed_keys(&mut app, "d");
    let lines = rope_to_lines_vec(&app.active_editor().buffer().rope());
    assert_eq!(lines, vec!["end"]);
}

#[test]
fn macro_records_and_replays_a_search() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "a g b g c g d");
    feed_keys(&mut app, "qq/g\rq");
    assert_eq!(app.active_editor().cursor(), (0, 2));
    let reg = app
        .active_editor()
        .with_registers(|r| r.read('q').map(|s| s.text.clone()));
    assert_eq!(reg.as_deref(), Some("/g<CR>"));
    feed_keys(&mut app, "0@q");
    assert!(
        app.search_field.is_none(),
        "the replayed <CR> closes the prompt"
    );
    assert_eq!(app.active_editor().cursor(), (0, 2));
}

#[test]
fn macro_records_and_replays_a_command_line() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "a\nb\nc");
    feed_keys(&mut app, "qq:s/^/x/\rjq@q");
    let lines = rope_to_lines_vec(&app.active_editor().buffer().rope());
    assert_eq!(lines, vec!["xa", "xb", "c"]);
}

#[test]
fn a_long_typed_ex_command_reaches_the_dispatcher_whole() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.disable_swapfiles();
    let (_dir, path) = long_missing_path();
    let command = format!("e {}", path.display());
    app.open_command_prompt();
    type_str(&mut app, &command);
    assert_eq!(app.command_field.as_ref().unwrap().text(), command);
    assert!(app.completion.is_none(), "Enter must submit, not complete");
    app.handle_command_field_key(key(KeyCode::Enter));
    assert_eq!(app.active().filename, Some(path));
}

// ── Key-driven prompt policy: the `!` filter and `/` `?` search prompts ─────
//
// A filter or search prompt is opened by a key and answered by the keys that
// follow it, so the origin that opened it must be one whose keys can follow:
// typed, a mapping's rhs, a macro replay or RPC key input. `Script` and
// `Internal` have no keys following them, so the prompt is refused with an
// error and nothing changes.

/// The refusal a `!` filter reaches the bus with when its origin cannot
/// answer a key prompt.
const FILTER_REFUSED: &str = "E: ! needs a prompt, which this caller cannot show";

/// The refusal a `/` or `?` search reaches the bus with when its origin
/// cannot answer a key prompt.
const SEARCH_REFUSED: &str = "E: search needs a prompt, which this caller cannot show";

/// A typed `!!` opens the filter prompt for the current line.
#[test]
fn typed_filter_operator_opens_the_prompt() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "one\ntwo");
    app.active_editor_mut().jump_cursor(0, 0);
    app.sync_viewport_from_editor();

    app.feed_key(ck('!'), Origin::Typed);
    assert!(
        app.filter_field.is_none(),
        "the first `!` only starts the chord"
    );
    app.feed_key(ck('!'), Origin::Typed);
    assert!(
        app.filter_field.is_some(),
        "a typed `!!` must open the filter prompt"
    );
    assert_eq!(app.filter_pending_range, Some((0, 0)));

    app.feed_key(key(KeyCode::Esc), Origin::Typed);
    assert!(app.filter_field.is_none(), "Esc closes the empty prompt");
}

/// A typed visual-mode `!` goes through the `VisualOp` action (run as an
/// `Internal` action) but its key origin is the typed key, so it still opens
/// the filter prompt and leaves visual mode.
#[test]
fn typed_visual_filter_opens_the_prompt() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "one\ntwo");
    app.feed_key(ck('V'), Origin::Typed);
    assert_eq!(
        app.active_editor().vim_mode(),
        VimMode::VisualLine,
        "precondition: V enters visual-line mode"
    );

    app.feed_key(ck('!'), Origin::Typed);
    assert!(
        app.filter_field.is_some(),
        "a typed visual `!` must open the filter prompt"
    );
    assert!(app.filter_pending_range.is_some());
    assert_eq!(
        app.active_editor().vim_mode(),
        VimMode::Normal,
        "opening the filter prompt leaves visual mode"
    );
}

/// `nvim_input("!!cat\r")` is one stream of keys: the filter prompt opens and
/// the RPC keys that follow fill it and submit it, running the command.
#[cfg(unix)]
#[test]
fn rpc_origin_filter_runs_end_to_end() {
    let stubs = super::stubs::StubPath::new();
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "one\ntwo");
    app.active_editor_mut().jump_cursor(0, 0);
    app.sync_viewport_from_editor();

    app.feed_rpc_keys("!!cat\r");

    assert!(
        app.filter_field.is_none(),
        "the RPC <CR> must close the filter prompt"
    );
    assert!(
        stubs.lines().iter().any(|l| l == "sh -c cat"),
        "the filter must spawn the command; stubs saw {:?}",
        stubs.lines()
    );
    // The stub writes no stdout, so the filtered row is replaced with nothing.
    assert_eq!(
        rope_to_lines_vec(&app.active_editor().buffer().rope()),
        vec!["two"],
        "the filtered row must be replaced by the command's output"
    );
}

/// A `Script` or `Internal` origin cannot answer a key-driven prompt: the
/// visual `!` action refuses with the error and leaves the buffer and visual
/// selection unchanged.
#[test]
fn script_and_internal_origins_cannot_open_the_filter_prompt() {
    for origin in [Origin::Script, Origin::Internal] {
        let mut app = App::new(None, false, None, None).unwrap();
        seed_buffer(&mut app, "one\ntwo");
        app.feed_key(ck('V'), Origin::Typed);
        app.sync_viewport_from_editor();

        let outcome = app.run_action(
            AppAction::VisualOp {
                op: OperatorKind::Filter,
                count: 1,
            },
            1,
            origin,
        );

        assert_eq!(
            outcome.error_text(),
            Some(FILTER_REFUSED),
            "{origin:?} must report the prompt refusal"
        );
        assert!(
            app.filter_field.is_none(),
            "{origin:?} must not open the filter prompt"
        );
        assert!(
            app.filter_pending_range.is_none(),
            "{origin:?} must not leave a pending filter range"
        );
        assert_eq!(
            rope_to_lines_vec(&app.active_editor().buffer().rope()),
            vec!["one", "two"],
            "{origin:?} must leave the buffer unchanged"
        );
        assert_eq!(
            app.active_editor().vim_mode(),
            VimMode::VisualLine,
            "{origin:?} must leave the visual selection unchanged"
        );
    }
}

/// The `!!` chord routed directly on behalf of `Script` or `Internal` (no
/// key feed, so no keys follow) refuses the filter prompt too.
#[test]
fn script_and_internal_key_feeds_cannot_open_the_filter_prompt() {
    for origin in [Origin::Script, Origin::Internal] {
        let mut app = App::new(None, false, None, None).unwrap();
        seed_buffer(&mut app, "one\ntwo");
        app.active_editor_mut().jump_cursor(0, 0);
        app.sync_viewport_from_editor();

        app.route_chord_key_from(ck('!'), origin);
        app.route_chord_key_from(ck('!'), origin);

        assert!(
            app.filter_field.is_none(),
            "{origin:?} must not open the filter prompt"
        );
        assert!(
            app.filter_pending_range.is_none(),
            "{origin:?} must not leave a pending filter range"
        );
        assert_eq!(
            app.bus.last_body_or_empty().to_string(),
            FILTER_REFUSED,
            "{origin:?} must report the prompt refusal"
        );
    }
}

/// A chord prefix that times out resolves as the origin of the key that
/// opened it, so a timeout-resolved search binding still opens the prompt
/// instead of being refused as an internal action.
#[test]
fn timed_out_chord_opens_search_with_the_key_origin() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.app_keymap = hjkl_keymap::Keymap::new(' ');
    app.app_keymap
        .add(
            hjkl_vim::Mode::Normal,
            "q",
            AppAction::OpenSearchPrompt(SearchDir::Forward),
            "search",
        )
        .unwrap();
    app.app_keymap
        .add(
            hjkl_vim::Mode::Normal,
            "qd",
            AppAction::OpenBufferPicker,
            "buffers",
        )
        .unwrap();

    app.feed_key(ck('q'), Origin::Typed);
    assert!(
        app.search_field.is_none(),
        "precondition: q is ambiguous and waits for the timeout"
    );

    let out = app.resolve_chord_timeout(hjkl_vim::Mode::Normal);
    assert!(
        out.is_some_and(|replay| replay.is_empty()),
        "the timeout must resolve the chord"
    );
    assert!(
        app.search_field.is_some(),
        "the timed-out search binding must open the prompt as the key that typed it"
    );
    assert!(
        app.bus.last_body().is_none(),
        "no refusal may be reported: {:?}",
        app.bus.last_body()
    );
}

/// A typed `/` opens the search prompt and commits the pattern.
#[test]
fn typed_search_opens_the_prompt() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "foo bar");
    app.feed_key(ck('/'), Origin::Typed);
    assert!(app.search_field.is_some(), "a typed `/` must open search");
    for c in "bar".chars() {
        app.feed_key(ck(c), Origin::Typed);
    }
    app.feed_key(key(KeyCode::Enter), Origin::Typed);
    assert!(app.search_field.is_none(), "<CR> closes the search prompt");
    assert_eq!(app.active_editor().cursor(), (0, 4));
}

/// A mapping whose rhs is `/` opens the search prompt and the typed keys
/// after it answer and commit it.
#[test]
fn mapping_search_opens_the_prompt() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "foo bar");
    app.dispatch_ex_from("nnoremap , /", Origin::Internal);

    app.feed_key(ck(','), Origin::Typed);
    assert!(
        app.search_field.is_some(),
        "a mapping's `/` must open the search prompt"
    );
    for c in "bar".chars() {
        app.feed_key(ck(c), Origin::Typed);
    }
    app.feed_key(key(KeyCode::Enter), Origin::Typed);
    assert!(app.search_field.is_none(), "<CR> closes the search prompt");
    assert_eq!(app.active_editor().cursor(), (0, 4));
}

/// A `Script` or `Internal` origin cannot open the search prompt: it reports
/// the refusal and leaves the search state unchanged.
#[test]
fn script_and_internal_origins_cannot_open_the_search_prompt() {
    for origin in [Origin::Script, Origin::Internal] {
        let mut app = App::new(None, false, None, None).unwrap();
        seed_buffer(&mut app, "foo bar");

        let outcome = app.run_action(AppAction::OpenSearchPrompt(SearchDir::Forward), 1, origin);

        assert_eq!(
            outcome.error_text(),
            Some(SEARCH_REFUSED),
            "{origin:?} must report the prompt refusal"
        );
        assert!(
            app.search_field.is_none(),
            "{origin:?} must not open the search prompt"
        );
        assert!(
            app.active_editor().last_search().is_none(),
            "{origin:?} must leave the last search pattern unchanged"
        );
    }
}
