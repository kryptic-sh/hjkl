//! Replaying a runtime mapping's rhs keys through the key route.

use hjkl_vim::VimEditorExt;

use super::event_loop::KeyOutcome;
use super::{
    App,
    Origin,
};

impl App {
    /// Feed the keys of an `AppAction::Replay` mapping back into the app.
    pub(super) fn replay_mapping(&mut self, keys: Vec<hjkl_keymap::KeyEvent>, recursive: bool) {
        // A mapping replays its rhs keys through the same key route a
        // typed key takes ([`App::feed_key`]), as `Origin::Mapping`,
        // so `:` / `/` / `?` open and answer their prompts and
        // built-in keymap chords and engine fall-through work.
        //
        // Two guards against runaway recursion (recursive mappings):
        //   - `steps` caps the keys fed per frame — catches horizontal
        //     cycles (`:nmap a bbbbb…` etc).
        //   - `replay_depth` caps re-entrant dispatch_action stack
        //     depth — catches vertical cycles (`:nmap a a`) which
        //     would otherwise stack-overflow.
        const MAX_STEPS: usize = 1024;
        // Vertical recursion depth cap. Sized to fit comfortably
        // within macOS's 512 KB per-thread stack default (cargo
        // nextest spawns tests on non-main threads): each frame
        // of this replay carries a VecDeque, sub_replay Vec, and the
        // recursive call into dispatch_action. 128 frames is far
        // beyond any realistic nested-map depth and leaves plenty
        // of stack headroom on all platforms.
        const MAX_DEPTH: usize = 128;
        if recursive {
            if self.replay_depth >= MAX_DEPTH {
                self.bus.error("E223: recursive mapping (depth limit)");
                return;
            }
            self.replay_depth += 1;
        }
        // A non-recursive (`:noremap`) mapping must not expand a user
        // mapping, while built-in bindings still resolve.
        let prev_suppress = self.suppress_user_maps;
        if !recursive {
            self.suppress_user_maps = true;
        }
        // A recording in progress holds the typed keys, not the rhs
        // expansion a mapping feeds: restore what was recorded after
        // every key. Keep the window the snapshot came from, so a rhs
        // that focuses another window or slot is left alone.
        let recording_snapshot = if self.active_editor().is_recording_macro()
            && !self.active_editor().is_replaying_macro()
        {
            Some((
                self.focused_window(),
                self.active_editor().recording_keys_len(),
            ))
        } else {
            None
        };
        let mut steps = 0usize;
        for ev in keys {
            if recursive {
                steps += 1;
                if steps > MAX_STEPS {
                    self.bus.error("E223: recursive mapping (1024-step limit)");
                    break;
                }
            }
            let key = hjkl_keymap_tui::to_ttyr(&ev);
            let outcome = self.feed_key(key.clone(), Origin::Mapping);
            if let KeyOutcome::FallThrough = outcome {
                self.dispatch_fallthrough_key(key);
            }
            if let Some(snapshot) = recording_snapshot {
                self.truncate_recording(snapshot);
            }
            // A mapping that asked the app to exit ends the replay.
            if self.exit_requested {
                break;
            }
        }
        if let Some(snapshot) = recording_snapshot {
            self.truncate_recording(snapshot);
        }
        if recursive {
            self.replay_depth -= 1;
        } else {
            self.suppress_user_maps = prev_suppress;
        }
    }

    /// Truncate the in-flight macro recording back to the snapshot's length,
    /// undoing keys a mapping replay fed through the key route. The snapshot
    /// is `(window id, length)`; the window whose editor owns the recording is
    /// left alone when focus moves elsewhere.
    fn truncate_recording(&mut self, snapshot: (super::window::WindowId, usize)) {
        let (win_id, len) = snapshot;
        if self.focused_window() != win_id {
            return;
        }
        if self.active_editor().recording_keys_len() > len {
            let mut keys = self.active_editor_mut().take_recording_keys();
            keys.truncate(len);
            self.active_editor_mut().set_recording_keys(keys);
        }
    }
}
