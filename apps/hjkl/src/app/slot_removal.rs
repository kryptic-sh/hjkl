//! Removing buffer slots without stranding a window or a buffer.
//!
//! A window and its slot always match in kind: a dock or the command-line
//! window shows its own special slot, a regular window a user's buffer. At
//! least one user buffer always exists.

use super::App;
use super::window::WindowId;

impl App {
    /// Remove slot `idx`, the one way a slot goes away. Windows showing it move
    /// to the nearest user buffer before it, or else after it. The last user
    /// buffer is emptied where it is instead.
    ///
    /// A special slot's own window must be gone already, and the swap file is
    /// the caller's to keep or discard. The caller reconciles the window
    /// editors once its layout changes are done.
    pub(crate) fn remove_slot(&mut self, idx: usize) {
        self.lsp_detach_buffer(idx);
        if !self.slots[idx].is_special() && self.real_slot_count() == 1 {
            self.reset_slot_to_scratch(idx);
            self.fs_watch_sync();
            return;
        }
        let removed = self.slots.remove(idx);
        self.syntax.forget(removed.buffer_id);
        self.change_banks.remove(&removed.buffer_id);
        let replacement = self.slots[..idx]
            .iter()
            .rposition(|s| !s.is_special())
            .or_else(|| {
                let after = self.slots[idx..].iter().position(|s| !s.is_special());
                after.map(|i| idx + i)
            })
            .unwrap_or(0);
        for win in self.windows.iter_mut().flatten() {
            if win.slot == idx {
                win.slot = replacement;
            } else if win.slot > idx {
                win.slot -= 1;
            }
        }
        self.fs_watch_sync();
    }

    /// Index of the slot holding buffer `buffer_id`, `None` once it is gone.
    pub(crate) fn slot_of(&self, buffer_id: u64) -> Option<usize> {
        self.slots.iter().position(|s| s.buffer_id == buffer_id)
    }

    /// Whether `id` is a dock of any tab or the command-line window.
    pub(crate) fn window_is_pane(&self, id: WindowId) -> bool {
        self.cmdline_win.as_ref().is_some_and(|cw| cw.win_id == id)
            || self.tabs.iter().any(|t| {
                [&t.left_dock, &t.bottom_dock]
                    .into_iter()
                    .flatten()
                    .any(|d| d.win_id == id)
            })
    }

    /// Close the focused window when it is a dock or the command-line window,
    /// which is what deleting "its buffer" means there.
    pub(crate) fn close_focused_pane(&mut self) -> bool {
        let pane = self.window_is_pane(self.focused_window());
        if pane {
            // A pane's close is never refused.
            let _ = self.close_focused_window_checked();
        }
        pane
    }

    /// Check that every window and its slot match in kind.
    pub(crate) fn debug_assert_window_kinds(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        for (id, win) in self.windows.iter().enumerate() {
            let Some(slot) = win.as_ref().and_then(|w| self.slots.get(w.slot)) else {
                continue;
            };
            assert_eq!(
                slot.is_special(),
                self.window_is_pane(id),
                "window {id} and its slot differ in kind"
            );
        }
    }
}
