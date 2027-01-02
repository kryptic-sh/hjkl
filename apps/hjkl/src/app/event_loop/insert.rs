//! Input in Insert mode, typed or pasted.

use hjkl_engine::VimMode;
use hjkl_vim::VimEditorExt;
use ttyr::event::{
    KeyCode,
    KeyEvent,
    KeyModifiers,
};

use super::KeyOutcome;
use crate::app::App;

impl App {
    /// Insert-mode key dispatcher. Calls `Editor::insert_*` primitives
    /// directly, bypassing the engine FSM for Insert-mode keys.
    ///
    /// This is called from the main event loop whenever the editor is in
    /// `VimMode::Insert` and the key has not been consumed by an overlay
    /// (completion popup, etc.). Normal / Visual modes still route through
    /// `hjkl_vim_tui::handle_key`.
    ///
    /// ### `Ctrl-R {reg}` — register paste
    /// `insert_ctrl_r_arm()` sets an internal flag (`insert_pending_register`).
    /// The NEXT printable character names the register; we detect this via
    /// `editor.is_insert_register_pending()` and call
    /// `insert_paste_register(c)` instead of `insert_char(c)`.
    ///
    /// ### `Ctrl-O` — one-shot normal
    /// `insert_ctrl_o_arm()` flips `vim.mode` to Normal (and syncs
    /// `current_mode`). The NEXT key therefore reads `vim_mode() == Normal`
    /// and is dispatched as a Normal-mode key naturally — no extra flag needed
    /// here. After that single normal command the engine's end-of-step hook
    /// flips back to Insert.
    pub(crate) fn dispatch_insert_key(&mut self, key: KeyEvent) {
        use hjkl_engine::InsertDir;

        // Macro recording for keys that reach this dispatcher happens upstream
        // in `insert_completion_key` (the single hook there
        // covers consume-and-return Continue paths AND fall-through paths so
        // we don't double-record). Don't add a hook here.

        // `Ctrl-R` two-key sequence: the previous key armed the register
        // selector. The next printable char names the register to paste.
        // Any non-printable key cancels (mirrors vim behaviour).
        if self.active_editor().is_insert_register_pending() {
            // Clear the flag first (mirrors step_insert which clears before
            // calling insert_paste_register_bridge).
            self.active_editor_mut().clear_insert_register_pending();
            if let (KeyCode::Char(c), mods) = (key.key, key.modifiers)
                && !mods.contains(KeyModifiers::CONTROL)
            {
                self.active_editor_mut().insert_paste_register(c);
            }
            // Non-char key: flag already cleared; just drop the key.
            return;
        }

        match (key.key, key.modifiers) {
            // Printable characters (including shifted variants like 'A', '!', …).
            // Crossterm sets SHIFT for capital letters but the char `c` already
            // contains the upper-cased glyph, so we just forward `c` directly.
            (KeyCode::Char(c), mods)
                if mods == KeyModifiers::NONE || mods == KeyModifiers::SHIFT =>
            {
                self.active_editor_mut().insert_char(c);
            }

            // Navigation / editing keys
            (KeyCode::Backspace, _) => self.active_editor_mut().insert_backspace(),
            (KeyCode::Enter, _) => self.active_editor_mut().insert_newline(),
            (KeyCode::Tab, _) => self.active_editor_mut().insert_tab(),
            (KeyCode::Esc, _) => self.active_editor_mut().leave_insert_to_normal(),
            (KeyCode::Delete, _) => self.active_editor_mut().insert_delete(),
            (KeyCode::Home, _) => self.active_editor_mut().insert_home(),
            (KeyCode::End, _) => self.active_editor_mut().insert_end(),

            // Arrow keys
            (KeyCode::Left, _) => self.active_editor_mut().insert_arrow(InsertDir::Left),
            (KeyCode::Right, _) => self.active_editor_mut().insert_arrow(InsertDir::Right),
            (KeyCode::Up, _) => self.active_editor_mut().insert_arrow(InsertDir::Up),
            (KeyCode::Down, _) => self.active_editor_mut().insert_arrow(InsertDir::Down),

            // Page keys — need the current viewport height.
            (KeyCode::PageUp, _) => {
                let h = self.active_editor().viewport_height_value();
                self.active_editor_mut().insert_pageup(h);
            }
            (KeyCode::PageDown, _) => {
                let h = self.active_editor().viewport_height_value();
                self.active_editor_mut().insert_pagedown(h);
            }

            // Ctrl-prefixed insert shortcuts
            (KeyCode::Char('w'), KeyModifiers::CONTROL) => self.active_editor_mut().insert_ctrl_w(),
            (KeyCode::Char('u'), KeyModifiers::CONTROL) => self.active_editor_mut().insert_ctrl_u(),
            (KeyCode::Char('h'), KeyModifiers::CONTROL) => self.active_editor_mut().insert_ctrl_h(),
            // `Ctrl-O`: flip to one-shot Normal; the next key routes as Normal.
            (KeyCode::Char('o'), KeyModifiers::CONTROL) => {
                self.active_editor_mut().insert_ctrl_o_arm()
            }
            // `Ctrl-R`: arm register selector; next char calls insert_paste_register.
            (KeyCode::Char('r'), KeyModifiers::CONTROL) => {
                self.active_editor_mut().insert_ctrl_r_arm()
            }
            (KeyCode::Char('t'), KeyModifiers::CONTROL) => self.active_editor_mut().insert_ctrl_t(),
            (KeyCode::Char('d'), KeyModifiers::CONTROL) => self.active_editor_mut().insert_ctrl_d(),

            // Silently drop unrecognised keys (function keys, Alt combos, etc.).
            _ => {}
        }
    }

    /// Handle a terminal bracketed-paste (`Event::Paste`) — the whole pasted
    /// blob arrives as one atomic string with real newlines.
    ///
    /// Insert mode inserts the text verbatim at the cursor: `insert_str` splits
    /// embedded `\n` into lines and applies **no** autoindent, which is correct
    /// paste behaviour (no cascading-indent like `:set paste`). CRLF/CR are
    /// normalised to LF so Windows-clipboard line endings split lines too.
    ///
    /// In any non-Insert mode the paste is dropped: feeding pasted bytes to the
    /// Normal-mode FSM would interpret them as commands, which is worse than a
    /// no-op. (Pasting into the `:`/`/` command line is future work.)
    pub(crate) fn handle_paste(&mut self, text: String) {
        if text.is_empty() {
            return;
        }
        self.last_input_at = std::time::Instant::now();
        if self.active_editor().vim_mode() != VimMode::Insert {
            return;
        }
        let normalised = if text.contains('\r') {
            text.replace("\r\n", "\n").replace('\r', "\n")
        } else {
            text
        };
        // A paste while the completion popup is open otherwise inserts text
        // without ever updating/dismissing the popup: its prefix filtering
        // goes stale and it keeps floating over text the paste just changed.
        // Vim dismisses the popup on paste-like input (`<C-r>` register
        // paste, `<C-o>p`, etc.); mirror that — dismissing is simplest and
        // correct since a pasted blob rarely matches the in-flight prefix.
        if self.completion.is_some() {
            self.dismiss_completion();
        }
        // Record the paste into an active macro recording the same way
        // typed keys are recorded (see the Insert-mode recorder hook in
        // `insert_completion_key`), so `@q` replay reproduces the paste
        // instead of silently dropping it. `Input` has no dedicated paste
        // variant, so record the equivalent sequence of per-char keystrokes a
        // real keyboard paste would have produced (`\n` as `Enter`).
        if self.active_editor().is_recording_macro() && !self.active_editor().is_replaying_macro() {
            for ch in normalised.chars() {
                let key = if ch == '\n' {
                    hjkl_engine::Key::Enter
                } else {
                    hjkl_engine::Key::Char(ch)
                };
                self.active_editor_mut().record_input(hjkl_engine::Input {
                    key,
                    ctrl: false,
                    alt: false,
                    shift: false,
                });
            }
        }
        self.active_editor_mut().insert_str(&normalised);
        self.sync_after_engine_mutation();
        self.pending_recompute = true;
    }

    /// Insert mode's completion keys, ahead of the engine: `<C-x><C-o>`, the
    /// popup's keys and its triggers. It records every Insert-mode key for a
    /// macro, and inserts unmodified characters itself, popup or not. Outside
    /// Insert mode a popup left open is dismissed. `None` leaves the key to the
    /// engine.
    pub(in crate::app) fn insert_completion_key(&mut self, key: &KeyEvent) -> Option<KeyOutcome> {
        // ── Insert-mode completion key handling ──────────────────
        // This block intercepts specific keys in insert mode to
        // manage the completion popup, before forwarding to the engine.
        if self.active_editor().vim_mode() == VimMode::Insert {
            // Recorder hook for Insert-mode keys that this block consumes
            // (printable chars routed to insert_char, popup-open Backspace
            // routed to insert_backspace, etc). Those paths return
            // KeyOutcome::Continue without ever reaching dispatch_insert_key
            // or the engine FSM step wrapper, so the engine end_step
            // recorder doesn't fire. Skipped during replay so played-back
            // inputs don't append to the active recording. Keys that
            // fall through this block to dispatch_insert_key get their
            // recording from dispatch_insert_key's own hook.
            self.record_prompt_key(key.clone());

            // <C-x><C-o> manual omni-completion trigger.
            if key.modifiers.contains(KeyModifiers::CONTROL) && key.key == KeyCode::Char('x') {
                self.pending_ctrl_x = true;
                return Some(KeyOutcome::Continue);
            }
            if self.pending_ctrl_x {
                self.pending_ctrl_x = false;
                if key.modifiers.contains(KeyModifiers::CONTROL) && key.key == KeyCode::Char('o') {
                    self.lsp_request_completion();
                    return Some(KeyOutcome::Continue);
                }
                // Any other key: fall through normally (consume pending_ctrl_x).
            }

            // Keys that navigate/accept/dismiss the popup (popup must be open).
            if self.completion.is_some() {
                return self.completion_popup_key(key);
            } else {
                // Popup is closed. Handle <C-n>/<C-p> as manual trigger.
                if key.modifiers.contains(KeyModifiers::CONTROL)
                    && matches!(key.key, KeyCode::Char('n') | KeyCode::Char('p'))
                {
                    self.lsp_request_completion();
                    return Some(KeyOutcome::Continue);
                }
                // Auto-trigger on trigger chars.
                if key.modifiers == KeyModifiers::NONE
                    && let KeyCode::Char(c) = key.key
                {
                    // Phase 6.5: call insert primitive directly.
                    self.active_editor_mut().insert_char(c);
                    self.settle_deferred();
                    self.maybe_auto_trigger_completion(c);
                    return Some(KeyOutcome::Continue);
                }
            }
        } else {
            // Left insert mode — dismiss popup.
            if self.completion.is_some() {
                self.dismiss_completion();
            }
        }

        None
    }

    /// A key while the completion popup is open: navigate, accept, dismiss or
    /// narrow it. `None` leaves the key to the engine, the popup dismissed.
    fn completion_popup_key(&mut self, key: &KeyEvent) -> Option<KeyOutcome> {
        match key.key {
            // <C-n> / <C-p> navigate selection.
            KeyCode::Char('n') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                if let Some(ref mut p) = self.completion {
                    p.cycle_down();
                }
                return Some(KeyOutcome::Continue);
            }
            KeyCode::Char('p') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                if let Some(ref mut p) = self.completion {
                    p.cycle_up();
                }
                return Some(KeyOutcome::Continue);
            }
            // <Down> / <Up> navigate selection (mirrors <C-n>/<C-p>).
            KeyCode::Down => {
                if let Some(ref mut p) = self.completion {
                    p.cycle_down();
                }
                return Some(KeyOutcome::Continue);
            }
            KeyCode::Up => {
                if let Some(ref mut p) = self.completion {
                    p.cycle_up();
                }
                return Some(KeyOutcome::Continue);
            }
            // <Enter> accepts the selected item (only when popup is open).
            KeyCode::Enter => {
                self.accept_completion();
                self.sync_after_engine_mutation();
                return Some(KeyOutcome::Continue);
            }
            // <Tab> or <C-y> accept selected item.
            KeyCode::Tab => {
                self.accept_completion();
                self.sync_after_engine_mutation();
                return Some(KeyOutcome::Continue);
            }
            KeyCode::Char('y') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.accept_completion();
                self.sync_after_engine_mutation();
                return Some(KeyOutcome::Continue);
            }
            // <C-e> dismiss without accepting.
            KeyCode::Char('e') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.dismiss_completion();
                return Some(KeyOutcome::Continue);
            }
            // <Esc> dismisses popup and falls through to engine
            // which exits insert mode.
            KeyCode::Esc => {
                self.dismiss_completion();
                // fall through to engine
            }
            // Printable char or backspace: update prefix, maybe dismiss.
            KeyCode::Char(c) if key.modifiers == KeyModifiers::NONE => {
                self.type_into_completion(c);
                return Some(KeyOutcome::Continue);
            }
            KeyCode::Backspace if key.modifiers == KeyModifiers::NONE => {
                self.backspace_in_completion();
                return Some(KeyOutcome::Continue);
            }
            _ => {
                // Any other key dismisses the popup.
                self.dismiss_completion();
            }
        }
        None
    }

    /// Insert `c` with the popup open and narrow the popup to the new prefix.
    fn type_into_completion(&mut self, c: char) {
        // Phase 6.5: call insert primitive directly.
        self.active_editor_mut().insert_char(c);
        self.settle_deferred();

        // Update popup prefix.
        let anchor_col = self.completion.as_ref().map_or(0, |p| p.anchor_col);
        let cur_col = self.active_editor().buffer().cursor().col;
        let cur_row = self.active_editor().buffer().cursor().row;
        let anchor_row = self.completion.as_ref().map_or(cur_row, |p| p.anchor_row);
        if cur_row != anchor_row || cur_col < anchor_col {
            // Cursor moved out of anchor range — dismiss.
            self.dismiss_completion();
        } else {
            let new_prefix = {
                // `.line(cur_row)` is O(log N) on rope storage
                // and clones a single row, not the whole doc.
                let rope = self.active_editor().buffer().rope();
                let line = if cur_row < rope.len_lines() {
                    hjkl_buffer::rope_line_str(&rope, cur_row)
                } else {
                    String::new()
                };
                // `anchor_col`/`cur_col` are CHAR indices; map to
                // byte offsets so the slice never lands inside a
                // multibyte char (crash on pasted Unicode).
                let byte_of = |char_col: usize| -> usize {
                    line.char_indices()
                        .nth(char_col)
                        .map_or(line.len(), |(b, _)| b)
                };
                let a = byte_of(anchor_col);
                let c = byte_of(cur_col);
                line[a.min(c)..a.max(c)].to_string()
            };
            if let Some(ref mut popup) = self.completion {
                popup.set_prefix(&new_prefix);
                if popup.is_empty() {
                    self.completion = None;
                }
            }
        }
        // Auto-trigger on trigger chars when popup just closed.
        if self.completion.is_none() {
            self.maybe_auto_trigger_completion(c);
        }
    }

    /// Delete backwards with the popup open and refilter it by the shorter
    /// prefix.
    fn backspace_in_completion(&mut self) {
        // Phase 6.5: call insert primitive directly.
        self.active_editor_mut().insert_backspace();
        self.settle_deferred();

        let anchor_col = self.completion.as_ref().map_or(0, |p| p.anchor_col);
        let cur_col = self.active_editor().buffer().cursor().col;
        let cur_row = self.active_editor().buffer().cursor().row;
        let anchor_row = self.completion.as_ref().map_or(cur_row, |p| p.anchor_row);
        if cur_row != anchor_row || cur_col < anchor_col {
            self.dismiss_completion();
        } else {
            let new_prefix = {
                let rope = self.active_editor().buffer().rope();
                let line = if cur_row < rope.len_lines() {
                    hjkl_buffer::rope_line_str(&rope, cur_row)
                } else {
                    String::new()
                };
                // CHAR indices → byte offsets (multibyte-safe).
                let byte_of = |char_col: usize| -> usize {
                    line.char_indices()
                        .nth(char_col)
                        .map_or(line.len(), |(b, _)| b)
                };
                let a = byte_of(anchor_col);
                let c = byte_of(cur_col);
                line[a.min(c)..a.max(c)].to_string()
            };
            if let Some(ref mut popup) = self.completion {
                popup.set_prefix(&new_prefix);
                if popup.is_empty() {
                    self.completion = None;
                }
            }
        }
    }
}
