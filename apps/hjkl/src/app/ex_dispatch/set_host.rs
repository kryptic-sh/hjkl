//! The app's share of `:set`.

use hjkl_ex::ExEffect;

use super::super::App;

/// The TUI's [`crate::set_tokens::SetHost`]: `mouse` mutates terminal capture
/// and the per-mode flags, `explorer.open` applies and persists the dock
/// preference, and endofline tokens apply to the focused slot's
/// [`crate::save::EolState`].
///
/// This is the EXACT logic of the inline pre-pass `dispatch_ex` used to run
/// before the interception moved into [`crate::set_tokens`]; the shared fn
/// preserves the order (mouse/explorer in one token pass, endofline on the
/// remainder) so behavior is unchanged. `info` forwards endofline query
/// replies (`:set eol?`) to the notification bus, as the inline block did.
impl crate::set_tokens::SetHost for App {
    fn set_mouse(&mut self, token: &str) -> bool {
        match token {
            "mouse" => {
                self.set_mouse_capture(true);
                self.mouse_flags = crate::app::MouseFlags::all();
                true
            }
            "nomouse" => {
                self.set_mouse_capture(false);
                self.mouse_flags = crate::app::MouseFlags::none();
                true
            }
            "mouse!" => {
                let new_on = !self.mouse_enabled;
                self.set_mouse_capture(new_on);
                self.mouse_flags = if new_on {
                    crate::app::MouseFlags::all()
                } else {
                    crate::app::MouseFlags::none()
                };
                true
            }
            "mouse?" => {
                let flags_str = self.mouse_flags.as_flags_str();
                self.bus.info(if self.mouse_enabled {
                    format!("mouse={flags_str}")
                } else {
                    "nomouse".to_string()
                });
                true
            }
            other if other.starts_with("mouse=") => {
                let flags_str = &other["mouse=".len()..];
                let flags = crate::app::MouseFlags::from_flags(flags_str);
                let any_on =
                    flags.normal || flags.visual || flags.insert || flags.command || flags.help;
                self.mouse_flags = flags;
                self.set_mouse_capture(any_on);
                true
            }
            _ => false,
        }
    }

    fn set_explorer_open(&mut self, token: &str) -> bool {
        // A non-interactive App (headless, RPC) has no explorer window to open
        // or query: consume the token family as a no-op rather than building
        // a dock nobody can see.
        if self.non_interactive
            && (token == "explorer.open?" || token.starts_with("explorer.open="))
        {
            return true;
        }
        match token {
            // The left dock is host state (it lives outside every tab's
            // `LayoutTree`), so there is no engine `Settings` field for
            // hjkl-ex to apply this to. This is the ONLY writer of the key;
            // toggling the dock deliberately leaves it alone (see
            // `dock::App::set_explorer_open`).
            "explorer.open?" => {
                let open = self.config.explorer.open;
                self.bus.info(format!("explorer.open={open}"));
                true
            }
            other if other.starts_with("explorer.open=") => {
                match &other["explorer.open=".len()..] {
                    "true" => self.set_explorer_open(true),
                    "false" => self.set_explorer_open(false),
                    bad => {
                        self.error(format!(
                            "E474: Invalid argument: explorer.open={bad} \
                             (expected true or false)"
                        ));
                    }
                }
                true
            }
            _ => false,
        }
    }

    fn set_endofline<'a>(&mut self, tokens: Vec<&'a str>) -> (Vec<&'a str>, Vec<String>) {
        // `'endofline'` is buffer-local host state derived from the bytes on
        // disk (`BufferSlot::eol`), not an engine `Settings` field, so it is
        // applied to the focused slot's `EolState` here.
        let slot_idx = self.focused_slot_idx();
        let mut eol = self.slots[slot_idx].eol;
        let (rest, replies) = crate::save::take_endofline_tokens(tokens.into_iter(), &mut eol);
        self.slots[slot_idx].eol = eol;
        (rest, replies)
    }

    fn info(&mut self, msg: String) {
        self.bus.info(msg);
    }

    fn error(&mut self, msg: String) {
        self.bus.error(msg);
    }
}

impl App {
    /// True when a `:set` body names the `filetype` / `ft` option. The query
    /// form (`ft?`) is excluded — it reads the option, it does not set it.
    pub(super) fn set_body_names_filetype(body: &str) -> bool {
        body.split_whitespace().any(|tok| {
            let name = tok.split(['=', '+', '-']).next().unwrap_or(tok);
            matches!(name, "ft" | "filetype")
        })
    }

    /// Write every persistable option named in a `:set` line back to the
    /// user's config file.
    ///
    /// Values are read off the live settings rather than re-parsed from the
    /// tokens, so what lands in the file is what the editor actually ended up
    /// with — clamped, normalised, and with `formatoptions+=`/`-=` folded in.
    ///
    /// Buffer-local options (`filetype`, `readonly`, …) and query tokens
    /// (`name?`) resolve to no config key and are skipped silently: they are
    /// session-scoped by design, so there is nothing to write and nothing to
    /// warn about.
    ///
    /// A failure to write is reported once per `:set` line, not once per
    /// token — a read-only config file would otherwise emit a wall of
    /// identical warnings for `:set nu rnu cul`.
    pub(super) fn persist_set_options(&mut self, body: &str) {
        let Some(path) = self.config_path.clone() else {
            return;
        };
        let mut first_error: Option<String> = None;
        for token in body.split_whitespace() {
            let Some(name) = hjkl_app::config::setting_name_from_token(token) else {
                continue;
            };
            let settings = self.active_editor().settings().clone();
            if let Err(e) = hjkl_app::config::persist_option(&path, name, &settings)
                && first_error.is_none()
            {
                first_error = Some(e.to_string());
            }
        }
        if let Some(e) = first_error {
            self.bus.warn(format!("couldn't save :set to config: {e}"));
        }
    }

    /// Write a `:set` line that applied cleanly back to the config file, and
    /// re-attach the language when it set the filetype. `set_body` is the
    /// line past `set `, and `effect` is what `hjkl-ex` returned for it.
    pub(super) fn persist_applied_set(&mut self, set_body: Option<String>, effect: &ExEffect) {
        // A `:set` that applied cleanly is written back to the user's config
        // file, so the session and the file never disagree. Runs before
        // `handle_ex_effect` only because that consumes `effect`; the guard is
        // on `effect` either way — a rejected `:set` must not persist.
        // A live `:set filetype=…` is buffer-local state the engine applies
        // only to the focused window's editor; mirror it onto the slot
        // template and re-attach grammar + LSP — vim's FileType autocmd,
        // which the bare engine `:set` never fired.
        if let Some(body) = set_body
            && !matches!(effect, ExEffect::Error(_) | ExEffect::Unknown(_))
        {
            self.persist_set_options(&body);
            if Self::set_body_names_filetype(&body) {
                self.apply_live_filetype_set();
            }
        }
    }
}
