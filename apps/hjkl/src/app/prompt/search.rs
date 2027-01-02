//! Searching from `/` and `?`: the prompt, its preview, the commit.

use hjkl_engine::{
    Input as EngineInput,
    Key as EngineKey,
};
use hjkl_form::TextFieldEditor;
use hjkl_prompt::push_history;
use ttyr::event::{
    KeyCode,
    KeyModifiers,
};

use super::{
    CmdLineKind,
    step_history,
};
use crate::app::{
    App,
    SearchDir,
};

impl App {
    pub(crate) fn open_search_prompt(&mut self, dir: SearchDir) {
        let mut field = TextFieldEditor::new(true);
        field.enter_insert_at_end();
        self.search_field = Some(field);
        self.search_dir = dir;
        self.active_editor_mut().set_search_pattern(None);
    }

    /// Restore the search pattern from the last committed search, clearing it
    /// when there is none or it no longer compiles. Both [`Self::cancel_search_prompt`]
    /// and the `<C-f>` search-field branch cancel the live-preview side-effect
    /// this way.
    fn restore_last_search_pattern(&mut self) {
        let last = self.active_editor().last_search();
        match last {
            Some(p) if !p.is_empty() => {
                let compiled = self.compile_search_pattern(&p).ok();
                self.active_editor_mut().set_search_pattern(compiled);
            }
            _ => self.active_editor_mut().set_search_pattern(None),
        }
    }

    pub(crate) fn cancel_search_prompt(&mut self) {
        self.search_field = None;
        self.restore_last_search_pattern();
    }

    pub(crate) fn handle_search_field_key(&mut self, key: ttyr::event::KeyEvent) {
        let is_ctrl_p = key.key == KeyCode::Up
            || (key.key == KeyCode::Char('p') && key.modifiers.contains(KeyModifiers::CONTROL));
        let is_ctrl_n = key.key == KeyCode::Down
            || (key.key == KeyCode::Char('n') && key.modifiers.contains(KeyModifiers::CONTROL));

        if is_ctrl_p || is_ctrl_n {
            let history = if self.search_dir == SearchDir::Forward {
                self.search_history_forward.clone()
            } else {
                self.search_history_backward.clone()
            };
            let Some(field) = self.search_field.as_mut() else {
                return;
            };
            if step_history(
                &history,
                is_ctrl_p,
                &mut self.prompt_history_index,
                &mut self.prompt_user_input,
                field,
            ) {
                self.live_preview_search();
            }
            return;
        }

        // <C-f> mid-prompt: switch into the matching search cmdline window
        // (issue #132). Capture text + cursor col, close the search prompt
        // WITHOUT committing or updating the last-search pattern, then open
        // q/ or q? with the in-progress text as the trailing line.
        if key.key == KeyCode::Char('f') && key.modifiers.contains(KeyModifiers::CONTROL) {
            if let Some(field) = self.search_field.take() {
                let text = field.text();
                let (_, col) = field.cursor();
                self.prompt_history_index = None;
                self.prompt_user_input = None;
                // Restore the previous pattern (cancel live-preview side-effect).
                self.restore_last_search_pattern();
                let win_kind = match self.search_dir {
                    SearchDir::Forward => CmdLineKind::SearchForward,
                    SearchDir::Backward => CmdLineKind::SearchBackward,
                };
                let prefill = Some((text, col));
                // The search prompt keeps no origin of its own; the key that
                // switches into the window carries the origin whose keys
                // drive the window (a typed `<C-f>` stays typed, a mapping's
                // or macro's stays that origin).
                self.open_cmdline_window(win_kind, prefill, self.key_route_origin);
            }
            return;
        }

        let input: EngineInput = hjkl_engine_tui::ttyr_to_input(&key);
        let Some(field) = self.search_field.as_mut() else {
            return;
        };

        if input.key == EngineKey::Enter {
            let pattern = field.text();
            self.search_field = None;
            self.prompt_history_index = None;
            self.prompt_user_input = None;
            self.commit_search(&pattern);
            return;
        }

        if input.key == EngineKey::Esc {
            if field.text().is_empty() {
                self.prompt_history_index = None;
                self.prompt_user_input = None;
                self.cancel_search_prompt();
                return;
            }
            if field.coarse_mode() == hjkl_form::CoarseMode::Insert {
                field.enter_normal();
            } else {
                self.prompt_history_index = None;
                self.prompt_user_input = None;
                self.cancel_search_prompt();
            }
            return;
        }

        // Backspace on an empty prompt dismisses it.
        if input.key == EngineKey::Backspace && field.text().is_empty() {
            self.prompt_history_index = None;
            self.prompt_user_input = None;
            self.cancel_search_prompt();
            return;
        }

        // Any non-history key resets history navigation.
        if self.prompt_history_index.is_some() {
            self.prompt_history_index = None;
            self.prompt_user_input = None;
        }

        let dirty = field.handle_input(input);
        if dirty {
            self.live_preview_search();
        }
    }

    pub(crate) fn live_preview_search(&mut self) {
        // `:set noincsearch` — no preview while typing. The pattern is armed
        // only on submit (`commit_search`), which is vim's behaviour: the
        // buffer stays exactly as it was until Enter.
        if !self.active_editor().settings().incsearch {
            return;
        }
        let pattern = match self.search_field.as_ref() {
            Some(f) => f.text(),
            None => return,
        };
        if pattern.is_empty() {
            self.active_editor_mut().set_search_pattern(None);
            return;
        }
        let compiled = self.compile_search_pattern(&pattern).ok();
        self.active_editor_mut().set_search_pattern(compiled);
    }

    /// Compile a `/` or `?` pattern the way the engine's search commit does:
    /// translate vim regex magic (`\v`, `\V`, `\m`, `\M`, …), strip `\c`/`\C`
    /// case overrides and apply `ignorecase`/`smartcase` before building the
    /// regex (the compile half of `Editor::push_search_pattern`).
    fn compile_search_pattern(&self, pattern: &str) -> Result<regex::Regex, regex::Error> {
        use hjkl_engine::search::{
            CaseMode,
            resolve_case_mode,
        };
        let editor = self.active_editor();
        let base =
            CaseMode::from_options(editor.settings().ignore_case, editor.settings().smartcase);
        let last_sub = editor.last_substitute_replacement();
        let (stripped, mode) = resolve_case_mode(pattern, base, &last_sub);
        let src = if mode == CaseMode::Insensitive {
            format!("(?i){stripped}")
        } else {
            stripped
        };
        regex::Regex::new(&src)
    }

    pub(crate) fn commit_search(&mut self, pattern: &str) {
        let effective: Option<String> = if pattern.is_empty() {
            self.active_editor().last_search()
        } else {
            Some(pattern.to_owned())
        };
        let Some(p) = effective else {
            self.active_editor_mut().set_search_pattern(None);
            return;
        };
        let compiled = self.compile_search_pattern(&p);
        match compiled {
            Ok(re) => {
                self.active_editor_mut().set_search_pattern(Some(re));
                let forward = self.search_dir == SearchDir::Forward;
                // vim's `/` searches from after the cursor, like `n`: a
                // match under the cursor is not where it lands.
                if forward {
                    self.active_editor_mut().search_advance_forward(true);
                } else {
                    self.active_editor_mut().search_advance_backward(true);
                }
                self.active_editor_mut().ensure_cursor_in_scrolloff();
                self.sync_viewport_from_editor();
                self.active_editor_mut()
                    .set_last_search(Some(p.clone()), forward);
                if forward {
                    push_history(&mut self.search_history_forward, &p);
                } else {
                    push_history(&mut self.search_history_backward, &p);
                }
            }
            Err(e) => {
                self.active_editor_mut().set_search_pattern(None);
                self.bus.error(format!("E: bad search pattern: {e}"));
            }
        }
    }
}
