//! Opening a new split window.

use std::path::Path;

use super::super::App;

impl App {
    /// `:sp [file]` / `:split [file]` — open a horizontal split.
    ///
    /// With no argument: duplicates the current window (same slot, same
    /// scroll).  With a filename: opens a new slot in the upper half.
    pub(crate) fn do_split(&mut self, arg: &str) {
        self.open_split(Path::new(arg));
    }

    /// [`Self::do_split`] for a path taken as it is: nothing in it is parsed or
    /// expanded. An empty one duplicates the current window.
    pub(crate) fn open_split(&mut self, file: &Path) {
        use crate::app::window::{
            LayoutTree,
            SplitDir,
            Window,
        };
        // Splitting a dock would put a file buffer inside the explorer's or
        // the quickfix window's fixed column/row, at the dock's size — vim
        // doesn't let `:sp` land there either. Reroute to a regular window
        // first, same as buffer-open paths already do.
        self.focus_editor_window_for_open();
        let focused = self.focused_window();
        let cur_slot = self.windows[focused]
            .as_ref()
            .expect("focused_window open")
            .slot;
        // Inherit the source window's scroll from its own editor (#151 Phase D).
        let (top_row, top_col) = self.window_scroll(focused);
        let (cursor_row, cursor_col) = self.active_editor().cursor();

        let new_slot = if file.as_os_str().is_empty() {
            // Duplicate — same slot.
            cur_slot
        } else {
            match self.open_new_slot(file.to_path_buf()) {
                Ok(idx) => idx,
                Err(msg) => {
                    self.bus.error(msg);
                    return;
                }
            }
        };

        let new_win_id = self.next_window_id;
        self.next_window_id += 1;
        self.windows.push(Some(Window::new(new_slot)));
        self.reconcile_window_editors();
        self.seed_window_editor(new_win_id, cursor_row, cursor_col, top_row, top_col);
        // Inherit the source window's fold state on a same-slot duplicate
        // (vim default). A split onto a different file starts fresh.
        if new_slot == cur_slot
            && let Some(folds) = self.window_folds.get(&focused).cloned()
        {
            self.window_folds.insert(new_win_id, folds);
        }
        // Replace the focused leaf with a horizontal split:
        // new window on top (a), existing window below (b).
        self.layout_mut()
            .replace_leaf(focused, move |id| LayoutTree::Split {
                dir: SplitDir::Horizontal,
                ratio: 0.5,
                fixed: None,
                a: Box::new(LayoutTree::Leaf(new_win_id)),
                b: Box::new(LayoutTree::Leaf(id)),
                last_rect: None,
            });
        self.set_focused_window(new_win_id);
        let outcome = if !file.as_os_str().is_empty() {
            self.check_and_arm_opened_slot(new_slot)
        } else {
            super::super::recovery::RecoveryOutcome::None
        };
        if !matches!(
            outcome,
            super::super::recovery::RecoveryOutcome::Prompted
                | super::super::recovery::RecoveryOutcome::LiveLocked
        ) {
            self.bus.info("split");
        }
    }

    /// `:vsp [file]` / `:vsplit [file]` — open a vertical split.
    ///
    /// With no argument: duplicates the current window (same slot, same
    /// scroll).  With a filename: opens a new slot in the left half.
    /// New window goes on the left (vim convention).
    pub(crate) fn do_vsplit(&mut self, arg: &str) {
        self.open_vsplit(Path::new(arg));
    }

    /// [`Self::do_vsplit`] for a path taken as it is: nothing in it is parsed or
    /// expanded. An empty one duplicates the current window.
    pub(crate) fn open_vsplit(&mut self, file: &Path) {
        use crate::app::window::{
            LayoutTree,
            SplitDir,
            Window,
        };
        // See `open_split`: reroute off a dock before splitting (#63 Phase A).
        self.focus_editor_window_for_open();
        let focused = self.focused_window();
        let cur_slot = self.windows[focused]
            .as_ref()
            .expect("focused_window open")
            .slot;
        // Inherit the source window's scroll from its own editor (#151 Phase D).
        let (top_row, top_col) = self.window_scroll(focused);
        let (cursor_row, cursor_col) = self.active_editor().cursor();

        let new_slot = if file.as_os_str().is_empty() {
            // Duplicate — same slot.
            cur_slot
        } else {
            match self.open_new_slot(file.to_path_buf()) {
                Ok(idx) => idx,
                Err(msg) => {
                    self.bus.error(msg);
                    return;
                }
            }
        };

        let new_win_id = self.next_window_id;
        self.next_window_id += 1;
        self.windows.push(Some(Window::new(new_slot)));
        self.reconcile_window_editors();
        self.seed_window_editor(new_win_id, cursor_row, cursor_col, top_row, top_col);
        // Inherit the source window's fold state on a same-slot duplicate
        // (vim default). A split onto a different file starts fresh.
        if new_slot == cur_slot
            && let Some(folds) = self.window_folds.get(&focused).cloned()
        {
            self.window_folds.insert(new_win_id, folds);
        }
        // Replace the focused leaf with a vertical split:
        // new window on the left (a), existing window on the right (b).
        self.layout_mut()
            .replace_leaf(focused, move |id| LayoutTree::Split {
                dir: SplitDir::Vertical,
                ratio: 0.5,
                fixed: None,
                a: Box::new(LayoutTree::Leaf(new_win_id)),
                b: Box::new(LayoutTree::Leaf(id)),
                last_rect: None,
            });
        self.set_focused_window(new_win_id);
        let outcome = if !file.as_os_str().is_empty() {
            self.check_and_arm_opened_slot(new_slot)
        } else {
            super::super::recovery::RecoveryOutcome::None
        };
        if !matches!(
            outcome,
            super::super::recovery::RecoveryOutcome::Prompted
                | super::super::recovery::RecoveryOutcome::LiveLocked
        ) {
            self.bus.info("vsplit");
        }
    }

    /// `:vnew` — open a vertical split with a fresh empty unnamed buffer.
    pub(crate) fn do_vnew(&mut self) {
        use crate::app::window::{
            LayoutTree,
            SplitDir,
            Window,
        };
        // See `open_split`: reroute off a dock before splitting (#63 Phase A).
        self.focus_editor_window_for_open();
        let focused = self.focused_window();
        // Inherit the source window's scroll from its own editor (#151 Phase D).
        let (top_row, top_col) = self.window_scroll(focused);

        // Create a fresh empty unnamed slot. No editor built here (#151
        // Stage 2b — see `build_slot`'s doc): bank wiring and viewport
        // sizing happen on the window editor via `reconcile_window_editors`
        // / `make_view_editor` below, and `seed_window_editor` places the
        // real cursor/scroll.
        use hjkl_buffer::View;

        let new_slot_idx = {
            let buffer_id = self.next_buffer_id;
            self.next_buffer_id += 1;
            let slot =
                super::super::BufferSlot::new(buffer_id, View::new(), self.settings_from_config());
            self.slots.push(slot);
            self.slots.len() - 1
        };

        let new_win_id = self.next_window_id;
        self.next_window_id += 1;
        self.windows.push(Some(Window::new(new_slot_idx)));
        self.reconcile_window_editors();
        self.seed_window_editor(new_win_id, 0, 0, top_row, top_col);
        // New window on the left (a), existing on the right (b).
        self.layout_mut()
            .replace_leaf(focused, move |id| LayoutTree::Split {
                dir: SplitDir::Vertical,
                ratio: 0.5,
                fixed: None,
                a: Box::new(LayoutTree::Leaf(new_win_id)),
                b: Box::new(LayoutTree::Leaf(id)),
                last_rect: None,
            });
        self.set_focused_window(new_win_id);
        self.bus.info("vnew");
    }

    /// `:new` — open a horizontal split with a fresh empty unnamed buffer.
    ///
    /// New window appears on top (a), existing window stays below (b).
    pub(crate) fn do_new(&mut self) {
        use crate::app::window::{
            LayoutTree,
            SplitDir,
            Window,
        };
        // See `open_split`: reroute off a dock before splitting (#63 Phase A).
        self.focus_editor_window_for_open();
        let focused = self.focused_window();
        // Inherit the source window's scroll from its own editor (#151 Phase D).
        let (top_row, top_col) = self.window_scroll(focused);

        // Create a fresh empty unnamed slot. No editor built here (#151
        // Stage 2b — see `do_vnew` / `build_slot`'s doc).
        use hjkl_buffer::View;

        let new_slot_idx = {
            let buffer_id = self.next_buffer_id;
            self.next_buffer_id += 1;
            let slot =
                super::super::BufferSlot::new(buffer_id, View::new(), self.settings_from_config());
            self.slots.push(slot);
            self.slots.len() - 1
        };

        let new_win_id = self.next_window_id;
        self.next_window_id += 1;
        self.windows.push(Some(Window::new(new_slot_idx)));
        self.reconcile_window_editors();
        self.seed_window_editor(new_win_id, 0, 0, top_row, top_col);
        // New window on top (a), existing window below (b).
        self.layout_mut()
            .replace_leaf(focused, move |id| LayoutTree::Split {
                dir: SplitDir::Horizontal,
                ratio: 0.5,
                fixed: None,
                a: Box::new(LayoutTree::Leaf(new_win_id)),
                b: Box::new(LayoutTree::Leaf(id)),
                last_rect: None,
            });
        self.set_focused_window(new_win_id);
        self.bus.info("new");
    }
}
