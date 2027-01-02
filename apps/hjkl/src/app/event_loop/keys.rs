//! Key handling: from terminal events to the engine's input and operators.

use hjkl_engine::VimMode;
use hjkl_vim::VimEditorExt;
use ttyr::event::{
    KeyCode,
    KeyEvent,
    KeyEventKind,
};

use crate::app::App;

/// Outcome returned by [`App::handle_keypress`].
pub enum KeyOutcome {
    /// Continue the event loop (equivalent to `continue`).
    Continue,
    /// Break out of the event loop (equivalent to `break`).
    Break,
    /// Key was not consumed by any overlay/prefix handler; fall through to
    /// the engine (Insert or Normal/Visual via hjkl_vim_tui::handle_key).
    FallThrough,
}

/// The key as the app reads it, from a key as the terminal sent it.
///
/// Under kitty's `DISAMBIGUATE_ESCAPE_CODES`, Ctrl+[ ≠ Esc, Ctrl+I ≠ Tab and
/// Ctrl+M ≠ Enter at the terminal level; they are mapped back to the legacy
/// aliases vim expects. A character key becomes the character it typed, with
/// Shift dropped where that character carries it: Shift+a is `A` whether the
/// terminal sent `A` (legacy), `a` + Shift (kitty) or both, so the app's
/// `KeyCode::Char('A')` matches read one key.
fn typed_key(key: KeyEvent) -> KeyEvent {
    let key = key.normalize_legacy();
    match (key.key, key.logical_char()) {
        (KeyCode::Char(_), Some(c)) => KeyEvent::new(KeyCode::Char(c), key.logical_modifiers())
            .with_kind(key.kind)
            .with_state(key.state),
        _ => key,
    }
}

/// Map a [`hjkl_vim::OperatorKind`] (reducer-side) to a
/// [`hjkl_engine::Operator`] (engine-side). All nine reducer-side operators
/// have a corresponding engine variant.
pub fn op_kind_to_operator(k: hjkl_vim::OperatorKind) -> hjkl_engine::Operator {
    match k {
        hjkl_vim::OperatorKind::Delete => hjkl_engine::Operator::Delete,
        hjkl_vim::OperatorKind::Yank => hjkl_engine::Operator::Yank,
        hjkl_vim::OperatorKind::Change => hjkl_engine::Operator::Change,
        hjkl_vim::OperatorKind::Indent => hjkl_engine::Operator::Indent,
        hjkl_vim::OperatorKind::Outdent => hjkl_engine::Operator::Outdent,
        hjkl_vim::OperatorKind::Uppercase => hjkl_engine::Operator::Uppercase,
        hjkl_vim::OperatorKind::Lowercase => hjkl_engine::Operator::Lowercase,
        hjkl_vim::OperatorKind::ToggleCase => hjkl_engine::Operator::ToggleCase,
        hjkl_vim::OperatorKind::Reflow => hjkl_engine::Operator::Reflow,
        hjkl_vim::OperatorKind::ReflowKeepCursor => hjkl_engine::Operator::ReflowKeepCursor,
        hjkl_vim::OperatorKind::AutoIndent => hjkl_engine::Operator::AutoIndent,
        hjkl_vim::OperatorKind::Filter => hjkl_engine::Operator::Filter,
        hjkl_vim::OperatorKind::Comment => hjkl_engine::Operator::Comment,
    }
}

impl App {
    /// Dispatch a key that fell through [`App::handle_keypress`] (i.e. wasn't
    /// consumed by any overlay/prefix handler) to the engine — Insert-mode
    /// primitives via [`App::dispatch_insert_key`], or the Normal/Visual FSM
    /// via `hjkl_vim_tui::handle_key` — settle it, and arm the scroll
    /// animation hint.
    ///
    /// Settle runs deferred: a keystroke arm never pays the tree-sitter
    /// viewport query inline — the event loop flushes `pending_recompute`
    /// once per drawn frame. See [`App::settle_deferred`].
    pub(crate) fn dispatch_fallthrough_key(&mut self, key: KeyEvent) {
        self.scroll_anim = None; // any new key cancels a running animation
        let prev_top = self.window_scroll(self.focused_window()).0;
        let mode_was_insert = self.active_editor().vim_mode() == VimMode::Insert;
        if mode_was_insert {
            self.dispatch_insert_key(key);
            self.active_editor_mut().emit_cursor_shape_if_changed();
        } else {
            hjkl_vim_tui::handle_key(self.active_editor_mut(), &key);
        }

        self.settle_deferred();
        {
            let hint = self.active_editor_mut().take_scroll_anim_hint();
            if hint {
                let ms = self.active_editor().settings().scroll_duration_ms;
                let win = self.focused_window();
                let new_top = self.window_scroll(win).0;
                if ms > 0 && new_top != prev_top {
                    self.scroll_anim = Some(crate::app::ScrollAnim {
                        win_id: win,
                        start_top: prev_top,
                        target_top: new_top,
                        started_at: std::time::Instant::now(),
                        duration: std::time::Duration::from_millis(ms as u64),
                    });
                }
            }
        }
    }

    /// Whether a prompt that takes typed keys is open: the `:` command line,
    /// the `!` filter command or the `/` / `?` search.
    pub(crate) fn prompt_is_open(&self) -> bool {
        self.command_field.is_some() || self.filter_field.is_some() || self.search_field.is_some()
    }

    /// Hand `key` to the open prompt (see [`Self::prompt_is_open`]).
    pub(crate) fn feed_open_prompt(&mut self, key: KeyEvent) {
        if self.command_field.is_some() {
            self.handle_command_field_key(key);
        } else if self.filter_field.is_some() {
            self.handle_filter_field_key(key);
        } else if self.search_field.is_some() {
            self.handle_search_field_key(key);
        }
    }

    /// Handle one raw terminal key event, as read by both key arms of the
    /// event loop: drop key releases, normalize kitty-disambiguated keys, route
    /// through [`Self::handle_keypress`], and dispatch to the engine on
    /// fall-through.
    ///
    /// Releases must be dropped here, before anything acts on the key: the
    /// Windows console reports a `Release` for every key-up (its key records
    /// carry one for every key), so without this filter every keystroke
    /// on Windows is handled twice — `:qa` types `::qqaa`. `Repeat` is kept:
    /// it is a held key and must keep acting.
    ///
    /// Returns [`KeyOutcome::FallThrough`] when the key reached the engine
    /// dispatch; only [`KeyOutcome::Break`] needs handling by the caller.
    pub(crate) fn handle_key_event(&mut self, key: KeyEvent) -> KeyOutcome {
        if key.kind == KeyEventKind::Release {
            return KeyOutcome::Continue;
        }
        let key = typed_key(key);
        let outcome = self.handle_keypress(key.clone());
        if let KeyOutcome::FallThrough = outcome {
            self.dispatch_fallthrough_key(key);
        }
        outcome
    }
}
