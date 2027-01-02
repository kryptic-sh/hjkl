//! Macro replay: the `@{reg}` work queue and the limits that bound it.

use super::event_loop::KeyOutcome;
use super::keymap_build::engine_input_to_key_event;
use super::{
    App,
    Origin,
};
use hjkl_vim::VimEditorExt;

/// Maximum nested `@{reg}` expansion depth during a single macro replay.
/// Mirrors vim's `'maxmapdepth'`-style guard: a register that (transitively)
/// plays itself pushes one level per expansion; at the cap the whole replay
/// chain aborts with E169 instead of overflowing the stack. The buffer is
/// left in whatever state the replay reached (vim semantics — no rollback).
const MACRO_MAX_DEPTH: usize = 100;

/// Cap on the total number of inputs fed by one top-level `@{reg}`
/// invocation (all repetitions and nested expansions included). The replay
/// loop is synchronous — the UI cannot repaint or take Ctrl-C until it
/// finishes — so a runaway `999999999@a` must abort with an error rather
/// than freeze the editor. 200k inputs is far beyond any interactive macro
/// workload while still aborting a runaway replay in well under a second.
const MACRO_MAX_INPUTS: usize = 200_000;

/// One entry in the macro-replay work queue.
enum ReplayItem {
    /// A decoded keystroke to feed through the routing stack.
    Input(hjkl_engine::input::Input),
    /// Sentinel marking the end of a nested `@{reg}` expansion: popping it
    /// decrements the nesting depth counter.
    DepthPop,
}

/// Explicit work queue for `@{reg}` macro replay (audit R2).
///
/// Replay is iterative: the top-level `PlayMacro` commit arm drains this
/// queue in a flat loop, and a nested `@{reg}` encountered *during* the
/// drain splices the callee's keys into the FRONT of the queue instead of
/// recursing into `route_chord_key`'s replay arm. The Rust call stack
/// therefore stays O(1) in replay depth; `depth`/`fed` bound the expansion
/// (see [`MACRO_MAX_DEPTH`] / [`MACRO_MAX_INPUTS`]).
#[derive(Default)]
pub struct MacroReplayState {
    /// Pending items, drained front-to-back.
    queue: std::collections::VecDeque<ReplayItem>,
    /// Current nested `@` expansion depth (top-level splice is depth 0).
    depth: usize,
    /// Total inputs fed to the routing stack this top-level invocation.
    fed: usize,
    /// Set when a cap fires; the drain loop stops and discards the queue.
    aborted: bool,
}

impl App {
    /// `@{reg}` / `@@` — canonical entry for the `PlayMacro` commit arm
    /// (production routing AND the `drive_key` test helper).
    ///
    /// Top-level invocation (no replay active) starts the iterative drain
    /// loop; a nested invocation (a replayed input was itself `@{reg}`)
    /// splices the callee's keys into the front of the active work queue.
    /// Either way the Rust call stack stays O(1) in replay depth.
    pub(crate) fn play_macro_chord(&mut self, reg: char, count: usize) {
        if self.macro_replay.is_some() {
            self.splice_macro_replay(reg, count);
        } else {
            self.run_macro_replay(reg, count);
        }
    }

    /// Top-level `@{reg}` replay: drain the work queue iteratively.
    ///
    /// `count` repetitions are replayed by re-splicing `keys` once per round
    /// (memory O(keys.len())), NOT by materializing `keys × count`. Each
    /// replayed input goes through the one key route as [`Origin::Macro`],
    /// falling through to the engine for keys the chord layer does not consume
    /// — the same pattern as mapping replay. During replay
    /// `is_replaying_macro() == true` so the recorder hook skips the
    /// replayed inputs; `end_macro_replay` runs exactly once at the end, as
    /// does `sync_after_engine_mutation` (including on abort — vim
    /// semantics: the buffer keeps whatever state the replay reached).
    fn run_macro_replay(&mut self, reg: char, count: usize) {
        use ttyr::event::KeyCode;
        debug_assert!(
            self.macro_replay.is_none(),
            "run_macro_replay must only start at top level"
        );
        let keys = self.active_editor_mut().play_macro(reg);
        if keys.is_empty() {
            // Unset / empty register — nothing to replay (play_macro leaves
            // the replaying flag untouched in this case; clearing it anyway
            // is harmless and preserves the previous arm's behavior).
            self.active_editor_mut().end_macro_replay();
            self.sync_after_engine_mutation();
            return;
        }
        let reps = count.clamp(1, hjkl_vim::vim::MAX_COUNT);
        self.macro_replay = Some(MacroReplayState::default());
        'reps: for _ in 0..reps {
            // Splice one repetition into the (empty-between-rounds) queue.
            self.macro_replay
                .as_mut()
                .expect("macro_replay alive during drain")
                .queue
                .extend(keys.iter().copied().map(ReplayItem::Input));
            while let Some(item) = self
                .macro_replay
                .as_mut()
                .expect("macro_replay alive during drain")
                .queue
                .pop_front()
            {
                let input = match item {
                    ReplayItem::DepthPop => {
                        let st = self
                            .macro_replay
                            .as_mut()
                            .expect("macro_replay alive during drain");
                        st.depth = st.depth.saturating_sub(1);
                        continue;
                    }
                    ReplayItem::Input(input) => input,
                };
                let over_cap = {
                    let st = self
                        .macro_replay
                        .as_mut()
                        .expect("macro_replay alive during drain");
                    st.fed += 1;
                    st.fed > MACRO_MAX_INPUTS
                };
                if over_cap {
                    self.bus
                        .error("E169: Command too recursive (macro replay input cap)");
                    break 'reps;
                }
                let ct_key = engine_input_to_key_event(input);
                if ct_key.key == KeyCode::Null {
                    continue;
                }
                // Feed through the one key route: an open prompt (a replayed
                // `:`, `/` or `!`, or a `:s///c` confirm) takes the following
                // replayed keys, and an unconsumed key falls through to the
                // editor.
                if let KeyOutcome::FallThrough = self.feed_key(ct_key.clone(), Origin::Macro) {
                    self.dispatch_fallthrough_key(ct_key);
                }
                // A nested `@{reg}` splice may have tripped a cap — abort the
                // entire replay chain (vim stops the whole replay on error).
                if self
                    .macro_replay
                    .as_ref()
                    .expect("macro_replay alive during drain")
                    .aborted
                {
                    break 'reps;
                }
                // A fed key that asked the app to exit (a `:q` typed into the
                // command prompt) ends the replay; the keys after it must not
                // run.
                if self.exit_requested {
                    break 'reps;
                }
            }
        }
        self.macro_replay = None;
        self.active_editor_mut().end_macro_replay();
        self.sync_after_engine_mutation();
    }

    /// Nested `@{reg}` during an active replay: splice the callee's keys
    /// into the FRONT of the work queue (so they play before the caller's
    /// remaining keys — the order recursion would have produced), bounded by
    /// the depth cap and the total-input budget.
    fn splice_macro_replay(&mut self, reg: char, count: usize) {
        if self.macro_replay.as_ref().is_none_or(|st| st.aborted) {
            return;
        }
        // Resolve first: play_macro re-sets `last_macro` (so a later `@@`
        // resolves correctly) and keeps `replaying_macro = true`.
        let keys = self.active_editor_mut().play_macro(reg);
        if keys.is_empty() {
            return; // unset / empty register — replays nothing, no error
        }
        let reps = count.clamp(1, hjkl_vim::vim::MAX_COUNT);
        let (too_deep, over_budget) = {
            let st = self
                .macro_replay
                .as_ref()
                .expect("splice only runs during an active replay");
            let need = reps.saturating_mul(keys.len());
            (
                st.depth >= MACRO_MAX_DEPTH,
                // Budget check BEFORE materializing: a nested `999999999@b`
                // must abort here, not allocate count × keys.len() items.
                st.fed.saturating_add(st.queue.len()).saturating_add(need) > MACRO_MAX_INPUTS,
            )
        };
        if too_deep || over_budget {
            self.macro_replay
                .as_mut()
                .expect("splice only runs during an active replay")
                .aborted = true;
            self.bus.error(if too_deep {
                "E169: Command too recursive"
            } else {
                "E169: Command too recursive (macro replay input cap)"
            });
            return;
        }
        let st = self
            .macro_replay
            .as_mut()
            .expect("splice only runs during an active replay");
        st.depth += 1;
        st.queue.push_front(ReplayItem::DepthPop);
        for _ in 0..reps {
            for &k in keys.iter().rev() {
                st.queue.push_front(ReplayItem::Input(k));
            }
        }
    }
}
