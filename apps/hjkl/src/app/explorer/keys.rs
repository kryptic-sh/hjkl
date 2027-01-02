//! The explorer's keys that depend on the cursor row or the fs journal:
//! `u`, `o`, `p` and `<C-r>`.

use hjkl_engine::VimMode;
use hjkl_vim::VimEditorExt;
use ttyr::event::{
    KeyCode,
    KeyEvent,
    KeyModifiers,
};

use crate::app::App;
use crate::app::event_loop::KeyOutcome;

impl App {
    /// Take `u`, `o`, `p` or `<C-r>` in a focused explorer in Normal mode.
    pub(in crate::app) fn explorer_buf_key(&mut self, key: &KeyEvent) -> Option<KeyOutcome> {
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
                return Some(KeyOutcome::Continue);
            }
            // `o` on a DIRECTORY → create the new entry INSIDE the dir (child
            // indent, line below). `O` is left as the normal open-line-above,
            // which autoindents to the current line's depth = a sibling. On a
            // file, `o` also falls through to the normal open-line-below.
            if key.key == KeyCode::Char('o') && self.explorer_open_in_dir() {
                return Some(KeyOutcome::Continue);
            }
            // `p` on a DIRECTORY → paste the cut/yanked entries INSIDE the dir
            // (re-indented as children), so `dd` a dir then `p` on another dir
            // MOVES it into that dir. On a file (or empty register) it falls
            // through to the normal sibling paste.
            if key.key == KeyCode::Char('p') && self.explorer_paste_in_dir() {
                return Some(KeyOutcome::Continue);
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
            return Some(KeyOutcome::Continue);
        }

        None
    }
}
