//! The `:l*` location-list commands and `:LspDiagnostics`.

use super::super::*;
use super::app_with_file;

fn diag(row: usize, col: usize, message: &str) -> LspDiag {
    LspDiag {
        start_row: row,
        start_col: col,
        end_row: row,
        end_col: col + message.len(),
        severity: DiagSeverity::Error,
        message: message.to_string(),
        source: None,
        code: None,
        range: lsp_types::Range::default(),
    }
}

/// Open a six-line file, set `errorformat`, and fill the location list with
/// entries at 0-based rows 1 and 4 via `:lexpr` (which jumps to the first).
fn app_with_loclist() -> (App, tempfile::TempDir) {
    let (mut app, td) = app_with_file("line0\nline1\nline2\nline3\nline4\nline5\n");
    app.active_editor_mut().settings_mut().errorformat = "%l:%c:%m".to_string();
    app.dispatch_ex(r#"lexpr "2:1:first\n5:1:second""#);
    assert_eq!(
        app.loclist.len(),
        2,
        ":lexpr must populate the location list"
    );
    (app, td)
}

#[test]
fn lnext_and_lprev_walk_the_location_list_not_diagnostics() {
    let (mut app, _td) = app_with_loclist();
    app.active_mut().lsp_diags = vec![diag(2, 0, "a diagnostic")];
    assert_eq!(app.loclist.cursor(), 0);
    assert_eq!(app.active_editor().cursor().0, 1);

    app.dispatch_ex("lnext");
    assert_eq!(
        app.loclist.cursor(),
        1,
        ":lnext must advance the location list"
    );
    assert_eq!(
        app.active_editor().cursor().0,
        4,
        ":lnext must jump to the location-list entry, not the diagnostic"
    );

    app.dispatch_ex("lprev");
    assert_eq!(
        app.loclist.cursor(),
        0,
        ":lprev must rewind the location list"
    );
    assert_eq!(app.active_editor().cursor().0, 1);
}

#[test]
fn lfirst_and_llast_walk_the_location_list() {
    let (mut app, _td) = app_with_loclist();
    app.active_mut().lsp_diags = vec![diag(2, 0, "a diagnostic")];

    app.dispatch_ex("llast");
    assert_eq!(app.loclist.cursor(), 1, ":llast must select the last entry");
    assert_eq!(app.active_editor().cursor().0, 4);

    app.dispatch_ex("lfirst");
    assert_eq!(
        app.loclist.cursor(),
        0,
        ":lfirst must select the first entry"
    );
    assert_eq!(app.active_editor().cursor().0, 1);
}

#[test]
fn lopen_opens_the_location_list_dock() {
    let (mut app, _td) = app_with_loclist();
    app.active_mut().lsp_diags = vec![diag(2, 0, "a diagnostic")];

    app.dispatch_ex("lopen");
    assert!(
        app.loclist_open(),
        ":lopen must open the location-list dock"
    );
    assert!(!app.quickfix_open());
    assert!(
        app.picker.is_none(),
        ":lopen must not open the diagnostics picker"
    );
}

#[test]
fn lopen_on_an_empty_location_list_does_not_open_the_diagnostics_picker() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.active_mut().lsp_diags = vec![diag(0, 0, "a diagnostic")];

    app.dispatch_ex("lopen");
    assert!(!app.loclist_open());
    assert!(app.picker.is_none());
    let msg = app.bus.last_body_or_empty().to_string();
    assert!(
        msg.contains("location list is empty"),
        "expected the empty location-list message, got: {msg}"
    );
}

#[test]
fn ll_jumps_to_a_numbered_location_list_entry() {
    let (mut app, _td) = app_with_loclist();

    app.dispatch_ex("ll 2");
    assert_eq!(app.loclist.cursor(), 1);
    assert_eq!(app.active_editor().cursor().0, 4);

    app.dispatch_ex("ll 1");
    assert_eq!(app.loclist.cursor(), 0);
    assert_eq!(app.active_editor().cursor().0, 1);
}

#[test]
fn location_list_abbreviations_reach_the_location_list() {
    let (mut app, _td) = app_with_loclist();
    app.active_mut().lsp_diags = vec![diag(2, 0, "a diagnostic")];

    app.dispatch_ex("lne");
    assert_eq!(app.loclist.cursor(), 1, ":lne must advance the list");
    assert_eq!(app.active_editor().cursor().0, 4);

    app.dispatch_ex("lp");
    assert_eq!(app.loclist.cursor(), 0, ":lp must rewind the list");
    assert_eq!(app.active_editor().cursor().0, 1);

    app.dispatch_ex("lne");
    app.dispatch_ex("lrewind");
    assert_eq!(
        app.loclist.cursor(),
        0,
        ":lrewind must select the first entry"
    );
    assert_eq!(app.active_editor().cursor().0, 1);
}

#[test]
fn lwindow_and_lclose_handle_the_location_list_dock() {
    let (mut app, _td) = app_with_loclist();

    app.dispatch_ex("lwindow");
    assert!(app.loclist_open(), ":lwindow must open a non-empty list");
    app.dispatch_ex("lclose");
    assert!(!app.loclist_open(), ":lclose must close the dock");
}

#[test]
fn lgrep_without_a_pattern_reaches_the_location_list_handler() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("lgrep");
    let msg = app.bus.last_body_or_empty().to_string();
    assert!(
        msg.contains("E471"),
        "expected the hjkl-ex lgrep argument error, got: {msg}"
    );
}

#[test]
fn diagnostic_navigation_still_walks_diagnostics() {
    let (mut app, _td) = app_with_loclist();
    app.active_mut().lsp_diags = vec![diag(2, 0, "a diagnostic")];

    app.dispatch_action(crate::keymap_actions::AppAction::DiagNext, 1);
    assert_eq!(
        app.active_editor().cursor().0,
        2,
        "the diagnostics action must still jump to the diagnostic"
    );
    assert_eq!(
        app.loclist.cursor(),
        0,
        "the diagnostics action must not move the location list"
    );
}

#[test]
fn lsp_diagnostics_opens_the_diagnostics_picker() {
    for word in ["LspDiagnostics", "LspDiag", "LspD"] {
        let mut app = App::new(None, false, None, None).unwrap();
        app.active_mut().lsp_diags = vec![diag(0, 0, "a diagnostic")];

        app.dispatch_ex(word);
        assert!(
            app.picker.is_some(),
            "`:{}` must open the diagnostics picker",
            word
        );
    }
}
