//! Switching between the bundled colorschemes.

use super::App;

impl App {
    /// Apply a bundled colorscheme by name, swapping the WHOLE [`AppTheme`] —
    /// UI chrome (`self.theme.ui`) AND the syntax layer — then reinstalling the
    /// visible spans and recording the name for `:colorscheme?`. Returns `false`
    /// (leaving the current theme untouched) when `name` is not a registered
    /// scheme, so callers can emit `E185` / a startup warning.
    ///
    /// This is the single source of truth for a theme switch: startup (`build_app`),
    /// `:colorscheme <name>`, and `:set background=` all route through it, which
    /// is what fixes the historical bug where the chrome didn't follow the
    /// syntax when the scheme changed.
    pub(crate) fn apply_named_theme(&mut self, name: &str) -> bool {
        let Some(theme) = crate::theme::load_named(name) else {
            return false;
        };
        self.theme = theme;
        // `AppTheme::syntax` is `Arc<DotFallbackTheme>`; it unsize-coerces to the
        // `Arc<dyn Theme + Send + Sync>` the syntax layer stores.
        self.syntax.set_theme(self.theme.syntax.clone());
        self.recompute_and_install();
        self.colorscheme = name.to_string();
        true
    }

    /// Switch the active colorscheme (UI chrome + syntax) to a bundled scheme
    /// and record the name for `:colorscheme?`. Unknown names are ignored (the
    /// caller validated via [`crate::theme::load_named`] first). Shared by
    /// `:set background=` and `:colorscheme`.
    pub(crate) fn apply_colorscheme(&mut self, name: &str) {
        self.apply_named_theme(name);
    }
}
