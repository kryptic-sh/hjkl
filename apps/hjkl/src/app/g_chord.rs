//! What a `g<x>` chord does once its second key is in.

use super::App;
use super::Origin;
use hjkl_vim::VimEditorExt;

impl App {
    /// Run `g<ch>`: an app action, else an operator, else the engine's own.
    pub(super) fn commit_g_chord(&mut self, ch: char, count: usize, origin: Origin) {
        self.finish_pending_state();
        // App-level g-prefix actions dispatched before falling
        // through to the engine.
        if self.run_g_action(ch, count, origin) {
            return;
        }
        if self.start_g_operator(ch, count, origin) {
            return;
        }
        // All other g-chords: delegate to engine.
        self.active_editor_mut().after_g(ch, count);
        self.sync_after_engine_mutation();
    }

    /// Dispatch the app action bound to `g<ch>`, if there is one.
    fn run_g_action(&mut self, ch: char, count: usize, origin: Origin) -> bool {
        match ch {
            // Phase 6.4: `gv` — reenter last visual selection.
            'v' => {
                self.dispatch_action_from(
                    crate::keymap_actions::AppAction::ReenterLastVisual,
                    count as u32,
                    origin,
                );
                return true;
            }
            // Phase 6.4: `g*` / `g#` — word search without whole-word anchors.
            '*' => {
                self.dispatch_action_from(
                    crate::keymap_actions::AppAction::WordSearch {
                        forward: true,
                        whole_word: false,
                        count: count as u32,
                    },
                    count as u32,
                    origin,
                );
                return true;
            }
            '#' => {
                self.dispatch_action_from(
                    crate::keymap_actions::AppAction::WordSearch {
                        forward: false,
                        whole_word: false,
                        count: count as u32,
                    },
                    count as u32,
                    origin,
                );
                return true;
            }
            // `gb` — toggle the read-only git BLAME view/mode.
            'b' => {
                self.dispatch_action_from(
                    crate::keymap_actions::AppAction::GitBlameLine,
                    count as u32,
                    origin,
                );
                return true;
            }
            't' => {
                self.dispatch_action_from(
                    crate::keymap_actions::AppAction::Tabnext,
                    count as u32,
                    origin,
                );
                return true;
            }
            'T' => {
                self.dispatch_action_from(
                    crate::keymap_actions::AppAction::Tabprev,
                    count as u32,
                    origin,
                );
                return true;
            }
            'd' => {
                self.dispatch_action_from(
                    crate::keymap_actions::AppAction::LspGotoDef,
                    count as u32,
                    origin,
                );
                return true;
            }
            'D' => {
                self.dispatch_action_from(
                    crate::keymap_actions::AppAction::LspGotoDecl,
                    count as u32,
                    origin,
                );
                return true;
            }
            'r' => {
                self.dispatch_action_from(
                    crate::keymap_actions::AppAction::LspGotoRef,
                    count as u32,
                    origin,
                );
                return true;
            }
            'i' => {
                self.dispatch_action_from(
                    crate::keymap_actions::AppAction::LspGotoImpl,
                    count as u32,
                    origin,
                );
                return true;
            }
            'y' => {
                self.dispatch_action_from(
                    crate::keymap_actions::AppAction::LspGotoTypeDef,
                    count as u32,
                    origin,
                );
                return true;
            }
            _ => {}
        }
        false
    }

    /// Take `gu`, `gU`, `g~`, `gq`, `gw` and `gc`: run the operator on a
    /// selection, or wait for its motion.
    fn start_g_operator(&mut self, ch: char, count: usize, origin: Origin) -> bool {
        // Chord-init g-prefixed operators: intercept u/U/~/q/w/c.
        //
        // - In Normal mode: set the App-level AfterOp reducer
        //   (gives gU/gu/g~/gq/gw/gc/gcc the same timeout-safe
        //   pending path as d/y/c — fixes intermittent gcc
        //   no-ops caused by the 1000ms engine chord-timeout
        //   firing between keystrokes when the chord went
        //   through the engine).
        // - In Visual modes: fire the operator immediately on
        //   the active selection (no additional keystroke
        //   needed — that's the vim semantics for visual gc /
        //   gu / gU / g~ / gq / gw).
        let case_op_kind = match ch {
            'u' => Some(hjkl_vim::OperatorKind::Lowercase),
            'U' => Some(hjkl_vim::OperatorKind::Uppercase),
            '~' => Some(hjkl_vim::OperatorKind::ToggleCase),
            'q' => Some(hjkl_vim::OperatorKind::Reflow),
            'w' => Some(hjkl_vim::OperatorKind::ReflowKeepCursor),
            'c' => Some(hjkl_vim::OperatorKind::Comment),
            _ => None,
        };
        if let Some(op) = case_op_kind {
            use hjkl_engine::VimMode;
            let mode = self.active_editor().vim_mode();
            if matches!(
                mode,
                VimMode::Visual | VimMode::VisualLine | VimMode::VisualBlock
            ) {
                self.dispatch_action_from(
                    crate::keymap_actions::AppAction::VisualOp {
                        op,
                        count: count as u32,
                    },
                    count as u32,
                    origin,
                );
            } else {
                self.pending_state = Some(hjkl_vim::PendingState::AfterOp {
                    op,
                    count1: count,
                    inner_count: 0,
                });
                // The chained operator is a fresh pending chord:
                // re-arm the which-key timer cleared on commit.
                self.note_prefix_set();
            }
            return true;
        }
        false
    }
}
