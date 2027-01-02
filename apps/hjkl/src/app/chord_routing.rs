//! Chord routing — converts raw terminal key events into app actions or
//! engine key events, driving the pending-state FSM and keymap trie.
//!
//! Owns: [`hjkl_keymap_tui::to_ttyr`], [`App::replay_to_engine`],
//! [`App::route_chord_key`], [`App::route_chord_key_inner`], and the chord and
//! which-key state.

use super::App;
use super::Origin;
use super::keymap;
use hjkl_keymap::Keymap;
use hjkl_vim::VimEditorExt;

use crate::keymap_actions::AppAction;

impl App {
    /// Replay a slice of `hjkl_keymap::KeyEvent`s to the engine via ttyr
    /// `KeyEvent`s. Each keymap event is converted back to a ttyr event
    /// and forwarded to `editor.handle_key`.
    ///
    /// Moved here from `event_loop.rs` (option A) for testability.
    pub(crate) fn replay_to_engine(&mut self, events: &[hjkl_keymap::KeyEvent]) {
        for km_ev in events {
            let ct_ev = hjkl_keymap_tui::to_ttyr(km_ev);
            hjkl_vim_tui::handle_key(self.active_editor_mut(), &ct_ev);
        }
    }

    /// Replay a set of unbound `KeyEvent`s from the explorer keymap through
    /// the normal routing path, bypassing the explorer keymap (step 2b).
    ///
    /// When `pending_state` is set (e.g. after the first `g` of `gg` fires
    /// `BeginPendingAfterG`) or the engine already has a chord pending, the
    /// key goes straight to the engine / pending_state reducer via
    /// `route_chord_key` — which correctly processes the second `g` of `gg`
    /// through the `AfterG` reducer and emits GoToFirstLine.
    ///
    /// When no state is pending, the key goes through `dispatch_keymap` (the
    /// global `app_keymap` trie) and falls through to the engine on `Unbound`.
    /// This handles `<leader>e`, `<C-w>l`, and single-key engine motions
    /// without re-entering step 2b (the explorer keymap).
    fn replay_explorer_unbound(&mut self, events: Vec<hjkl_keymap::KeyEvent>, origin: Origin) {
        for ev in events {
            if self.pending_state.is_some() || self.active_editor().is_chord_pending() {
                // A chord is in flight — send the key through the full routing
                // stack which includes the pending_state reducer in step 1.
                // Step 2b is gated on `pending_state.is_none()` so it is
                // skipped automatically, preventing re-entry into the explorer
                // keymap.
                let ct_ev = hjkl_keymap_tui::to_ttyr(&ev);
                if !self.route_chord_key_from(ct_ev.clone(), origin) {
                    hjkl_vim_tui::handle_key(self.active_editor_mut(), &ct_ev);
                }
            } else {
                // No chord in flight — go through the global app_keymap trie
                // directly (skips step 2b; explorer keymap not consulted again).
                let mut replay = Vec::new();
                let count = self.pending_count.peek().max(1);
                if !self.dispatch_keymap_in_mode(
                    ev,
                    count,
                    &mut replay,
                    hjkl_vim::Mode::Normal,
                    origin,
                ) {
                    self.replay_to_engine(&replay);
                }
            }
        }
    }

    /// Single canonical chord-routing entry. Called by the event loop's key
    /// handler and by tests. Returns `true` if the key was consumed at any
    /// stage of the chord routing; `false` if it should fall through to the
    /// engine `handle_key` path.
    ///
    /// The keymap actions it dispatches run as [`Origin::Internal`], and this
    /// entry does not set [`App::key_route_origin`] or mark a key feed: only
    /// [`App::feed_key`] does, for the key it is routing. Called directly
    /// (tests, the Backspace chord replay, or a replay routed through
    /// [`Self::route_chord_key_from`] outside a feed), a prompt-opening
    /// binding gated by [`Origin::drives_key_prompts`] — `/`, `?` and the
    /// visual `!` filter — is refused with its usual error instead of opening
    /// a prompt no keys can answer. Mapping, macro and RPC replay keys go
    /// through [`Self::route_chord_key_from`] with their own origin.
    ///
    /// Order (matches production event loop exactly — this IS the production
    /// routing now, not a test mirror):
    ///   1. pending_state reducer (all modes, when `pending_state.is_some()`)
    ///   2. Non-Normal trie dispatch (mode != Normal AND pending_state.is_none())
    ///   3. Normal-mode keymap dispatch (mode == Normal AND pending_state.is_none())
    ///
    /// Out of scope (run BEFORE this method in key_route.rs or pre_route.rs):
    ///   - command-field overlay (`self.command_field.is_some()`)
    ///   - search-field overlay (`self.search_field.is_some()`)
    ///   - picker overlay (`self.picker.is_some()`)
    ///   - info-popup dismissal
    ///   - Visual-mode `:` intercept (must precede pending_state reducer)
    ///   - count-prefix buffering (digits `0`–`9` in Normal mode)
    ///   - Esc chord-reset and which-key Backspace navigate-up
    ///
    /// Insert-mode completion (`insert_completion_key`) runs AFTER this method,
    /// when it returns `false`.
    ///
    /// Migrated to keymap trie (issue #120 Phases 2 and 3 — now dispatch_action
    /// arms):
    ///   - `K` → `AppAction::LspHover`
    ///   - `:` → `AppAction::OpenCommandPrompt`
    ///   - `/` / `?` → `AppAction::OpenSearchPrompt`
    ///   - `<C-^>` / `<C-6>` → `AppAction::BufferAlt`
    ///   - `<C-h>` / `<C-j>` / `<C-k>` / `<C-l>` → `AppAction::TmuxNavigate`
    ///   - `H` / `L` → `AppAction::BufferCycleH` / `AppAction::BufferCycleL`
    pub(crate) fn route_chord_key(&mut self, key: ttyr::event::KeyEvent) -> bool {
        // Snapshot recording state BEFORE dispatch so we can detect the moment
        // a new recording starts (StartMacroRecord arm) — the register-name key
        // that triggered the start is a bookkeeping key and must NOT be recorded.
        // Similarly, if we were not recording before and are now, skip this key.
        //
        // The @{reg} register-name key (PlayMacro arm) also must not be recorded;
        // that arm, in commit_pending_cmd, ends the route, so is_recording_macro()
        // state doesn't change between before/after — BUT recording may be active
        // before the @{reg} key (recording a macro that includes a @a call). In
        // that case we ALSO skip the register name (pending_was_macro_chord logic).
        let was_recording_before = self.active_editor().is_recording_macro();
        let was_play_macro_pending = matches!(
            self.pending_state,
            Some(hjkl_vim::PendingState::PlayMacroTarget { .. })
        );
        let consumed = self.route_chord_key_inner(key.clone(), Origin::Internal);
        // Recorder hook: append the consumed key to the active macro recording
        // (if any) so replays reproduce the same sequence. Skip:
        //   1. When not consumed (key was not processed).
        //   2. When replaying (is_replaying_macro).
        //   3. When the key just started a new recording (was_recording_before
        //      was false but is_recording_macro() is now true — the `a` in `qa`
        //      is the register-name bookkeeping key).
        //   4. When the key was the second half of a @{reg} chord
        //      (was_play_macro_pending) — the register name is bookkeeping.
        let is_recording_now = self.active_editor().is_recording_macro();
        let is_replaying_now = self.active_editor().is_replaying_macro();
        let just_started_recording = !was_recording_before && is_recording_now;
        let register_name_of_play = was_play_macro_pending;
        if consumed
            && is_recording_now
            && !is_replaying_now
            && !just_started_recording
            && !register_name_of_play
        {
            let input = hjkl_engine_tui::ttyr_to_input(&key);
            if input.key != hjkl_engine::Key::Null {
                self.active_editor_mut().record_input(input);
            }
        }
        consumed
    }

    /// Route a key on behalf of `origin` without the typed-key recorder hook.
    ///
    /// Used by [`App::feed_key`] for non-typed origins (mapping and macro
    /// replay, RPC input); typed keys keep [`Self::route_chord_key`] and its
    /// macro recorder.
    pub(crate) fn route_chord_key_from(
        &mut self,
        key: ttyr::event::KeyEvent,
        origin: Origin,
    ) -> bool {
        self.route_chord_key_inner(key, origin)
    }

    /// Inner implementation of `route_chord_key`. Returns `true` if the key
    /// was consumed. The public wrapper adds the recorder hook on top.
    fn route_chord_key_inner(&mut self, key: ttyr::event::KeyEvent, origin: Origin) -> bool {
        // (1) pending_state reducer — fires in all modes when state is Some.
        // Must precede the Non-Normal trie dispatch so the second key of a
        // chord (e.g. second `g` of `gg` in VisualLine) reaches the commit
        // arm instead of re-firing BeginPendingAfterG via the trie.

        // Issue #37: q: / q/ / q? — intercept before hjkl_vim::step sees the
        // register-name key, so `:`, `/`, `?` open the cmdline window instead
        // of starting a macro.  Must precede the generic pending_state block.
        if self.take_macro_target_key(&key, origin) {
            return true;
        }

        if self.take_pending_state_key(&key, origin) {
            return true;
        }

        // (2) Non-Normal trie dispatch — gated on pending_state.is_none().
        // Step (1) above already returns early when pending_state.is_some(),
        // so this gate is logically redundant but documents intent: the second
        // key of a chord (e.g. second `g` of `gg` in VisualLine) must reach
        // the reducer's commit arm through `take_pending_state_key`
        // (pending_state.rs), not re-fire the trie.
        if self.take_non_normal_mode_key(&key, origin) {
            return true;
        }

        // (2b) Explorer-keymap dispatch — when the sidebar is focused, feed the
        // explorer keymap BEFORE the global app_keymap so explorer bindings win
        // over global ones (e.g. `r`, `d`, `y`, `x`, `s`, `v` etc.).
        // Gated identically to step (3): Normal mode, no pending state, no
        // engine-pending chord. Additionally gated on app_keymap having no
        // pending chord: once `<C-w>` or `<leader>` goes pending in app_keymap
        // the next key must complete that global chord, not fire an explorer bind.
        if self.take_explorer_key(&key, origin) {
            return true;
        }

        // (3) Normal-mode keymap dispatch — only the trie step. Count-prefix
        // buffering runs in pre_route.rs before this call. While the engine has
        // a chord pending, the trie is skipped and the key goes to the engine.
        if self.take_normal_mode_key(&key, origin) {
            return true;
        }

        false
    }

    /// Dispatch `key` through the keymap of a mode other than Normal. Returns
    /// `false` in Normal mode, with a chord in `pending_state`, for a key with no keymap
    /// form, and on a miss, after the buffered count was flushed to the engine.
    fn take_non_normal_mode_key(&mut self, key: &ttyr::event::KeyEvent, origin: Origin) -> bool {
        if self.pending_state.is_none()
            && self.active_editor().vim_mode() != hjkl_engine::VimMode::Normal
            && let Some(km_ev) = crate::keymap_translate::from_ttyr(key)
            && let Some(km_mode) = current_km_mode(self)
        {
            // Visual-mode count prefix: the digit buffer is populated by
            // `visual_count_key` in pre_route.rs. Pass it as the dispatch count
            // so visual ops/motions that read `action_count` see it; handlers
            // that read `pending_count` directly (VisualOp / Motion) drain it
            // via `take_or`. Mirrors the Normal-mode dispatch in `take_normal_mode_key`.
            let count = self.pending_count.peek().max(1);
            let mut replay: Vec<hjkl_keymap::KeyEvent> = Vec::new();
            let consumed = self.dispatch_keymap_in_mode(km_ev, count, &mut replay, km_mode, origin);
            if consumed {
                self.sync_after_engine_mutation();
                return true;
            }
            // Unbound — flush any buffered count to the engine so engine-handled
            // visual commands (e.g. `2J`) still receive it, then fall through.
            if !self.pending_count.is_empty() {
                self.flush_pending_count_to_engine();
            }
        }
        false
    }

    /// Feed `key` to the keymap of the focused explorer.
    fn take_explorer_key(&mut self, key: &ttyr::event::KeyEvent, origin: Origin) -> bool {
        if self.pending_state.is_none()
            && self.explorer_buf_focused()
            && self.active_editor().vim_mode() == hjkl_engine::VimMode::Normal
            && !self.active_editor().is_chord_pending()
            && self.app_keymap.pending(hjkl_vim::Mode::Normal).is_empty()
            && let Some(km_ev) = crate::keymap_translate::from_ttyr(key)
        {
            use hjkl_keymap::KeyResolve;
            let mode = hjkl_vim::Mode::Normal;
            let count = self.pending_count.peek().max(1);
            let now = std::time::Instant::now();
            match self.explorer_keymap.feed(mode, km_ev, now) {
                KeyResolve::Pending | KeyResolve::Ambiguous => {
                    self.note_prefix_set();
                    self.sync_after_engine_mutation();
                    return true;
                }
                KeyResolve::Match(binding) => {
                    self.clear_prefix_state();
                    self.dispatch_action_from(binding.action, count, origin);
                    self.sync_after_engine_mutation();
                    return true;
                }
                KeyResolve::Unbound(events) => {
                    // Not an explorer chord — replay through the normal
                    // app_keymap / engine path so that multi-key engine
                    // chords (gg, ge, …) and global app chords (<leader>e,
                    // <C-w>l, …) work correctly from the explorer.
                    self.replay_explorer_unbound(events, origin);
                    self.sync_after_engine_mutation();
                    return true;
                }
            }
        }
        false
    }

    /// Dispatch `key` through the Normal-mode keymap; a miss is replayed to the
    /// engine and returns `true`. `false` means another mode, a chord pending in
    /// the engine or in `pending_state`, or a key with no keymap form.
    fn take_normal_mode_key(&mut self, key: &ttyr::event::KeyEvent, origin: Origin) -> bool {
        if self.pending_state.is_none()
            && self.active_editor().vim_mode() == hjkl_engine::VimMode::Normal
            && let Some(km_ev) = crate::keymap_translate::from_ttyr(key)
        {
            let engine_pending = self.active_editor().is_chord_pending();
            if !engine_pending {
                let count = self.pending_count.peek().max(1);
                let mut replay: Vec<hjkl_keymap::KeyEvent> = Vec::new();
                let consumed = self.dispatch_keymap_in_mode(
                    km_ev,
                    count,
                    &mut replay,
                    hjkl_vim::Mode::Normal,
                    origin,
                );
                if !consumed {
                    if !self.pending_count.is_empty() {
                        self.flush_pending_count_to_engine();
                    }
                    self.replay_to_engine(&replay);
                }
                self.sync_after_engine_mutation();
                return true;
            }
        }
        false
    }

    /// Call whenever a chord prefix first enters the `app_keymap` pending buffer.
    /// Records the timestamp used to drive the which-key idle timeout.
    pub fn note_prefix_set(&mut self) {
        self.pending_prefix_at = Some(std::time::Instant::now());
        self.which_key_active = false;
    }

    /// Call whenever a prefix is resolved or cleared (second key arrived,
    /// Escape pressed, mode change, etc.). Resets all which-key state.
    pub fn clear_prefix_state(&mut self) {
        self.pending_prefix_at = None;
        self.which_key_active = false;
        self.keymap_chord_origin = Origin::Typed;
    }

    /// Drop a resolved `PendingState` chord together with the which-key prefix
    /// timer. The timer belongs to the pending chord and is dropped with it;
    /// any stale timestamp is ignored by `compute_poll_timeout`'s pending-chord
    /// guard.
    pub(crate) fn finish_pending_state(&mut self) {
        self.pending_state = None;
        self.clear_prefix_state();
    }

    /// True when a chord is mid-flight across any of the three pending owners:
    /// the app keymap trie, the app-side `pending_state` FSM, or the engine's
    /// own pending chord.
    pub(crate) fn any_chord_pending(&self) -> bool {
        self.pending_state.is_some()
            || self.active_editor().is_chord_pending()
            || !self.ctx_keymap().pending(hjkl_vim::Mode::Normal).is_empty()
    }

    /// Cancel every in-flight chord (trie, app `pending_state`, engine pending)
    /// and reset the count prefix + which-key prefix timer. Does not touch
    /// `chord_history` (callers manage that).
    pub(crate) fn cancel_all_pending(&mut self) {
        self.app_keymap.reset(hjkl_vim::Mode::Normal);
        self.explorer_keymap.reset(hjkl_vim::Mode::Normal);
        self.pending_count.reset();
        self.pending_state = None;
        let _ = self.active_editor_mut().take_pending();
        self.clear_prefix_state();
    }

    /// Return a shared reference to the keymap that owns chord state and
    /// which-key entries for the current focus context.
    ///
    /// When the file-explorer sidebar is focused the explorer-specific keymap
    /// is returned; otherwise the global `app_keymap`.
    pub(crate) fn ctx_keymap(&self) -> &Keymap<AppAction, hjkl_vim::Mode> {
        if self.explorer_buf_focused() {
            &self.explorer_keymap
        } else {
            &self.app_keymap
        }
    }

    /// Return the currently-pending chord buffer for Normal mode, or an empty
    /// `Vec` when no prefix is active.
    ///
    /// The caller uses this to drive `hjkl_which_key::entries_for` directly —
    /// the static `Prefix` enum is no longer needed.
    ///
    /// **Popup-mode note:** this intentionally reads only the Normal pending
    /// buffer.  When the editor is in Visual or Insert mode the Normal buffer
    /// is empty, so callers see an empty `Vec` and suppress the popup.  See
    /// the comment in `render/popups.rs::which_key_popup` for the full rationale.
    pub fn active_which_key_prefix(&self) -> Vec<hjkl_keymap::KeyEvent> {
        let trie = self.ctx_keymap().pending(hjkl_vim::Mode::Normal);
        if !trie.is_empty() {
            return trie.to_vec();
        }
        // Engine-FSM chords (g/z/op-pending) don't surface through app_keymap
        // — synthesize a prefix so descriptors::children_for can list entries.
        // (These are never active when the explorer is focused, so reading
        // pending_state here is always correct for non-explorer context.)
        if let Some(state) = self.pending_state {
            use hjkl_vim::PendingState;
            let ch = match state {
                PendingState::AfterG { .. } => Some('g'),
                PendingState::AfterZ { .. } => Some('z'),
                PendingState::AfterOp { op, .. } => Some(op.double_char()),
                _ => None,
            };
            if let Some(c) = ch {
                return vec![hjkl_keymap::KeyEvent::char(c)];
            }
        }
        Vec::new()
    }
}

/// Return the current `Mode` based on the active editor's vim mode.
/// Returns `None` for modes with no keymap equivalent (currently none, but
/// Terminal mode would be `None` if ever added here).
pub fn current_km_mode(app: &App) -> Option<hjkl_vim::Mode> {
    keymap::map_mode_to_km_mode(keymap::map_mode_for_vim(app.active_editor().vim_mode())?)
}
