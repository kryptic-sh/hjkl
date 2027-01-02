//! The `:` command line's field, from opening it to running the line.

use hjkl_engine::{
    Input as EngineInput,
    Key as EngineKey,
};
use hjkl_form::TextFieldEditor;
use ttyr::event::{
    KeyCode,
    KeyModifiers,
};

use super::{
    CmdLineKind,
    field_caret_byte,
    set_field_text,
    step_history,
};
use crate::app::{
    App,
    Origin,
};

/// Walk backwards from `caret` to find the start of the token under the
/// caret. A token starts at the beginning of the string or after any
/// ASCII whitespace character.
fn find_token_start(line: &str, caret: usize) -> usize {
    let bytes = line.as_bytes();
    let mut i = caret;
    while i > 0 {
        let b = bytes[i - 1];
        if b.is_ascii_whitespace() {
            break;
        }
        i -= 1;
    }
    i
}

impl App {
    pub(crate) fn open_command_prompt(&mut self) {
        let mut field = TextFieldEditor::new(true);
        field.enter_insert_at_end();
        self.command_field = Some(field);
        self.command_prompt_origin = self.key_route_origin;
        self.refresh_command_completion();
    }

    /// Open the command prompt with `prefill` pre-typed and the cursor at end.
    /// Used by the visual-mode `:` interceptor to seed `'<,'>` so the user
    /// can append a range-aware command like `sort`.
    pub(crate) fn open_command_prompt_with(&mut self, prefill: &str) {
        let mut field = TextFieldEditor::new(true);
        field.enter_insert_at_end();
        for c in prefill.chars() {
            let input = EngineInput {
                key: EngineKey::Char(c),
                ctrl: false,
                alt: false,
                shift: false,
            };
            field.handle_input(input);
        }
        self.command_field = Some(field);
        self.command_prompt_origin = self.key_route_origin;
        self.refresh_command_completion();
    }

    pub(crate) fn handle_command_field_key(&mut self, key: ttyr::event::KeyEvent) {
        // ── Tab / S-Tab ──────────────────────────────────────────────────────
        if self.command_completion_key(&key) {
            return;
        }

        // ── Up / Down / C-p / C-n ───────────────────────────────────────────
        if self.command_up_down_key(&key) {
            return;
        }

        // ── <C-f> mid-prompt: switch into the ex cmdline window ──────────────
        if self.command_window_key(&key) {
            return;
        }

        // ── Esc: dismiss popup or close prompt ───────────────────────────────
        let input: EngineInput = hjkl_engine_tui::ttyr_to_input(&key);

        if input.key == EngineKey::Esc {
            self.escape_command_prompt();
            return;
        }

        // ── Enter ────────────────────────────────────────────────────────────
        if input.key == EngineKey::Enter {
            self.enter_command_line();
            return;
        }

        self.edit_command_field(input);
    }

    /// Tab and S-Tab. `false` leaves the key to the caller.
    fn command_completion_key(&mut self, key: &ttyr::event::KeyEvent) -> bool {
        if key.key == KeyCode::Tab && !key.modifiers.contains(KeyModifiers::CONTROL) {
            // Tab-time inline expansion (%, #, <cword>) takes priority.
            if self.expand_command_token() {
                return true;
            }
            if let Some(ref mut popup) = self.completion {
                popup.cycle_down();
                self.preview_selected_colorscheme();
                return true;
            }
            // No popup — refresh (may open one) then no-op.
            self.refresh_command_completion();
            return true;
        }
        if key.key == KeyCode::BackTab {
            if let Some(ref mut popup) = self.completion {
                popup.cycle_up();
                self.preview_selected_colorscheme();
                return true;
            }
            return true;
        }
        false
    }

    /// Expand the `%`, `#` or `<cword>` token at the caret in place, where
    /// dispatch would. `false` leaves the line as it is.
    fn expand_command_token(&mut self) -> bool {
        if self.command_field.is_some() {
            let field = self
                .command_field
                .as_ref()
                .expect("guarded by command_field.is_some() above");
            let line = field.text();
            // Expand at the REAL caret, not end-of-line — `cursor()`
            // reports the column in chars, and the token slice / splice
            // below index by bytes.
            let caret = field_caret_byte(field);
            let token_start = find_token_start(&line, caret);
            let token = &line[token_start..caret];
            // Only where dispatch would expand it: elsewhere a file name
            // would become part of the range or the command.
            if (token.starts_with('%')
                || token.starts_with('#')
                || token.starts_with("<cword>")
                || token.starts_with("<cWORD>")
                || token.starts_with("<cfile>"))
                && let Some((command, starts_argument)) =
                    crate::app::ex_dispatch::expanding_argument(&line[..token_start])
            {
                let ctx = crate::app::ex_dispatch::build_expand_context(self);
                // A name that does not fit the line stays as typed:
                // dispatch expands it after splitting.
                if let Some(mut expanded) = hjkl_ex::expand_filename(&ctx, token)
                    && hjkl_ex::fits_command_line(&expanded)
                {
                    if starts_argument {
                        expanded = hjkl_ex::expand_command_args(&ctx, command, token);
                    }
                    let new_text =
                        format!("{}{}{}", &line[..token_start], expanded, &line[caret..]);
                    let field = self
                        .command_field
                        .as_mut()
                        .expect("guarded by command_field.is_some() above");
                    set_field_text(field, &new_text);
                    self.refresh_command_completion();
                    return true;
                }
            }
        }
        false
    }

    /// Up, Down, `<C-p>` and `<C-n>`: move through the popup, or without one
    /// through the history. `false` leaves the key to the caller.
    fn command_up_down_key(&mut self, key: &ttyr::event::KeyEvent) -> bool {
        let is_ctrl_p = key.key == KeyCode::Up
            || (key.key == KeyCode::Char('p') && key.modifiers.contains(KeyModifiers::CONTROL));
        let is_ctrl_n = key.key == KeyCode::Down
            || (key.key == KeyCode::Char('n') && key.modifiers.contains(KeyModifiers::CONTROL));

        if is_ctrl_p || is_ctrl_n {
            // If popup is open, navigate it.
            if let Some(ref mut popup) = self.completion {
                if is_ctrl_p {
                    popup.cycle_up();
                } else {
                    popup.cycle_down();
                }
                // Moving through `:colorscheme` candidates applies the theme
                // so it can be judged on the real buffer, not by its name.
                self.preview_selected_colorscheme();
                return true;
            }
            // Otherwise, history navigation.
            let history = self.ex_history.clone();
            let Some(field) = self.command_field.as_mut() else {
                return true;
            };
            step_history(
                &history,
                is_ctrl_p,
                &mut self.prompt_history_index,
                &mut self.prompt_user_input,
                field,
            );
            return true;
        }
        false
    }

    /// `<C-f>`: move the line into the command-line window. `false` leaves the
    /// key to the caller.
    fn command_window_key(&mut self, key: &ttyr::event::KeyEvent) -> bool {
        if key.key == KeyCode::Char('f') && key.modifiers.contains(KeyModifiers::CONTROL) {
            if let Some(field) = self.command_field.take() {
                let text = field.text();
                let (_, col) = field.cursor();
                self.completion = None;
                self.command_completion_range = None;
                // The window runs the line as the prompt's origin, not as
                // whichever key pressed `<C-f>`.
                let origin = std::mem::replace(&mut self.command_prompt_origin, Origin::Typed);
                self.restore_previewed_theme();
                self.prompt_history_index = None;
                self.prompt_user_input = None;
                let prefill = Some((text, col));
                self.open_cmdline_window(CmdLineKind::Ex, prefill, origin);
            }
            return true;
        }
        false
    }

    /// Dismiss the popup, then step out of the prompt.
    fn escape_command_prompt(&mut self) {
        // Dismiss the popup if open, but DON'T stop here — Esc must also
        // propagate to the field's normal handling (leave insert mode /
        // close prompt). A single Esc both closes the popup and steps the
        // prompt's mode, matching the buffer/LSP popup behavior.
        self.completion = None;
        self.command_completion_range = None;
        let Some(field) = self.command_field.as_mut() else {
            return;
        };
        // Esc semantics:
        //   empty field   → close the prompt outright (a single Esc on a
        //                   bare `:` dismisses everything; no popup shows on
        //                   an empty command line, so there's nothing to
        //                   step through first).
        //   Insert + text → leave Insert (one Esc both dismisses the popup
        //                   AND steps out of Insert; matches the buffer/LSP
        //                   popup behavior).
        //   Normal + text → close the prompt.
        if field.text().is_empty() {
            self.command_field = None;
            self.command_prompt_origin = Origin::Typed;
            self.prompt_history_index = None;
            self.prompt_user_input = None;
            self.restore_previewed_theme();
        } else if field.coarse_mode() == hjkl_form::CoarseMode::Insert {
            field.enter_normal();
        } else {
            self.command_field = None;
            self.command_prompt_origin = Origin::Typed;
            self.prompt_history_index = None;
            self.prompt_user_input = None;
            self.restore_previewed_theme();
        }
    }

    /// Accept the popup's selection, or run the line.
    fn enter_command_line(&mut self) {
        // Computed before the mutable `command_field` borrow below so it can
        // immutably inspect the popup + field together. When the popup is open,
        // Enter accepts the selected item (then a second Enter runs) — UNLESS:
        //   - accepting would be a no-op because the line already equals the
        //     selected candidate (an exact match like `:wq`), OR
        //   - the popup is completing the COMMAND NAME, the typed line is
        //     itself a runnable command (by name or alias, e.g. `:w` →
        //     `write`), and the user hasn't navigated the popup,
        // in which case we execute directly instead of accepting `:wall`.
        // Argument completion never takes that second exit: its leading word
        // is runnable by construction (`:set …`, `:e …`), so applying it there
        // threw the selection away on every Enter.
        let user_navigated = self.completion.as_ref().is_some_and(|p| p.selected != 0);
        let enter_should_accept = self.completion.is_some()
            && self.command_accept_would_change_line()
            && (self.command_completion_is_arg()
                || user_navigated
                || !self.command_line_is_runnable());

        let Some(field) = self.command_field.as_mut() else {
            return;
        };

        if enter_should_accept {
            self.accept_command_completion();
            return;
        }
        let text = field.text();
        let origin = std::mem::replace(&mut self.command_prompt_origin, Origin::Typed);
        self.command_field = None;
        self.completion = None;
        self.command_completion_range = None;
        self.prompt_history_index = None;
        self.prompt_user_input = None;
        // Undo the preview BEFORE dispatching: the command about to run
        // decides the theme. `:colorscheme dracula` re-applies dracula a
        // line later; anything else gets the scheme the user came in with.
        self.restore_previewed_theme();
        self.dispatch_ex_from(text.trim(), origin);
    }

    /// A key the field edits with; Backspace on an empty line closes the prompt.
    fn edit_command_field(&mut self, input: EngineInput) {
        if self.command_field.is_none() {
            return;
        }

        // ── Backspace on an empty prompt dismisses it ────────────────────────
        if input.key == EngineKey::Backspace
            && self
                .command_field
                .as_ref()
                .is_some_and(|f| f.text().is_empty())
        {
            self.command_field = None;
            self.command_prompt_origin = Origin::Typed;
            self.completion = None;
            self.command_completion_range = None;
            self.prompt_history_index = None;
            self.prompt_user_input = None;
            self.restore_previewed_theme();
            return;
        }

        // ── Any other key resets history navigation ──────────────────────────
        if self.prompt_history_index.is_some() {
            self.prompt_history_index = None;
            self.prompt_user_input = None;
        }

        // Still Some here: every path above that clears the field returns. Match
        // the Esc/Enter guards and ignore the key rather than panic.
        let Some(field) = self.command_field.as_mut() else {
            return;
        };
        let text_changed = field.handle_input(input);
        // Recompute popup live when text actually changed.
        if text_changed {
            self.refresh_command_completion();
        }
    }
}
