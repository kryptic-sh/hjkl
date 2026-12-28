//! App-level `:colorscheme` and `'background'` tests.

use super::super::*;

// ── :colorscheme (#35) ───────────────────────────────────────────────────────

#[test]
fn colorscheme_switches_and_reports() {
    let mut app = App::new(None, false, None, None).unwrap();
    assert_eq!(app.colorscheme, "dark", "default colorscheme is dark");

    app.dispatch_ex("colorscheme light");
    assert_eq!(app.colorscheme, "light");
    assert!(
        app.bus.last_body_or_empty().contains("colorscheme light"),
        "switch must report the new scheme"
    );

    // Bare query reports current.
    app.dispatch_ex("colorscheme");
    assert!(app.bus.last_body_or_empty().contains("colorscheme light"));

    // `:colo` abbreviation switches back.
    app.dispatch_ex("colo dark");
    assert_eq!(app.colorscheme, "dark");

    // A bundled single-file theme switches and reports too (#303).
    app.dispatch_ex("colorscheme tokyonight");
    assert_eq!(app.colorscheme, "tokyonight");
    assert!(
        app.bus
            .last_body_or_empty()
            .contains("colorscheme tokyonight"),
        "switching to a bundled single-file theme must report it"
    );
}

/// #303: `:colorscheme <name>` must update the UI CHROME (`self.theme.ui`), not
/// just the syntax layer — the historical bug was that chrome stayed on the old
/// palette. Proven by the editor background changing to tokyonight's `bg`.
#[test]
fn colorscheme_updates_ui_chrome_not_just_syntax() {
    use ratatui::style::Color;
    let mut app = App::new(None, false, None, None).unwrap();
    // Default (dark) editor background = ui-dark.toml `#0b0d10`.
    assert_eq!(app.theme.ui.background, Color::Rgb(0x0b, 0x0d, 0x10));

    app.dispatch_ex("colorscheme tokyonight");
    assert_eq!(app.colorscheme, "tokyonight");
    // tokyonight Night bg = #1a1b26 — the UI theme now follows the scheme.
    assert_eq!(
        app.theme.ui.background,
        Color::Rgb(0x1a, 0x1b, 0x26),
        "UI chrome background must follow the colorscheme, not stay on the old palette"
    );
}

/// #303 Slice B: a second bundled single-file theme switches its chrome too —
/// proving the registry generalises past the first entry. `:colorscheme gruvbox`
/// flips the editor background to gruvbox dark-medium `bg` (#282828).
#[test]
fn colorscheme_gruvbox_switches_chrome() {
    use ratatui::style::Color;
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("colorscheme gruvbox");
    assert_eq!(app.colorscheme, "gruvbox");
    assert_eq!(
        app.theme.ui.background,
        Color::Rgb(0x28, 0x28, 0x28),
        "gruvbox bg #282828 must drive the UI chrome background"
    );
}

#[test]
fn colorscheme_unknown_errors_and_keeps_current() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("colorscheme solarized");
    assert_eq!(
        app.colorscheme, "dark",
        "unknown scheme must not change current"
    );
    assert!(
        app.bus.last_body_or_empty().contains("E185"),
        "unknown colorscheme must report E185"
    );
}

#[test]
fn set_background_tracks_colorscheme() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("set background=light");
    assert_eq!(
        app.colorscheme, "light",
        ":set background= must track colorscheme"
    );
}
