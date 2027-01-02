//! Which window and buffer are current, and reaching them.

use super::{
    App,
    BufferSlot,
    window,
};
use crate::host::TuiHost;
use hjkl_buffer::View;
use hjkl_engine::Editor;

impl App {
    /// Shared reference to the active tab's layout tree.
    pub fn layout(&self) -> &window::LayoutTree {
        &self.tabs[self.active_tab].layout
    }

    /// Mutable reference to the active tab's layout tree.
    pub fn layout_mut(&mut self) -> &mut window::LayoutTree {
        &mut self.tabs[self.active_tab].layout
    }

    /// The `WindowId` that has focus in the active tab.
    pub fn focused_window(&self) -> window::WindowId {
        self.tabs[self.active_tab].focused_window
    }

    /// Set the focused window in the active tab.
    ///
    /// Also records `last_regular_window` when `id` is a regular editor
    /// window — the memory that lets buffer-open paths (picker, explorer)
    /// route files back to the window the user last edited in instead of
    /// hijacking a special pane (see [`Self::editor_target_window`]).
    pub fn set_focused_window(&mut self, id: window::WindowId) {
        self.tabs[self.active_tab].focused_window = id;
        if self.window_is_regular(id) {
            self.last_regular_window = Some(id);
        }
    }

    /// `true` when `id` is a REGULAR editor window — one that may hold an
    /// ordinary file buffer. Special panes are not regular: dock windows (the
    /// explorer and the quickfix/location-list dock) and the cmdline window
    /// (`q:`/`q/`).
    ///
    /// [`Self::window_is_pane`] is the one test of which is which: it reads the
    /// tabs' `Dock` records and the command-line window's, not a window/slot
    /// pair that could drift apart. Being a `LayoutTree` leaf says nothing
    /// either way: every window is one, docks included (#63 Phase 3).
    pub(crate) fn window_is_regular(&self, id: window::WindowId) -> bool {
        let exists = self.windows.get(id).is_some_and(Option::is_some);
        if !exists {
            return false;
        }
        !self.window_is_pane(id)
    }

    /// The window that should RECEIVE a file buffer being opened right now:
    /// the focused window when it is regular, else the last regular window
    /// the user focused (if it still exists in the ACTIVE tab's layout),
    /// else the first regular leaf in the active tab. `None` when the tab
    /// has no regular window at all (e.g. explorer is the only window) —
    /// callers then open in place, matching the explorer tree's own
    /// fallback.
    pub(crate) fn editor_target_window(&self) -> Option<window::WindowId> {
        let fw = self.focused_window();
        if self.window_is_regular(fw) {
            return Some(fw);
        }
        let leaves = self.layout().leaves();
        if let Some(last) = self.last_regular_window
            && leaves.contains(&last)
            && self.window_is_regular(last)
        {
            return Some(last);
        }
        leaves
            .into_iter()
            .find(|&win_id| self.window_is_regular(win_id))
    }

    /// Move focus to [`Self::editor_target_window`] before opening a file
    /// buffer. No-op when the focused window is already regular or when no
    /// regular window exists. Every path that opens/retargets a buffer as a
    /// side effect of a UI surface (picker select, explorer tree open) must
    /// call this first so special panes never get hijacked by file buffers.
    pub(crate) fn focus_editor_window_for_open(&mut self) {
        if self.window_is_regular(self.focused_window()) {
            return;
        }
        if let Some(target) = self.editor_target_window() {
            self.switch_focus(target);
        }
    }

    /// Temporarily take the active tab's layout, replacing it with a
    /// sentinel, so we can pass `&mut LayoutTree` to the renderer while
    /// still holding `&mut App`.
    pub fn take_layout(&mut self) -> window::LayoutTree {
        std::mem::replace(self.layout_mut(), window::LayoutTree::Leaf(usize::MAX))
    }

    /// Restore the layout after a [`take_layout`] call.
    pub fn restore_layout(&mut self, layout: window::LayoutTree) {
        *self.layout_mut() = layout;
    }

    /// Slot index for the focused window.
    pub fn focused_slot_idx(&self) -> usize {
        self.windows[self.focused_window()]
            .as_ref()
            .expect("focused_window must point to an open window")
            .slot
    }

    /// Return a shared reference to the active buffer slot.
    pub fn active(&self) -> &BufferSlot {
        &self.slots[self.focused_slot_idx()]
    }

    /// Every `WindowId` currently displaying slot `idx` (#151 Stage 2b —
    /// used to fan a per-slot update, e.g. freshly rendered syntax spans,
    /// out to every split showing the buffer, since spans live on the
    /// window's `Editor`, not the shared `Buffer`).
    pub(crate) fn windows_for_slot(&self, idx: usize) -> Vec<window::WindowId> {
        self.windows
            .iter()
            .enumerate()
            .filter_map(|(id, w)| w.as_ref().filter(|w| w.slot == idx).map(|_| id))
            .collect()
    }

    /// Return a mutable reference to the active buffer slot.
    pub fn active_mut(&mut self) -> &mut BufferSlot {
        let slot_idx = self.focused_slot_idx();
        &mut self.slots[slot_idx]
    }

    /// Shared reference to the focused window's editor (#151 Phase D). Each
    /// window owns its editor in [`window_editors`]; this resolves the
    /// focused one. Panics if absent — see [`Self::window_editor`].
    pub fn active_editor(&self) -> &Editor<View, TuiHost> {
        self.window_editor(self.focused_window())
    }

    /// Mutable reference to the focused window's editor. See [`active_editor`].
    pub fn active_editor_mut(&mut self) -> &mut Editor<View, TuiHost> {
        let fw = self.focused_window();
        self.window_editors
            .get_mut(&fw)
            .expect("window_editors must have an entry for every open window")
    }

    /// Return a shared slice of all buffer slots.
    pub fn slots(&self) -> &[BufferSlot] {
        &self.slots
    }

    /// Return a mutable slice of all buffer slots. Used by tests to set up
    /// buffer content/viewport directly. (#151 Phase D moved the renderer's
    /// per-window viewport publish onto the window editors, so this is now
    /// test-only.)
    ///
    /// The `#[allow(dead_code)]` here is NOT stale (audit D8 checked): every
    /// call site is inside a `#[cfg(test)]` module, so a plain non-test
    /// `cargo build` genuinely never calls this — unlike `active_slot_mut`,
    /// whose stale attribute audit D8 did drop.
    #[allow(dead_code)]
    pub fn slots_mut(&mut self) -> &mut [BufferSlot] {
        &mut self.slots
    }

    /// Return the slot index of the currently focused window (used by
    /// the buffer-line renderer to highlight the active buffer tab).
    pub fn active_index(&self) -> usize {
        self.focused_slot_idx()
    }
}
