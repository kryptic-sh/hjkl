//! The key route: one path for a key into the app and the editor.
//!
//! Owns [`App::feed_key`] (the one route every origin feeds), the typed-key
//! [`App::handle_keypress`] wrapper, [`App::feed_rpc_keys`] (RPC key notation
//! fed through the route as [`Origin::Rpc`]) and macro replay
//! ([`Origin::Macro`]).

use hjkl_engine::VimMode;
use hjkl_keymap::Chord as KmChord;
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

/// Translate a ttyr `KeyEvent` to a `hjkl_keymap::KeyEvent`.
/// Returns `None` for release events or unsupported key codes.
fn to_km_event(key: KeyEvent) -> Option<hjkl_keymap::KeyEvent> {
    crate::keymap_translate::from_ttyr(&key)
}

impl App {
    /// Append `key` to the macro being recorded, for keys a prompt or the
    /// Insert-mode block consumes before the engine's own recorder sees them.
    /// Played-back keys are not recorded again.
    fn record_prompt_key(&mut self, key: KeyEvent) {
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
    /// All overlay handling, Normal-mode pre-routing (count prefix, Esc,
    /// which-key Backspace), and keymap chord routing live here.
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
            if key.key == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
                if self.command_field.is_some() {
                    self.command_field = None;
                    self.command_prompt_origin = Origin::Typed;
                    self.completion = None;
                    self.command_completion_range = None;
                    self.restore_previewed_theme();
                    return KeyOutcome::Continue;
                }
                if self.search_field.is_some() {
                    self.cancel_search_prompt();
                    return KeyOutcome::Continue;
                }
                // <C-c> in the cmdline window closes it.
                if self.is_cmdline_win_focused() {
                    self.close_cmdline_window();
                    return KeyOutcome::Continue;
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
                    return KeyOutcome::Break;
                }
                return KeyOutcome::Continue;
            }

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
                return KeyOutcome::Continue;
            }

            // ── BLAME mode ────────────────────────────────────────────
            // BLAME is now an FSM-owned read-only view (`Editor::view_mode`). The
            // engine handles every transition out of it natively: `Esc` (hjkl-vim
            // normal dispatch), mode-entering keys (i/v/… via the mode funnels),
            // and mouse-drag-into-Visual (the visual bridge) all auto-exit BLAME.
            // No host-side key interception or per-tick invariant is needed.

            // Dismiss the start screen on any non-Ctrl-C keypress and
            // let the key fall through to normal handling so `:`,
            // `/`, `i`, etc. take effect on the same press.
            if self.start_screen.is_some() {
                self.start_screen = None;
            }

            // Any keypress clears the which-key popup immediately. The
            // prefix resolution branches below call note_prefix_set() again
            // when chaining into a sub-prefix, which re-arms the timer.
            self.which_key_active = false;

            // ── Info popup dismissal ──────────────────────────────────
            if self.info_popup.is_some() {
                self.info_popup = None;
                return KeyOutcome::Continue;
            }
        }

        // ── Crash-recovery prompt (issue #185) ───────────────────
        // Intercept BEFORE normal engine routing so y/N/q reach the
        // recovery handler.
        if self.pending_recovery.is_some() {
            self.handle_recovery_key(key);
            return KeyOutcome::Continue;
        }

        // ── Dirty-buffer disk-change prompt (issue #241) ──────────
        // Intercept BEFORE engine routing so k/r/d reach the handler.
        if self.pending_disk_change.is_some() {
            self.handle_disk_change_key(key);
            return KeyOutcome::Continue;
        }

        // ── Confirm-substitute prompt (:s/pat/rep/c) ──────────────
        // Intercept BEFORE normal engine routing so y/n/a/q/l reach
        // the confirm handler rather than the vim FSM.
        if self.confirming_substitute.is_some() {
            if typed {
                self.record_prompt_key(key.clone());
            }
            self.handle_confirm_substitute_key(key);
            return KeyOutcome::Continue;
        }

        if typed {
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
                    return KeyOutcome::Continue;
                }
                // Any non-nav key dismisses the menu and falls through.
                self.context_menu = None;
            }
        }

        // ── Explorer git-discard confirm ──────────────────────────
        if self.explorer_git_discard_confirm.is_some() {
            self.handle_explorer_git_discard_confirm_key(key);
            return KeyOutcome::Continue;
        }

        // ── `:` / `!` / `/` `?` prompts ──────────────────────────
        // A macro holds what is typed into a prompt and its `<CR>`, as vim's
        // does, or `@q` replays only the key that opened it.
        if self.prompt_is_open() {
            if typed {
                self.record_prompt_key(key.clone());
            }
            self.feed_open_prompt(key);
            if self.exit_requested {
                return KeyOutcome::Break;
            }
            return KeyOutcome::Continue;
        }

        if !typed {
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
            return KeyOutcome::FallThrough;
        }

        // ── Picker overlay ────────────────────────────────────────
        if self.picker.is_some() {
            self.handle_picker_key(key);
            if self.exit_requested {
                return KeyOutcome::Break;
            }
            return KeyOutcome::Continue;
        }

        // The two `<CR>` intercepts below come after every overlay and prompt
        // that takes keys, which is where their `<CR>` belongs while open.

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
            return KeyOutcome::Continue;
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
                return KeyOutcome::Break;
            }
            return KeyOutcome::Continue;
        }

        // ── File-explorer buffer (#55) ────────────────────────────
        // Explorer keys are routed through `explorer_keymap` in
        // `route_chord_key_inner` (step 2b) so they surface in the which-key
        // popup. `u` (undo) and `<C-r>` (redo) are handled here because
        // they are position-dependent or state-dependent.
        if self.explorer_buf_focused()
            && self.active_editor().vim_mode() == VimMode::Normal
            && self.pending_state.is_none()
            && key.modifiers == KeyModifiers::NONE
        {
            // `u` — undo the last explorer fs transaction (journal-based,
            // not vim buffer undo; the buffer is set_content-reset after
            // each reconcile so vim undo is meaningless here).
            if let KeyCode::Char('u') = key.key {
                self.explorer_undo();
                return KeyOutcome::Continue;
            }
            // `o` on a DIRECTORY → create the new entry INSIDE the dir (child
            // indent, line below). `O` is left as the normal open-line-above,
            // which autoindents to the current line's depth = a sibling. On a
            // file, `o` also falls through to the normal open-line-below.
            if key.key == KeyCode::Char('o') && self.explorer_open_in_dir() {
                return KeyOutcome::Continue;
            }
            // `p` on a DIRECTORY → paste the cut/yanked entries INSIDE the dir
            // (re-indented as children), so `dd` a dir then `p` on another dir
            // MOVES it into that dir. On a file (or empty register) it falls
            // through to the normal sibling paste.
            if key.key == KeyCode::Char('p') && self.explorer_paste_in_dir() {
                return KeyOutcome::Continue;
            }
        }

        // <C-r> in the explorer while in Normal mode and no pending: redo.
        if self.explorer_buf_focused()
            && self.active_editor().vim_mode() == VimMode::Normal
            && self.pending_state.is_none()
            && key.key == KeyCode::Char('r')
            && key.modifiers.contains(KeyModifiers::CONTROL)
        {
            self.explorer_redo();
            return KeyOutcome::Continue;
        }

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
            return KeyOutcome::Continue;
        }

        // ── Normal-mode app-level pre-routing ────────────────────
        // These run BEFORE route_chord_key below. They may return Continue
        // (consuming the key) or fall through to route_chord_key.
        // Out of scope for route_chord_key: count-prefix, Esc, which-key BS.
        // Migrated to keymap (issue #120):
        //   Phase 2: Ctrl-^, K, `:`, `/`, `?`
        //   Phase 3: H/L buffer cycle (BufferCycleH/L),
        //            Ctrl-h/j/k/l window focus + tmux (TmuxNavigate)
        if self.active_editor().vim_mode() == VimMode::Normal {
            // ── App-level count prefix buffering ─────────────────
            // View digit keys so that count-aware chords (Ngt,
            // N<C-w>+) can consume the count. When the non-digit key
            // is not a chord-starter, replay digits to the engine.
            //
            // Chord-starters: any key that the app_keymap might
            // consume as the first key of a chord. We check
            // has_prefix heuristically by attempting a feed of the
            // raw key and rewinding if it returns Unbound immediately
            // without any buffered prefix — but that's complex.
            // Instead we keep the same explicit list as before:
            // digits are buffered and replayed if the next key doesn't
            // match a chord prefix.
            //
            // Skip count-prefix buffering entirely when a pending_state
            // chord is active (e.g. SelectRegister after `"a`). In that
            // case the next key is consumed by the reducer (not the count
            // accumulator), and flushing digits to the engine would corrupt
            // the engine's internal count state. route_chord_key below owns
            // the key in that situation.
            if self.pending_state.is_none() && key.modifiers == KeyModifiers::NONE {
                if let KeyCode::Char(d @ '0'..='9') = key.key {
                    // try_accumulate returns false for '0' with empty buffer
                    // (vim's LineStart quirk); in that case fall through to keymap.
                    if self.pending_count.try_accumulate(d) {
                        return KeyOutcome::Continue;
                    }
                    // '0' with empty pending_count → start-of-line; fall through.
                } else if !self.pending_count.is_empty() {
                    // Non-digit with buffered count.
                    // If it could start a chord, keep count alive.
                    // Otherwise replay digits now.
                    //
                    // Query the trie rather than a static char-set:
                    // ask whether this key is a root-level key in
                    // the Normal-mode bindings (i.e. a valid first
                    // key of any chord).  `children_all` with an
                    // empty prefix returns all root entries without
                    // mutating the pending-chord state.
                    use hjkl_vim::Mode;
                    let could_start_chord = !self.app_keymap.pending(Mode::Normal).is_empty()
                        || to_km_event(key.clone()).is_some_and(|km_ev| {
                            let root = self
                                .app_keymap
                                .children_all(Mode::Normal, &KmChord::from_events(vec![]));
                            root.iter().any(|(k, _)| *k == km_ev)
                        });
                    if !could_start_chord {
                        self.flush_pending_count_to_engine();
                    }
                }
            } else if self.pending_state.is_none() {
                // Modifier key. For Ctrl+Char keys the keymap may
                // match (e.g. <C-d>/<C-u>/<C-f>/<C-b> from Phase 3g)
                // and should receive the buffered count. Keep
                // pending_count alive so dispatch_keymap sees it.
                // If the keymap misses, the "Unbound" path below
                // drains the digits to the engine before replaying.
                // For non-Ctrl modifier keys (Alt, etc.) flush now as
                // before — they are not keymap-bound count consumers.
                let is_ctrl_char =
                    key.modifiers == KeyModifiers::CONTROL && matches!(key.key, KeyCode::Char(_));
                if !is_ctrl_char && !self.pending_count.is_empty() {
                    self.flush_pending_count_to_engine();
                }
            }

            // ── Escape: cancel any pending chord, else toggle which-key ─────────
            if key.key == KeyCode::Esc {
                // BLAME is a Normal-only read-only view; Esc must leave it. The
                // engine's normal-mode Esc handler does exit_blame + force_normal,
                // but the which-key toggle below returns before Esc ever reaches
                // the engine — so exit BLAME here explicitly (mirroring the
                // engine) and clear any pending state, as Esc otherwise would.
                if self.active_editor().is_blame() {
                    self.active_editor_mut().exit_blame();
                    self.active_editor_mut().force_normal();
                    self.cancel_all_pending();
                    self.chord_history.clear();
                    self.which_key_sticky = false;
                    self.which_key_active = false;
                    return KeyOutcome::Continue;
                }
                let had_pending = self.any_chord_pending() || !self.pending_count.is_empty();
                // Cancel across all three pending owners (trie, app pending_state,
                // engine pending) + reset count. This restores Esc-cancels-chord
                // behaviour that the which-key toggle would otherwise swallow.
                self.cancel_all_pending();
                self.chord_history.clear();
                if had_pending {
                    self.which_key_sticky = false;
                    self.which_key_active = false;
                    return KeyOutcome::Continue;
                }
                // Nothing pending → toggle the top-level which-key display.
                // Repeated Esc flips it on/off (Normal mode only).
                if self.which_key_sticky {
                    self.which_key_sticky = false;
                    self.which_key_active = false;
                } else {
                    self.which_key_sticky = true;
                    self.which_key_active = true;
                    self.note_prefix_set();
                }
                return KeyOutcome::Continue;
            }

            // ── Backspace: pop one chord level, else toggle which-key ───────────
            if key.key == KeyCode::Backspace
                && key.modifiers == KeyModifiers::NONE
                && self.active_editor().vim_mode() == VimMode::Normal
            {
                if self.any_chord_pending() {
                    // Pop one level across ALL pending owners (trie, app
                    // pending_state, engine pending): cancel everything, then
                    // replay the chord's keys minus the last. This makes engine
                    // chords poppable too — e.g. `gc<BS>cc` resolves to `gcc`.
                    let mut hist = std::mem::take(&mut self.chord_history);
                    hist.pop();
                    self.cancel_all_pending();
                    for ev in hist {
                        self.chord_history.push(ev.clone());
                        self.route_chord_key(ev);
                    }
                    if self.chord_history.is_empty() {
                        // Popped to root — keep the popup showing root entries.
                        self.which_key_sticky = true;
                    }
                    self.which_key_active = true;
                    self.note_prefix_set();
                    return KeyOutcome::Continue;
                }
                // Nothing pending → toggle the top-level which-key display,
                // mirroring Esc. Backspace no longer moves left in Normal mode;
                // it is the which-key navigate-up / toggle key.
                if self.which_key_sticky {
                    self.which_key_sticky = false;
                    self.which_key_active = false;
                } else {
                    self.which_key_sticky = true;
                    self.which_key_active = true;
                    self.note_prefix_set();
                }
                return KeyOutcome::Continue;
            } else {
                // Any non-Backspace key clears sticky which-key.
                self.which_key_sticky = false;
            }

            // Fall through to route_chord_key below.
        } else if matches!(
            self.active_editor().vim_mode(),
            VimMode::Visual | VimMode::VisualLine | VimMode::VisualBlock
        ) {
            // ── Visual-mode count prefix ─────────────────────────
            // Clear stale Normal-mode chord state but PRESERVE the pending
            // count so visual-mode counts accumulate (`2j`, `2>`, `3<`),
            // mirroring the Normal-mode buffering above. Without this the
            // digit was dropped (and the count reset every key), so every
            // visual op / motion ran with count 1.
            self.app_keymap.reset(hjkl_vim::Mode::Normal);
            self.explorer_keymap.reset(hjkl_vim::Mode::Normal);
            self.clear_prefix_state();
            if key.key == KeyCode::Esc {
                // Cancel a half-typed count; the engine still receives Esc
                // below to exit visual mode.
                self.pending_count.reset();
            } else if self.pending_state.is_none()
                && key.modifiers == KeyModifiers::NONE
                && let KeyCode::Char(d @ '0'..='9') = key.key
            {
                // try_accumulate buffers the digit; `0` with an empty buffer
                // returns false (LineStart motion) and falls through.
                if self.pending_count.try_accumulate(d) {
                    return KeyOutcome::Continue;
                }
            }
        } else {
            // Insert / other modes: reset any pending Normal-mode chord state.
            self.app_keymap.reset(hjkl_vim::Mode::Normal);
            self.explorer_keymap.reset(hjkl_vim::Mode::Normal);
            self.pending_count.reset();
            self.clear_prefix_state();
        }

        // ── Canonical chord routing ───────────────────────────────
        // Handles:
        //   (1) pending_state reducer (all modes, pending_state.is_some())
        //   (2) Non-Normal trie dispatch (mode != Normal, pending_state.is_none())
        //   (3) Normal-mode keymap dispatch (mode == Normal, pending_state.is_none())
        // count-prefix, engine-pending bypass, and replay logic are encapsulated
        // inside route_chord_key for step (3).
        //
        // Record Normal-mode keys into `chord_history` so Backspace can pop one
        // chord level. Push before routing, then reconcile: keep the key only
        // while a chord is still pending afterwards, otherwise the chord
        // committed/cancelled and the history resets.
        let track_chord = self.active_editor().vim_mode() == VimMode::Normal
            && !matches!(key.key, KeyCode::Backspace | KeyCode::Esc);
        if track_chord {
            self.chord_history.push(key.clone());
        }
        if self.route_chord_key(key.clone()) {
            if track_chord && !self.any_chord_pending() {
                self.chord_history.clear();
            }
            if self.exit_requested {
                return KeyOutcome::Break;
            }
            return KeyOutcome::Continue;
        }
        if track_chord {
            self.chord_history.clear();
        }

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
                return KeyOutcome::Continue;
            }
            if self.pending_ctrl_x {
                self.pending_ctrl_x = false;
                if key.modifiers.contains(KeyModifiers::CONTROL) && key.key == KeyCode::Char('o') {
                    self.lsp_request_completion();
                    return KeyOutcome::Continue;
                }
                // Any other key: fall through normally (consume pending_ctrl_x).
            }

            // Keys that navigate/accept/dismiss the popup (popup must be open).
            if self.completion.is_some() {
                match key.key {
                    // <C-n> / <C-p> navigate selection.
                    KeyCode::Char('n') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                        if let Some(ref mut p) = self.completion {
                            p.cycle_down();
                        }
                        return KeyOutcome::Continue;
                    }
                    KeyCode::Char('p') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                        if let Some(ref mut p) = self.completion {
                            p.cycle_up();
                        }
                        return KeyOutcome::Continue;
                    }
                    // <Down> / <Up> navigate selection (mirrors <C-n>/<C-p>).
                    KeyCode::Down => {
                        if let Some(ref mut p) = self.completion {
                            p.cycle_down();
                        }
                        return KeyOutcome::Continue;
                    }
                    KeyCode::Up => {
                        if let Some(ref mut p) = self.completion {
                            p.cycle_up();
                        }
                        return KeyOutcome::Continue;
                    }
                    // <Enter> accepts the selected item (only when popup is open).
                    KeyCode::Enter => {
                        self.accept_completion();
                        self.sync_after_engine_mutation();
                        return KeyOutcome::Continue;
                    }
                    // <Tab> or <C-y> accept selected item.
                    KeyCode::Tab => {
                        self.accept_completion();
                        self.sync_after_engine_mutation();
                        return KeyOutcome::Continue;
                    }
                    KeyCode::Char('y') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                        self.accept_completion();
                        self.sync_after_engine_mutation();
                        return KeyOutcome::Continue;
                    }
                    // <C-e> dismiss without accepting.
                    KeyCode::Char('e') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                        self.dismiss_completion();
                        return KeyOutcome::Continue;
                    }
                    // <Esc> dismisses popup and falls through to engine
                    // which exits insert mode.
                    KeyCode::Esc => {
                        self.dismiss_completion();
                        // fall through to engine
                    }
                    // Printable char or backspace: update prefix, maybe dismiss.
                    KeyCode::Char(c) if key.modifiers == KeyModifiers::NONE => {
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
                        return KeyOutcome::Continue;
                    }
                    KeyCode::Backspace if key.modifiers == KeyModifiers::NONE => {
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
                        return KeyOutcome::Continue;
                    }
                    _ => {
                        // Any other key dismisses the popup.
                        self.dismiss_completion();
                    }
                }
            } else {
                // Popup is closed. Handle <C-n>/<C-p> as manual trigger.
                if key.modifiers.contains(KeyModifiers::CONTROL)
                    && matches!(key.key, KeyCode::Char('n') | KeyCode::Char('p'))
                {
                    self.lsp_request_completion();
                    return KeyOutcome::Continue;
                }
                // Auto-trigger on trigger chars.
                if key.modifiers == KeyModifiers::NONE
                    && let KeyCode::Char(c) = key.key
                {
                    // Phase 6.5: call insert primitive directly.
                    self.active_editor_mut().insert_char(c);
                    self.settle_deferred();
                    self.maybe_auto_trigger_completion(c);
                    return KeyOutcome::Continue;
                }
            }
        } else {
            // Left insert mode — dismiss popup.
            if self.completion.is_some() {
                self.dismiss_completion();
            }
        }

        KeyOutcome::FallThrough
    }
}
