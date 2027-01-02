//! The key route: one path for a key into the app and the editor.
//!
//! Owns [`App::feed_key`] (the one route every origin feeds), the typed-key
//! [`App::handle_keypress`] wrapper, [`App::feed_rpc_keys`] (RPC key notation
//! fed through the route as [`Origin::Rpc`]) and macro replay
//! ([`Origin::Macro`]). A key is offered to its owners in turn; the prompt and
//! overlay steps are here.

use hjkl_engine::VimMode;
use hjkl_vim::VimEditorExt;
use ttyr::event::{
    KeyCode,
    KeyEvent,
    KeyModifiers,
};

use super::App;
use super::Origin;
use super::event_loop::KeyOutcome;
use super::keymap_build::engine_input_to_key_event;

impl App {
    /// Append `key` to the macro being recorded, for keys a prompt or the
    /// Insert completion step consumes before the engine's own recorder sees
    /// them. Played-back keys are not recorded again.
    pub(super) fn record_prompt_key(&mut self, key: KeyEvent) {
        if self.active_editor().is_recording_macro() && !self.active_editor().is_replaying_macro() {
            let input = hjkl_engine_tui::ttyr_to_input(&key);
            if input.key != hjkl_engine::Key::Null {
                self.active_editor_mut().record_input(input);
            }
        }
    }

    /// Feed one key through the app key route on behalf of `origin`.
    ///
    /// This is the one way a key reaches the app and the editor: typed keys
    /// ([`Origin::Typed`]), mapping replay ([`Origin::Mapping`]), macro replay
    /// ([`Origin::Macro`]) and RPC input ([`Origin::Rpc`]) all come through
    /// here.
    ///
    /// Every origin answers a prompt that is open — the `:` / `!` / `/` / `?`
    /// fields, the `:s///c` confirm, the crash-recovery and disk-change
    /// prompts and the explorer git-discard confirm — because a key that
    /// cannot answer a prompt would leave it stuck. Only a typed key also
    /// enters the typed-only UI paths: Ctrl-C quit and prompt cancel, the hop,
    /// info-popup, context-menu, picker and command-line-window overlays, the
    /// explorer's position-dependent intercepts, Insert-mode completion,
    /// count-prefix buffering, which-key navigation and the macro recorder
    /// hooks. Any other origin
    /// goes from the prompts straight to the chord route (keymap trie, app
    /// actions and engine fall-through), so a mapping, macro or RPC key can
    /// open the command line, search, move, edit or insert, but cannot quit
    /// via Ctrl-C or dismiss an overlay.
    pub(crate) fn feed_key(&mut self, key: KeyEvent, origin: Origin) -> KeyOutcome {
        let typed = matches!(origin, Origin::Typed);
        let prev_origin = std::mem::replace(&mut self.key_route_origin, origin);
        let prev_in_feed = std::mem::replace(&mut self.in_key_feed, true);
        let outcome = self.feed_key_inner(key, origin, typed);
        self.in_key_feed = prev_in_feed;
        self.key_route_origin = prev_origin;
        outcome
    }

    /// Handle a typed key event. Returns a [`KeyOutcome`] that tells `run()`
    /// whether to `continue`, `break`, or fall through to the engine dispatch.
    ///
    /// Overlay handling, Normal-mode pre-routing (count prefix, Esc, which-key
    /// Backspace) and keymap chord routing are all steps of [`App::feed_key`].
    pub(crate) fn handle_keypress(&mut self, key: KeyEvent) -> KeyOutcome {
        self.feed_key(key, Origin::Typed)
    }

    /// Feed a key-notation string from an RPC client through the one key
    /// route as [`Origin::Rpc`].
    ///
    /// `nvim_input`, `nvim_feedkeys` and `hjkl_input` all call this: every
    /// decoded key takes [`App::feed_key`], so mappings expand, `:` opens the
    /// command line and runs its line, and a command run directly as
    /// [`Origin::Rpc`] that needs a prompt is refused (the `Rpc` origin cannot
    /// prompt; a mapping's rhs runs as [`Origin::Mapping`] and can). A key the
    /// route does not consume falls through to [`App::dispatch_fallthrough_key`].
    /// The loop stops once a key asked the app to exit. Returns `keys.len()`,
    /// the byte count `nvim_input` reports as accepted.
    pub(crate) fn feed_rpc_keys(&mut self, keys: &str) -> usize {
        for input in hjkl_engine::decode_macro(keys) {
            if self.exit_requested {
                break;
            }
            // `decode_macro` yields only `Char` and known tags (never `Null`),
            // but a raw CR or LF byte must become Enter, the key a terminal
            // reports (nvim treats `\n` as `\r`), for the route and an open
            // prompt to commit on it.
            let input = if matches!(input.key, hjkl_engine::Key::Char('\r' | '\n')) {
                hjkl_engine::Input {
                    key: hjkl_engine::Key::Enter,
                    ..input
                }
            } else {
                input
            };
            let key = engine_input_to_key_event(input);
            if let KeyOutcome::FallThrough = self.feed_key(key.clone(), Origin::Rpc) {
                self.dispatch_fallthrough_key(key);
            }
        }
        keys.len()
    }

    /// The body of [`App::feed_key`]: `typed` is `origin == Origin::Typed`.
    fn feed_key_inner(&mut self, key: KeyEvent, origin: Origin, typed: bool) -> KeyOutcome {
        if typed {
            if let Some(outcome) = self.ctrl_c_key(&key) {
                return outcome;
            }

            if let Some(outcome) = self.hop_key(&key) {
                return outcome;
            }

            // ── BLAME mode ────────────────────────────────────────────
            // BLAME is now an FSM-owned read-only view (`Editor::view_mode`). The
            // engine handles every transition out of it natively: `Esc` (hjkl-vim
            // normal dispatch), mode-entering keys (i/v/… via the mode funnels),
            // and mouse-drag-into-Visual (the visual bridge) all auto-exit BLAME.
            // No host-side key interception or per-tick invariant is needed.

            if let Some(outcome) = self.dismiss_popups() {
                return outcome;
            }
        }

        if let Some(outcome) = self.buffer_question_key(&key, typed) {
            return outcome;
        }

        if typed && let Some(outcome) = self.mouse_popup_key(&key) {
            return outcome;
        }

        if let Some(outcome) = self.prompt_key(&key, typed) {
            return outcome;
        }

        if !typed {
            return self.untyped_key(key, origin);
        }

        if let Some(outcome) = self.picker_key(&key) {
            return outcome;
        }

        // The two `<CR>` intercepts below come after every overlay and prompt
        // that takes keys, which is where their `<CR>` belongs while open.

        if let Some(outcome) = self.window_enter_key(&key) {
            return outcome;
        }

        if let Some(outcome) = self.explorer_buf_key(&key) {
            return outcome;
        }

        if let Some(outcome) = self.visual_colon_key(&key) {
            return outcome;
        }

        if let Some(outcome) = self.pre_route_key(&key) {
            return outcome;
        }

        if let Some(outcome) = self.route_tracked_chord(&key) {
            return outcome;
        }

        if let Some(outcome) = self.insert_completion_key(&key) {
            return outcome;
        }

        KeyOutcome::FallThrough
    }

    /// `<C-c>`: cancel a prompt, close the command-line window or quit.
    fn ctrl_c_key(&mut self, key: &KeyEvent) -> Option<KeyOutcome> {
        if key.key == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            if self.command_field.is_some() {
                self.command_field = None;
                self.command_prompt_origin = Origin::Typed;
                self.completion = None;
                self.command_completion_range = None;
                self.restore_previewed_theme();
                return Some(KeyOutcome::Continue);
            }
            if self.search_field.is_some() {
                self.cancel_search_prompt();
                return Some(KeyOutcome::Continue);
            }
            // <C-c> in the cmdline window closes it.
            if self.is_cmdline_win_focused() {
                self.close_cmdline_window();
                return Some(KeyOutcome::Continue);
            }
            // Bare <C-c> exits like `:qa` — reuse its all-slots dirty check
            // (skips explorer scratch buffers, same as `:qa`) instead of
            // exiting unconditionally, so an accidental Ctrl-C never drops
            // unsaved work.
            // `quit_all(false)` shows the same E37 message `:qa` does and
            // leaves `exit_requested` false when any buffer is dirty;
            // `:qa!` / `:wqa` remain available to force the exit.
            self.quit_all(false);
            if self.exit_requested {
                return Some(KeyOutcome::Break);
            }
            return Some(KeyOutcome::Continue);
        }

        None
    }

    fn hop_key(&mut self, key: &KeyEvent) -> Option<KeyOutcome> {
        // ── Hop / easymotion overlay (#197) ──────────────────────
        // Must run BEFORE all other overlay checks so hop owns every key
        // while active. Any non-char key cancels (Esc explicitly, others
        // via the None path in hop_handle_key).
        if self.hop.is_some() {
            match key.key {
                KeyCode::Esc => self.hop_handle_key(None, true),
                KeyCode::Char(c)
                    if key.modifiers == KeyModifiers::NONE
                        || key.modifiers == KeyModifiers::SHIFT =>
                {
                    self.hop_handle_key(Some(c), false)
                }
                _ => self.hop_handle_key(None, true),
            }
            return Some(KeyOutcome::Continue);
        }

        None
    }

    /// Any key drops the start screen and the which-key popup, and goes on; an
    /// info popup takes the key that closes it.
    fn dismiss_popups(&mut self) -> Option<KeyOutcome> {
        // Dismiss the start screen on any non-Ctrl-C keypress and
        // let the key fall through to normal handling so `:`,
        // `/`, `i`, etc. take effect on the same press.
        if self.start_screen.is_some() {
            self.start_screen = None;
        }

        // Any keypress clears the which-key popup immediately. The
        // prefix resolution branches later call note_prefix_set() again
        // when chaining into a sub-prefix, which re-arms the timer.
        self.which_key_active = false;

        // ── Info popup dismissal ──────────────────────────────────
        if self.info_popup.is_some() {
            self.info_popup = None;
            return Some(KeyOutcome::Continue);
        }

        None
    }

    /// The question a buffer is waiting on: crash recovery, a changed file or a
    /// `:s///c` match.
    fn buffer_question_key(&mut self, key: &KeyEvent, typed: bool) -> Option<KeyOutcome> {
        // ── Crash-recovery prompt (issue #185) ───────────────────
        // Intercept BEFORE normal engine routing so y/N/q reach the
        // recovery handler.
        if self.pending_recovery.is_some() {
            self.handle_recovery_key(key.clone());
            return Some(KeyOutcome::Continue);
        }

        // ── Dirty-buffer disk-change prompt (issue #241) ──────────
        // Intercept BEFORE engine routing so k/r/d reach the handler.
        if self.pending_disk_change.is_some() {
            self.handle_disk_change_key(key.clone());
            return Some(KeyOutcome::Continue);
        }

        // ── Confirm-substitute prompt (:s/pat/rep/c) ──────────────
        // Intercept BEFORE normal engine routing so y/n/a/q/l reach
        // the confirm handler rather than the vim FSM.
        if self.confirming_substitute.is_some() {
            if typed {
                self.record_prompt_key(key.clone());
            }
            self.handle_confirm_substitute_key(key.clone());
            return Some(KeyOutcome::Continue);
        }

        None
    }

    /// Any key closes the hover popup, and goes on; the context menu takes its
    /// navigation keys.
    fn mouse_popup_key(&mut self, key: &KeyEvent) -> Option<KeyOutcome> {
        // ── Hover popup dismissal (Phase 5 mouse support) ─────────
        if self.hover_popup.is_some() {
            self.hover_popup = None;
            self.hover_timer = None;
            // fall through — key still takes effect
        }

        // ── Context menu keyboard navigation (Phase 2, Round A) ───
        if self.context_menu.is_some() {
            let consumed = self.handle_context_menu_key(key.clone());
            if consumed {
                return Some(KeyOutcome::Continue);
            }
            // Any non-nav key dismisses the menu and falls through.
            self.context_menu = None;
        }

        None
    }

    /// The git-discard confirm, or an open `:` / `!` / `/` / `?` prompt.
    fn prompt_key(&mut self, key: &KeyEvent, typed: bool) -> Option<KeyOutcome> {
        // ── Explorer git-discard confirm ──────────────────────────
        if self.explorer_git_discard_confirm.is_some() {
            self.handle_explorer_git_discard_confirm_key(key.clone());
            return Some(KeyOutcome::Continue);
        }

        // ── `:` / `!` / `/` `?` prompts ──────────────────────────
        // A macro holds what is typed into a prompt and its `<CR>`, as vim's
        // does, or `@q` replays only the key that opened it.
        if self.prompt_is_open() {
            if typed {
                self.record_prompt_key(key.clone());
            }
            self.feed_open_prompt(key.clone());
            if self.exit_requested {
                return Some(KeyOutcome::Break);
            }
            return Some(KeyOutcome::Continue);
        }

        None
    }

    /// The rest of the route for a mapping, macro or RPC key.
    fn untyped_key(&mut self, key: KeyEvent, origin: Origin) -> KeyOutcome {
        // Non-typed keys skipped the typed-only UI and overlay paths: they
        // answer an open prompt above and then take the chord route. A
        // visual-mode `:` still opens the command line with the range, as
        // it does for a typed key.
        if key.key == KeyCode::Char(':')
            && key.modifiers == KeyModifiers::NONE
            && matches!(
                self.active_editor().vim_mode(),
                VimMode::Visual | VimMode::VisualLine | VimMode::VisualBlock
            )
        {
            self.exit_visual_mode();
            self.open_command_prompt_with("'<,'>");
            return KeyOutcome::Continue;
        }
        if self.route_chord_key_from(key, origin) {
            if self.exit_requested {
                return KeyOutcome::Break;
            }
            return KeyOutcome::Continue;
        }
        KeyOutcome::FallThrough
    }

    /// The picker takes every key while it is open.
    fn picker_key(&mut self, key: &KeyEvent) -> Option<KeyOutcome> {
        // ── Picker overlay ────────────────────────────────────────
        if self.picker.is_some() {
            self.handle_picker_key(key.clone());
            if self.exit_requested {
                return Some(KeyOutcome::Break);
            }
            return Some(KeyOutcome::Continue);
        }

        None
    }

    /// `<CR>` in the quickfix dock or the command-line window.
    fn window_enter_key(&mut self, key: &KeyEvent) -> Option<KeyOutcome> {
        // ── Quickfix / location-list dock (#63 Phase B) ────────────
        // The dock is a real window/buffer now (replaces the old `:copen`/
        // `:lopen` Clear+List overlay that owned every key while up) — j/k,
        // /, ?, yy, 5G, etc. all reach the engine normally. The ONLY key
        // still intercepted here is `<CR>`: jump to the entry under the
        // dock's cursor. `q` intentionally does NOT close it (vim's real
        // quickfix window doesn't close on `q` either) — `:cclose`/`:lclose`/
        // `<C-w>c` do, via `dispatch_window_action`/`handle_qf_command`.
        if self.is_bottom_dock(self.focused_window())
            && self.active_editor().vim_mode() == VimMode::Normal
            && self.pending_state.is_none()
            && key.key == KeyCode::Enter
            && key.modifiers == KeyModifiers::NONE
        {
            self.qf_dock_jump_at_cursor();
            self.sync_after_engine_mutation();
            return Some(KeyOutcome::Continue);
        }

        // ── Cmdline window <CR> intercept (issue #37) ─────────────
        // Must run BEFORE normal-mode routing so `<Enter>` in the
        // cmdline window commits the line rather than opening a new line
        // below (o) or doing nothing in Normal mode.
        if self.is_cmdline_win_focused()
            && key.key == KeyCode::Enter
            && key.modifiers == KeyModifiers::NONE
        {
            self.commit_cmdline_window();
            if self.exit_requested {
                return Some(KeyOutcome::Break);
            }
            return Some(KeyOutcome::Continue);
        }

        None
    }

    fn visual_colon_key(&mut self, key: &KeyEvent) -> Option<KeyOutcome> {
        // ── Visual-mode `:` → command prompt prefilled with '<,'> ─
        // Must run BEFORE route_chord_key so a pending_state from a
        // prior chord (e.g. first `g` in Visual mode) does not eat
        // the `:` key. Visual `:` is not a chord continuation.
        if key.key == KeyCode::Char(':')
            && key.modifiers == KeyModifiers::NONE
            && matches!(
                self.active_editor().vim_mode(),
                VimMode::Visual | VimMode::VisualLine | VimMode::VisualBlock
            )
        {
            // Exit visual mode; the visual-exit hook sets the `<` / `>`
            // marks so :'<,'> resolves.
            self.exit_visual_mode();
            self.open_command_prompt_with("'<,'>");
            return Some(KeyOutcome::Continue);
        }

        None
    }
}
