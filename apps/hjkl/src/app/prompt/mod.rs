//! The `:`, `/`, `?` and `!` prompts: what they share.

mod cmdline_window;
mod command;
mod completion;
mod filter;
mod search;

pub use cmdline_window::{
    CmdLineKind,
    CmdLineWindow,
};

use hjkl_engine::CursorShape;
use hjkl_form::TextFieldEditor;
use hjkl_prompt::{
    history_next,
    history_prev,
};

use super::{
    App,
    Origin,
};

/// Replace the full text of a TextFieldEditor, leaving cursor at the end in
/// Insert mode.
pub fn set_field_text(field: &mut TextFieldEditor, text: &str) {
    field.set_text(text);
    field.enter_insert_at_end();
}

/// Byte offset of the field's cursor caret within its own text: `cursor()`
/// reports the column in chars, while callers index the text by bytes (safe
/// for ASCII command lines, UTF-8-correct via char_indices for non-ASCII).
fn field_caret_byte(field: &TextFieldEditor) -> usize {
    let line = field.text();
    let (_, col) = field.cursor();
    line.char_indices().nth(col).map_or(line.len(), |(b, _)| b)
}

/// Step a prompt history on Up/Down (C-p/C-n): save the current typed input
/// on the first nav, then apply the entry at the new index to `field`
/// (falling back to the saved input when the nav leaves the history).
/// Returns `true` when history existed and the field was updated.
fn step_history(
    history: &[String],
    is_prev: bool,
    prompt_history_index: &mut Option<usize>,
    prompt_user_input: &mut Option<String>,
    field: &mut TextFieldEditor,
) -> bool {
    if history.is_empty() {
        return false;
    }
    // Save current typed input on first history nav.
    if prompt_history_index.is_none() {
        *prompt_user_input = Some(field.text());
    }
    let len = history.len();
    let new_idx = if is_prev {
        history_prev(*prompt_history_index, len)
    } else {
        history_next(*prompt_history_index, len)
    };
    *prompt_history_index = new_idx;
    let text = match new_idx {
        Some(i) => history[i].clone(),
        None => prompt_user_input.clone().unwrap_or_default(),
    };
    set_field_text(field, &text);
    true
}

impl App {
    /// The origin that decides whether a key-driven prompt (the command line,
    /// search or filter) may open: inside [`App::feed_key`] the feed origin
    /// decides — a typed key's keymap action runs as [`Origin::Internal`], but
    /// the keys that answer the prompt are the typed key's (or the mapping's,
    /// macro's, RPC input's) — and outside a key feed the action's own
    /// `action_origin` decides.
    pub(crate) fn key_prompt_origin(&self, action_origin: Origin) -> Origin {
        if self.in_key_feed {
            self.key_route_origin
        } else {
            action_origin
        }
    }

    /// Dispatch a prompt-opening [`crate::keymap_actions::AppAction`] on
    /// behalf of `origin`.
    ///
    /// Handles variants:
    ///   - OpenCommandPrompt (`:` — open the ex command prompt)
    ///   - OpenSearchPrompt  (`/` / `?` — open incremental search)
    ///
    /// The search prompt is key-driven: its answers are the keys that follow
    /// the one that opened it, so an origin whose keys cannot follow
    /// ([`Origin::drives_key_prompts`]) reports a refusal and leaves the
    /// search state unchanged. The command line stamps its own origin and
    /// refuses `:s///c` by [`Origin::can_prompt`].
    pub(crate) fn dispatch_prompt_action(
        &mut self,
        action: crate::keymap_actions::AppAction,
        origin: Origin,
    ) {
        use crate::keymap_actions::AppAction;
        match action {
            AppAction::OpenCommandPrompt if self.pending_state.is_none() => {
                self.open_command_prompt();
            }
            AppAction::OpenCommandPrompt => {}
            AppAction::OpenSearchPrompt(dir) => {
                if self.key_prompt_origin(origin).drives_key_prompts() {
                    self.open_search_prompt(dir);
                } else {
                    self.bus.error(super::ex_dispatch::ex_error_text(
                        super::ex_dispatch::SEARCH_NEEDS_PROMPT,
                    ));
                }
            }
            _ => {}
        }
    }
}

/// Resolve the cursor shape for an active prompt field (`command_field` or
/// `search_field`). Insert mode → Bar; anything else → Block.
pub fn prompt_cursor_shape(field: &TextFieldEditor) -> CursorShape {
    match field.coarse_mode() {
        hjkl_form::CoarseMode::Insert => CursorShape::Bar,
        _ => CursorShape::Block,
    }
}
