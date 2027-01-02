//! Input in Insert mode, typed or pasted.

use hjkl_engine::VimMode;
use hjkl_vim::VimEditorExt;
use ttyr::event::KeyEvent;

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
        use ttyr::event::{
            KeyCode,
            KeyModifiers,
        };

        // Macro recording for keys that reach this dispatcher happens upstream
        // in `handle_keypress`'s Insert-mode block (the single hook there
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
        // `handle_keypress`), so `@q` replay reproduces the paste instead of
        // silently dropping it. `Input` has no dedicated paste variant, so
        // record the equivalent sequence of per-char keystrokes a real
        // keyboard paste would have produced (`\n` as `Enter`).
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
}
