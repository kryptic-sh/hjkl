//! The `!` filter prompt.

use hjkl_engine::{
    Input as EngineInput,
    Key as EngineKey,
};

use crate::app::{
    App,
    Origin,
};

impl App {
    /// Open the `!` filter prompt for the row range `(top, bot)` (inclusive)
    /// on behalf of `origin`. The user types a shell command; on Enter the
    /// range is piped through it.
    ///
    /// A key-driven prompt: the keys that answer it come from `origin`, so an
    /// origin whose keys cannot follow ([`Origin::drives_key_prompts`])
    /// reports the prompt refusal and nothing changes. Returns whether the
    /// prompt opened.
    pub(crate) fn open_filter_prompt(&mut self, top: usize, bot: usize, origin: Origin) -> bool {
        if !origin.drives_key_prompts() {
            self.bus.error(crate::app::ex_dispatch::ex_error_text(
                crate::app::ex_dispatch::FILTER_NEEDS_PROMPT,
            ));
            return false;
        }
        let mut field = hjkl_form::TextFieldEditor::new(true);
        field.enter_insert_at_end();
        self.filter_field = Some(field);
        self.filter_pending_range = Some((top, bot));
        true
    }

    /// Handle a key event while the `!` filter prompt is active.
    pub(crate) fn handle_filter_field_key(&mut self, key: ttyr::event::KeyEvent) {
        let input: EngineInput = hjkl_engine_tui::ttyr_to_input(&key);
        let Some(field) = self.filter_field.as_mut() else {
            return;
        };

        if input.key == EngineKey::Enter {
            let command = field.text();
            let range = self.filter_pending_range.take();
            self.filter_field = None;
            if let Some((top, bot)) = range {
                let result = self
                    .active_editor_mut()
                    .filter_range(top, bot, command.trim(), None);
                match result {
                    Ok(()) => {
                        self.sync_after_engine_mutation();
                    }
                    Err(msg) => {
                        self.bus.error(format!("filter: {msg}"));
                    }
                }
            }
            return;
        }

        if input.key == EngineKey::Esc {
            if field.text().is_empty() {
                self.filter_field = None;
                self.filter_pending_range = None;
            } else if field.coarse_mode() == hjkl_form::CoarseMode::Insert {
                field.enter_normal();
            } else {
                self.filter_field = None;
                self.filter_pending_range = None;
            }
            return;
        }

        // Backspace on an empty prompt dismisses it.
        if input.key == EngineKey::Backspace && field.text().is_empty() {
            self.filter_field = None;
            self.filter_pending_range = None;
            return;
        }

        field.handle_input(input);
    }
}
