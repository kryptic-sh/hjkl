//! A key on its way to the chord route: count prefixes, the which-key keys
//! and the history of a pending chord.

use hjkl_engine::VimMode;
use hjkl_keymap::Chord as KmChord;
use hjkl_vim::VimEditorExt;
use ttyr::event::{
    KeyCode,
    KeyEvent,
    KeyModifiers,
};

use super::App;
use super::event_loop::KeyOutcome;

/// Translate a ttyr `KeyEvent` to a `hjkl_keymap::KeyEvent`.
/// Returns `None` for release events or unsupported key codes.
fn to_km_event(key: KeyEvent) -> Option<hjkl_keymap::KeyEvent> {
    crate::keymap_translate::from_ttyr(&key)
}

impl App {
    /// What a typed key does before the chord route, by mode: `Some` when it
    /// is taken here.
    pub(super) fn pre_route_key(&mut self, key: &KeyEvent) -> Option<KeyOutcome> {
        // ── Normal-mode app-level pre-routing ────────────────────
        // These run BEFORE route_chord_key. They may return Continue
        // (consuming the key) or fall through to route_chord_key.
        // Out of scope for route_chord_key: count-prefix, Esc, which-key BS.
        // Migrated to keymap (issue #120):
        //   Phase 2: Ctrl-^, K, `:`, `/`, `?`
        //   Phase 3: H/L buffer cycle (BufferCycleH/L),
        //            Ctrl-h/j/k/l window focus + tmux (TmuxNavigate)
        if self.active_editor().vim_mode() == VimMode::Normal {
            if let Some(outcome) = self.count_prefix_key(key) {
                return Some(outcome);
            }

            // ── Escape: cancel any pending chord, else toggle which-key ─────────
            if key.key == KeyCode::Esc {
                return Some(self.escape_key());
            }

            // ── Backspace: pop one chord level, else toggle which-key ───────────
            if key.key == KeyCode::Backspace
                && key.modifiers == KeyModifiers::NONE
                && self.active_editor().vim_mode() == VimMode::Normal
            {
                return Some(self.backspace_key());
            } else {
                // Any non-Backspace key clears sticky which-key.
                self.which_key_sticky = false;
            }

            // Fall through to route_chord_key.
        } else if matches!(
            self.active_editor().vim_mode(),
            VimMode::Visual | VimMode::VisualLine | VimMode::VisualBlock
        ) {
            if let Some(outcome) = self.visual_count_key(key) {
                return Some(outcome);
            }
        } else {
            // Insert / other modes: reset any pending Normal-mode chord state.
            self.app_keymap.reset(hjkl_vim::Mode::Normal);
            self.explorer_keymap.reset(hjkl_vim::Mode::Normal);
            self.pending_count.reset();
            self.clear_prefix_state();
        }

        None
    }

    /// Buffer a Normal-mode count digit, or settle a buffered count before any
    /// other key.
    fn count_prefix_key(&mut self, key: &KeyEvent) -> Option<KeyOutcome> {
        // ── App-level count prefix buffering ─────────────────
        // View digit keys so that count-aware chords (Ngt,
        // N<C-w>+) can consume the count. When the non-digit key
        // is not a chord-starter, replay digits to the engine.
        //
        // Chord-starters: any key that the app_keymap might
        // consume as the first key of a chord. The trie is asked
        // (below): digits are buffered and replayed if the next key
        // doesn't match a chord prefix.
        //
        // Skip count-prefix buffering entirely when a pending_state
        // chord is active (e.g. SelectRegister after `"a`). In that
        // case the next key is consumed by the reducer (not the count
        // accumulator), and flushing digits to the engine would corrupt
        // the engine's internal count state. route_chord_key owns
        // the key in that situation.
        if self.pending_state.is_none() && key.modifiers == KeyModifiers::NONE {
            if let KeyCode::Char(d @ '0'..='9') = key.key {
                // try_accumulate returns false for '0' with empty buffer
                // (vim's LineStart quirk); in that case fall through to keymap.
                if self.pending_count.try_accumulate(d) {
                    return Some(KeyOutcome::Continue);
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
            // If the keymap misses, `route_chord_key`
            // drains the digits to the engine before replaying.
            // For non-Ctrl modifier keys (Alt, etc.) flush now as
            // before — they are not keymap-bound count consumers.
            let is_ctrl_char =
                key.modifiers == KeyModifiers::CONTROL && matches!(key.key, KeyCode::Char(_));
            if !is_ctrl_char && !self.pending_count.is_empty() {
                self.flush_pending_count_to_engine();
            }
        }

        None
    }

    /// `<Esc>` in Normal mode: leave BLAME, cancel a pending chord or count, or
    /// toggle which-key.
    fn escape_key(&mut self) -> KeyOutcome {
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
        // A register typed with `"x` is dropped too, as vim drops it.
        self.active_editor_mut().set_pending_register_raw(None);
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
        KeyOutcome::Continue
    }

    /// `<BS>` in Normal mode: pop one level of a pending chord, or toggle
    /// which-key.
    fn backspace_key(&mut self) -> KeyOutcome {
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
        KeyOutcome::Continue
    }

    /// A key in a Visual mode: drop Normal-mode chord state and buffer a count
    /// digit.
    fn visual_count_key(&mut self, key: &KeyEvent) -> Option<KeyOutcome> {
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
            // later to exit visual mode.
            self.pending_count.reset();
        } else if self.pending_state.is_none()
            && key.modifiers == KeyModifiers::NONE
            && let KeyCode::Char(d @ '0'..='9') = key.key
        {
            // try_accumulate buffers the digit; `0` with an empty buffer
            // returns false (LineStart motion) and falls through.
            if self.pending_count.try_accumulate(d) {
                return Some(KeyOutcome::Continue);
            }
        }

        None
    }

    /// Offer `key` to the chord route, keeping the history `<BS>` replays.
    pub(super) fn route_tracked_chord(&mut self, key: &KeyEvent) -> Option<KeyOutcome> {
        // ── Canonical chord routing ───────────────────────────────
        // Handles:
        //   - `q:` `q/` `q?`, which open the command-line window
        //   - (1) pending_state reducer (all modes, pending_state.is_some())
        //   - (2) Non-Normal trie dispatch (mode != Normal, pending_state.is_none())
        //   - (2b) explorer keymap (Normal mode, explorer focused)
        //   - (3) Normal-mode keymap dispatch (mode == Normal, pending_state.is_none())
        // Engine-pending bypass and replay logic are inside route_chord_key for
        // step (3); count prefixes are buffered earlier, in pre_route_key.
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
                return Some(KeyOutcome::Break);
            }
            return Some(KeyOutcome::Continue);
        }
        if track_chord {
            self.chord_history.clear();
        }

        None
    }
}
