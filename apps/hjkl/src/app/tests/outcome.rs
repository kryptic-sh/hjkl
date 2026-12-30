//! Command Outcome: what `dispatch_ex` reports and leaves behind.

use super::*;
use hjkl_holler::{
    HollerBus,
    Severity,
};

#[test]
fn dispatch_ex_reports_success_messages_without_error_or_exit() {
    let mut app = App::new(None, false, None, None).unwrap();

    let outcome = app.dispatch_ex("set number");
    assert!(!outcome.exit, "a plain :set must not ask to exit");
    assert!(!outcome.is_error(), "a plain :set must not error");
    assert_eq!(outcome.error, None);

    let outcome = app.dispatch_ex("debug on");
    assert_eq!(outcome.error, None);
    assert!(
        outcome
            .messages
            .iter()
            .any(|m| m.severity == Severity::Info && m.text == "debug mode on"),
        "the info message must be in the outcome, got: {:?}",
        outcome.messages
    );
    assert!(
        app.bus.history().any(|h| h.body == "debug mode on"),
        "the outcome must not remove messages from the bus"
    );
}

#[test]
fn dispatch_ex_reports_an_unknown_command_error() {
    let mut app = App::new(None, false, None, None).unwrap();

    let outcome = app.dispatch_ex("definitely_not_a_command");
    assert!(!outcome.exit);
    assert!(
        outcome.is_error(),
        "an unknown command must report an error"
    );
    let msg = outcome
        .error_text()
        .expect("unknown command must carry E492");
    assert!(msg.contains("E492"), "expected E492, got: {msg:?}");
    assert!(
        outcome
            .messages
            .iter()
            .any(|m| m.severity == Severity::Error && m.text.contains("E492")),
        "the error message must be among the outcome messages"
    );

    // A repeated identical error collapses in the bus history; the outcome
    // must still report it for the second command.
    let again = app.dispatch_ex("definitely_not_a_command");
    assert!(again.is_error(), "a duplicate error must still be reported");
    assert!(
        again.error_text().is_some_and(|m| m.contains("E492")),
        "the duplicate error must carry E492, got: {:?}",
        again.error
    );
}

#[test]
fn dispatch_ex_reports_exit_requested_by_the_command() {
    let mut app = App::new(None, false, None, None).unwrap();

    let outcome = app.dispatch_ex("q");
    assert!(outcome.exit, ":q must report exit");
    assert_eq!(outcome.error, None, "a clean :q must not report an error");
    assert!(app.exit_requested, "the sticky exit flag must remain set");

    // The flag is sticky: a later command did not itself request exit.
    let later = app.dispatch_ex("set number");
    assert!(!later.exit, "the exit flag is sticky, not this command's");
}

#[test]
fn dispatch_ex_settles_the_edit_it_made() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.lsp = Some(hjkl_lsp::LspManager::spawn(hjkl_lsp::LspConfig::default()));
    app.active_mut().filename = Some(tmp_path("hjkl_dispatch_outcome_settle.rs"));
    seed_buffer(&mut app, "alpha\nbeta");

    let outcome = app.dispatch_ex("s/alpha/omega/");
    assert_eq!(outcome.error, None, "the substitute must succeed");
    let dg = app.active_editor().buffer().dirty_gen();
    assert_eq!(
        app.slots[0].settled_gen, dg,
        "dispatch_ex must settle the edit the command made"
    );
    assert_eq!(
        app.active().last_lsp_dirty_gen,
        Some(dg),
        "dispatch_ex's settle must tell the language server"
    );

    if let Some(mgr) = app.lsp.take() {
        mgr.shutdown();
    }
}

#[test]
fn outcome_keeps_a_collapsed_duplicate_before_new_messages() {
    let mut bus = HollerBus::new();
    bus.error("E: disk full");
    let mark = BusMark::take(&bus);

    // The command re-pushes the same error (collapsing into the tail entry)
    // and then pushes an info message that becomes the new tail.
    bus.error("E: disk full");
    bus.info("still here");

    let outcome = Outcome::capture(&bus, mark, false);
    let texts: Vec<&str> = outcome.messages.iter().map(|m| m.text.as_str()).collect();
    assert_eq!(
        texts,
        ["E: disk full", "still here"],
        "the collapsed duplicate must be reported before the new message"
    );
    assert_eq!(
        outcome.error.as_deref(),
        Some("E: disk full"),
        "a collapsed error must still surface as the outcome error"
    );
}
