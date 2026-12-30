//! Count-prefix buffering helpers.
//!
//! Owns: [`App::flush_pending_count_to_engine`], which drains the digit count
//! accumulated before a Normal-mode chord and replays each digit to the active
//! editor as bare `Char` key events, and [`App::take_action_count`] /
//! [`App::take_action_count_explicit`], which every action arm uses to read
//! its count.

use super::App;

impl App {
    // ── Count-prefix helpers ──────────────────────────────────────────────

    /// The count for one key action: the typed count prefix when one is
    /// buffered, else the action's own `action_count`.
    pub(crate) fn take_action_count(&mut self, action_count: u32) -> usize {
        self.pending_count.take_or(action_count) as usize
    }

    /// [`Self::take_action_count`], plus whether a count was given explicitly:
    /// a typed prefix, or an action count above the default of one. Vim tells
    /// `{count}gt` (absolute) from bare `gt` (relative) and `[count].` from
    /// `.` by exactly this bit.
    pub(crate) fn take_action_count_explicit(&mut self, action_count: u32) -> (usize, bool) {
        let explicit = !self.pending_count.is_empty() || action_count > 1;
        (self.take_action_count(action_count), explicit)
    }

    /// Drain the pending digit count and replay each digit to the active
    /// editor as a bare `Char` key event.  No-ops when the count is empty
    /// (drain returns an empty string), so callers may omit an
    /// `is_empty` guard if they prefer — the existing guards are kept at
    /// call sites for clarity and symmetry with the surrounding flow.
    pub(crate) fn flush_pending_count_to_engine(&mut self) {
        use ttyr::event::{
            KeyCode,
            KeyEvent,
            KeyModifiers,
        };
        let digits = self.pending_count.drain_as_digits();
        for d in digits.chars() {
            hjkl_vim_tui::handle_key(
                self.active_editor_mut(),
                &KeyEvent::new(KeyCode::Char(d), KeyModifiers::NONE),
            );
        }
    }
}
