//! App-level chord and action dispatch — `dispatch_action`, `dispatch_keymap`, and chord timeout.

use super::App;
use super::Origin;
use super::run::Command;
use hjkl_ex::ExEffect;

impl App {
    /// Dispatch an [`crate::keymap_actions::AppAction`] with an optional
    /// repeat count through [`Self::run_action`], as an `Internal` caller.
    ///
    /// The table itself is [`Self::dispatch_action_table`]; this wrapper keeps
    /// existing callers on the `run` seam.
    #[cfg(test)]
    pub fn dispatch_action(&mut self, action: crate::keymap_actions::AppAction, count: u32) {
        self.dispatch_action_from(action, count, Origin::Internal);
    }

    /// Dispatch a key action on behalf of `origin`: a typed key's keymap
    /// action still runs as [`Origin::Internal`], while a key a mapping
    /// replayed runs as [`Origin::Mapping`].
    pub(super) fn dispatch_action_from(
        &mut self,
        action: crate::keymap_actions::AppAction,
        count: u32,
        origin: Origin,
    ) {
        let _ = self.run_action(action, count.max(1) as usize, origin);
    }

    /// `QuitOrClose` — vim's `<C-w>q` is `:quit`, so it takes the same path,
    /// with the same unsaved-changes checks.
    fn quit_or_close(&mut self, origin: Origin) {
        self.sync_viewport_from_editor();
        self.handle_ex_effect(
            ExEffect::Quit {
                force: false,
                save: false,
            },
            origin,
        );
    }

    /// The action dispatch table behind [`Self::run_action`].
    ///
    /// Routing by domain — each cluster delegates to a focused sub-dispatcher
    /// that lives in the corresponding glue module:
    ///   - picker opens    → inline (3 one-liners)
    ///   - git actions     → `picker_glue::git::dispatch_git_action`
    ///   - LSP actions     → `lsp_glue::dispatch_lsp_action`
    ///   - window actions  → `window::dispatch_window_action` (incl. TmuxNavigate)
    ///   - buffer actions  → `buffer_ops::dispatch_buffer_action`
    ///   - prompt actions  → `prompt::dispatch_prompt_action`
    ///   - pending-state   → `pending_actions::dispatch_pending_state_action`
    ///   - engine actions  → `engine_actions::dispatch_engine_action`
    ///   - QuitOrClose     → `quit_or_close` (app-lifecycle)
    pub(crate) fn dispatch_action_table(
        &mut self,
        action: crate::keymap_actions::AppAction,
        count: usize,
        origin: Origin,
    ) {
        use crate::keymap_actions::AppAction;
        match action {
            // ── File / buffer pickers (open) ───────────────────────────────
            AppAction::OpenFilePicker => self.open_picker(),
            AppAction::OpenBufferPicker => self.open_buffer_picker(),
            AppAction::OpenGrepPicker => self.open_grep_picker(None),
            AppAction::ToggleExplorer => self.toggle_explorer(),

            // ── Git picker openers ─────────────────────────────────────────
            AppAction::GitStatus
            | AppAction::GitLog
            | AppAction::GitBranch
            | AppAction::GitFileHistory
            | AppAction::GitStashes
            | AppAction::GitTags
            | AppAction::GitRemotes
            | AppAction::GitBlameLine => self.dispatch_git_action(action),

            // ── LSP + diagnostic navigation ────────────────────────────────
            AppAction::ShowDiagAtCursor
            | AppAction::LspCodeActions
            | AppAction::LspRename
            | AppAction::LspGotoDef
            | AppAction::LspGotoDecl
            | AppAction::LspGotoRef
            | AppAction::LspGotoImpl
            | AppAction::LspGotoTypeDef
            | AppAction::LspHover
            | AppAction::DiagNext
            | AppAction::DiagPrev
            | AppAction::DiagNextError
            | AppAction::DiagPrevError => self.dispatch_lsp_action(action),

            // ── Diff-mode change navigation (#208 Phase 2) ─────────────────
            AppAction::DiffNextChange => self.diff_next_change(),
            AppAction::DiffPrevChange => self.diff_prev_change(),
            AppAction::QuickfixNext => self.handle_quickfix_command(hjkl_ex::QfCommand::Next),
            AppAction::QuickfixPrev => self.handle_quickfix_command(hjkl_ex::QfCommand::Prev),
            AppAction::LoclistNext => self.handle_loclist_command(hjkl_ex::QfCommand::Next),
            AppAction::LoclistPrev => self.handle_loclist_command(hjkl_ex::QfCommand::Prev),

            // ── Window / layout management ─────────────────────────────────
            AppAction::FocusLeft
            | AppAction::FocusBelow
            | AppAction::FocusAbove
            | AppAction::FocusRight
            | AppAction::FocusNext
            | AppAction::FocusPrev
            | AppAction::CloseFocusedWindow
            | AppAction::OnlyFocusedWindow
            | AppAction::SwapWithSibling
            | AppAction::MoveWindowToNewTab
            | AppAction::NewSplit
            | AppAction::ResizeHeight(_)
            | AppAction::ResizeWidth(_)
            | AppAction::EqualizeLayout
            | AppAction::MaximizeHeight
            | AppAction::MaximizeWidth
            | AppAction::TmuxNavigate(_) => self.dispatch_window_action(action, count),

            // ── View / tab navigation ────────────────────────────────────
            AppAction::Tabnext
            | AppAction::Tabprev
            | AppAction::BufferNext
            | AppAction::BufferPrev
            | AppAction::BufferAlt
            | AppAction::BufferCycleH
            | AppAction::BufferCycleL => self.dispatch_buffer_action(action, count),

            // ── Prompt / overlay entry ─────────────────────────────────────
            AppAction::OpenCommandPrompt | AppAction::OpenSearchPrompt(_) => {
                self.dispatch_prompt_action(action, origin)
            }

            // ── Pending-state chords ───────────────────────────────────────
            AppAction::BeginPendingReplace { .. }
            | AppAction::BeginPendingFind { .. }
            | AppAction::BeginPendingAfterG { .. }
            | AppAction::BeginPendingAfterZ { .. }
            | AppAction::BeginPendingAfterOp { .. }
            | AppAction::BeginPendingSelectRegister
            | AppAction::BeginPendingSetMark
            | AppAction::BeginPendingGotoMarkLine
            | AppAction::BeginPendingGotoMarkChar
            | AppAction::QChord { .. }
            | AppAction::BeginPendingPlayMacro { .. } => self.dispatch_pending_state_action(action),

            // ── App lifecycle ──────────────────────────────────────────────
            AppAction::QuitOrClose => self.quit_or_close(origin),

            // ── Command-line window (issue #37) ────────────────────────────
            AppAction::OpenCmdLineWindow(kind) => {
                self.open_cmdline_window(kind.into(), None, self.key_prompt_origin(origin));
            }

            // ── File-explorer actions ──────────────────────────────────────
            AppAction::ExplorerActivate
            | AppAction::ExplorerOpenSplit
            | AppAction::ExplorerOpenVsplit
            | AppAction::ExplorerOpenTab
            | AppAction::ExplorerRootUp
            | AppAction::ExplorerToggleHidden
            | AppAction::ExplorerToggleGitignore
            | AppAction::ExplorerGitStageToggle
            | AppAction::ExplorerGitDiscard
            | AppAction::ExplorerGitCommit => self.dispatch_explorer_action(action),

            // ── Hop / easymotion overlay (#197) ────────────────────────────
            AppAction::HopWord => self.start_hop(crate::app::hop::HopKind::Word),
            AppAction::HopWordCap => self.start_hop(crate::app::hop::HopKind::WordCap),
            AppAction::HopLineBelow => self.start_hop(crate::app::hop::HopKind::LineBelow),
            AppAction::HopLineAbove => self.start_hop(crate::app::hop::HopKind::LineAbove),

            // ── Engine-mutating actions ────────────────────────────────────
            _ => self.dispatch_engine_action(action, count, origin),
        }
    }

    /// Feed a terminal key event through the app-level chord keymap and
    /// dispatch any resolved action. Returns `true` if the key was consumed
    /// (either resolved or still pending), `false` if the keymap returned
    /// `Unbound` and the caller should replay the events to the engine.
    ///
    /// Replayed events are stored in `out_replay` (never `None`-cleared).
    ///
    /// This is a thin shim over [`dispatch_keymap_in_mode`] fixed to Normal mode.
    #[cfg(test)]
    pub fn dispatch_keymap(
        &mut self,
        km_ev: hjkl_keymap::KeyEvent,
        count: u32,
        out_replay: &mut Vec<hjkl_keymap::KeyEvent>,
    ) -> bool {
        self.dispatch_keymap_in_mode(
            km_ev,
            count,
            out_replay,
            hjkl_vim::Mode::Normal,
            Origin::Internal,
        )
    }

    /// Mode-generalized chord dispatch. Feed `km_ev` into the trie for `mode`
    /// and dispatch any resolved action.
    ///
    /// Returns `true` if consumed (Pending / Ambiguous / Match),
    /// `false` if Unbound (events stored in `out_replay`).
    pub fn dispatch_keymap_in_mode(
        &mut self,
        km_ev: hjkl_keymap::KeyEvent,
        count: u32,
        out_replay: &mut Vec<hjkl_keymap::KeyEvent>,
        mode: hjkl_vim::Mode,
        origin: Origin,
    ) -> bool {
        use hjkl_keymap::KeyResolve;
        let now = std::time::Instant::now();
        let resolve = if self.suppress_user_maps {
            self.app_keymap.feed_builtin(mode, km_ev, now)
        } else {
            self.app_keymap.feed(mode, km_ev, now)
        };
        match resolve {
            KeyResolve::Pending => {
                self.keymap_chord_origin = self.key_prompt_origin(origin);
                self.note_prefix_set();
                true
            }
            KeyResolve::Ambiguous => {
                self.keymap_chord_origin = self.key_prompt_origin(origin);
                self.note_prefix_set();
                true
            }
            KeyResolve::Match(binding) => {
                self.clear_prefix_state();
                let _ = self.run(
                    Command::Action {
                        action: binding.action,
                        count: count.max(1) as usize,
                    },
                    origin,
                );
                true
            }
            KeyResolve::Unbound(events) => {
                self.clear_prefix_state();
                out_replay.extend(events);
                false
            }
        }
    }

    /// Force-resolve a pending chord buffer after the keymap timeout has
    /// elapsed. Called from the event loop's poll-timeout branch when a chord
    /// is pending (typically `Ambiguous`: e.g. both `g` and `gd` bound — the
    /// shorter binding fires after `timeoutlen`).
    ///
    /// Returns:
    /// - `Some(events)` to be replayed to the engine for `Unbound` with
    ///   drained events (real dead-end case).
    /// - `Some(empty)` after a `Match` (the action was already dispatched).
    /// - `None` when the buffer was empty OR when the buffer is a pure prefix
    ///   (user is mid-chord and `timeout_resolve` left the buffer in place —
    ///   needed so the which-key popup stays visible past the timeout).
    pub fn resolve_chord_timeout(
        &mut self,
        mode: hjkl_vim::Mode,
    ) -> Option<Vec<hjkl_keymap::KeyEvent>> {
        use hjkl_keymap::KeyResolve;
        if self.app_keymap.pending(mode).is_empty() {
            return None;
        }
        match self.app_keymap.timeout_resolve(mode) {
            KeyResolve::Match(binding) => {
                // Resolve as the origin of the key that left the prefix
                // pending, so a timed-out `/` or `:` binding still opens its
                // prompt as the key that typed it (not as an internal action).
                let origin = self.keymap_chord_origin;
                self.clear_prefix_state();
                let _ = self.run(
                    Command::Action {
                        action: binding.action,
                        count: 1,
                    },
                    origin,
                );
                Some(Vec::new())
            }
            KeyResolve::Unbound(events) if events.is_empty() => {
                // Pure-prefix: timeout_resolve was a no-op. Keep prefix state
                // alive so the which-key popup stays visible.
                None
            }
            KeyResolve::Unbound(events) => {
                self.clear_prefix_state();
                Some(events)
            }
            // timeout_resolve only returns Match or Unbound; defensive fallthrough.
            _ => None,
        }
    }

    /// Resolve a pending Normal-mode chord once its timeout has elapsed.
    ///
    /// Only runs when the which-key popup is not visible. Once the popup
    /// shows, the user has seen the menu and should pick a key (or Esc to
    /// cancel), so a timeout must not yank it away mid-decision; matches
    /// which-key.nvim and vim-which-key.
    ///
    /// Returns `true` when the frame must repaint: a binding fired, or drained
    /// keys were replayed to the engine. A pure prefix leaves the buffer in
    /// place so the popup stays visible and returns `false`.
    pub(crate) fn tick_chord_timeout(&mut self, now: std::time::Instant) -> bool {
        if self.which_key_active {
            return false;
        }
        let Some(prefix_at) = self.pending_prefix_at else {
            return false;
        };
        if self.app_keymap.pending(hjkl_vim::Mode::Normal).is_empty()
            || now < prefix_at + self.app_keymap.timeout_duration()
        {
            return false;
        }
        match self.resolve_chord_timeout(hjkl_vim::Mode::Normal) {
            // A Match dispatched its action: repaint to show its effect.
            Some(replay) if replay.is_empty() => true,
            Some(replay) => {
                self.replay_to_engine(&replay);
                self.sync_after_engine_mutation();
                true
            }
            None => false,
        }
    }
}
