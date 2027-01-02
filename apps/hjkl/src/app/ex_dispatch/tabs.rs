//! The tab page commands.

use hjkl_info_popup::InfoPopup;
use std::path::Path;

use super::super::App;

impl App {
    // ─── Phase 2 Tab helpers ──────────────────────────────────────────────────

    /// `:tabfirst` / `:tabrewind` / `:tabr` — jump to the first tab.
    pub(crate) fn do_tabfirst(&mut self) {
        if self.active_tab == 0 {
            let m = self.tabs.len();
            self.bus.info(format!("tab 1/{m}"));
            return;
        }
        self.switch_tab(0);
        let m = self.tabs.len();
        self.bus.info(format!("tab 1/{m}"));
    }

    /// `:tablast` — jump to the last tab.
    pub(crate) fn do_tablast(&mut self) {
        let last = self.tabs.len() - 1;
        if self.active_tab == last {
            let m = self.tabs.len();
            self.bus.info(format!("tab {m}/{m}"));
            return;
        }
        self.switch_tab(last);
        let m = self.tabs.len();
        self.bus.info(format!("tab {m}/{m}"));
    }

    /// `:tabonly` / `:tabo` — close all tabs except the current one.
    pub(crate) fn do_tabonly(&mut self) {
        if self.tabs.len() <= 1 {
            self.bus.info("tabonly");
            return;
        }
        // Dispose each closing tab's docks first: a dock owns a scratch slot
        // that the plain window drop below would leak (#63 Phase 3).
        for i in 0..self.tabs.len() {
            if i != self.active_tab {
                self.dispose_tab_panes(i);
            }
        }
        // Collect window ids from all tabs except the active one and drop them.
        for i in 0..self.tabs.len() {
            if i == self.active_tab {
                continue;
            }
            for wid in self.tabs[i].layout.leaves() {
                self.windows[wid] = None;
                self.window_folds.remove(&wid);
            }
        }

        // Keep only the active tab.
        let active_tab = self.tabs[self.active_tab].clone();
        self.tabs = vec![active_tab];
        self.active_tab = 0;
        // Drop window_editors entries for the windows just closed above —
        // otherwise their dead ids keep pinning the old slots' rope Arcs.
        self.reconcile_window_editors();

        self.bus.info("tabonly");
    }

    /// Close all tabs whose index is strictly greater than `active_tab`.
    ///
    /// After this call `self.tabs.len() == self.active_tab + 1`. No-op when
    /// the active tab is already the last one.
    pub(crate) fn close_tabs_to_right(&mut self) {
        let active = self.active_tab;
        if active + 1 >= self.tabs.len() {
            // Already the last tab — nothing to close.
            return;
        }
        // Drop window slots for every tab that lives to the right, docks
        // (and their scratch slots) first.
        for i in (active + 1)..self.tabs.len() {
            self.dispose_tab_panes(i);
        }
        for i in (active + 1)..self.tabs.len() {
            for wid in self.tabs[i].layout.leaves() {
                self.windows[wid] = None;
                self.window_folds.remove(&wid);
            }
        }
        self.tabs.truncate(active + 1);
        // active_tab index is unchanged; it still points to the same tab.
        // Drop window_editors entries for the windows just closed above —
        // otherwise their dead ids keep pinning the old slots' rope Arcs.
        self.reconcile_window_editors();
    }

    /// Close all tabs whose index is strictly less than `active_tab`.
    ///
    /// After this call `self.tabs.len() == self.tabs.len() - active_tab`
    /// and `active_tab == 0`. No-op when the active tab is already the first.
    pub(crate) fn close_tabs_to_left(&mut self) {
        let active = self.active_tab;
        if active == 0 {
            // Already the first tab — nothing to close.
            return;
        }
        // Drop window slots for every tab that lives to the left, docks
        // (and their scratch slots) first.
        for i in 0..active {
            self.dispose_tab_panes(i);
        }
        for i in 0..active {
            for wid in self.tabs[i].layout.leaves() {
                self.windows[wid] = None;
                self.window_folds.remove(&wid);
            }
        }
        // Drain the prefix, shifting remaining tabs to the front.
        self.tabs.drain(0..active);
        self.active_tab = 0;
        // Drop window_editors entries for the windows just closed above —
        // otherwise their dead ids keep pinning the old slots' rope Arcs.
        self.reconcile_window_editors();
    }

    /// `:tabmove [N|+N|-N]` — reorder tabs.
    ///
    /// No arg → move to end. `N` → absolute 0-based position. `+N`/`-N` →
    /// relative. Out-of-range positions are clamped silently.
    pub(crate) fn do_tabmove(&mut self, arg: &str) {
        let len = self.tabs.len();
        let target = if arg.is_empty() {
            // No arg: move to end.
            len - 1
        } else if let Some(rest) = arg.strip_prefix('+') {
            let delta: usize = rest.trim().parse().unwrap_or(0);
            (self.active_tab + delta).min(len - 1)
        } else if let Some(rest) = arg.strip_prefix('-') {
            let delta: usize = rest.trim().parse().unwrap_or(0);
            self.active_tab.saturating_sub(delta)
        } else {
            let pos: usize = arg.trim().parse().unwrap_or(self.active_tab);
            pos.min(len - 1)
        };

        if target == self.active_tab {
            self.bus.info("tabmove");
            return;
        }

        let tab = self.tabs.remove(self.active_tab);
        self.tabs.insert(target, tab);
        self.active_tab = target;
        self.bus.info("tabmove");
    }

    /// `:tabs` — show an info popup listing all tabs with their active buffer
    /// name. The `>` marker indicates the active tab.
    pub(crate) fn do_tabs(&mut self) {
        let mut lines: Vec<String> = Vec::new();
        for (i, tab) in self.tabs.iter().enumerate() {
            let label = format!("Tab page {}", i + 1);
            lines.push(label);
            // The name of the focused window's buffer.
            let name = if let Some(win) = self.windows[tab.focused_window].as_ref() {
                let slot = &self.slots[win.slot];
                slot.filename
                    .as_ref()
                    .and_then(|p| p.file_name())
                    .and_then(|n| n.to_str())
                    .map_or_else(|| "[No Name]".to_string(), |s| s.to_string())
            } else {
                "[No Name]".to_string()
            };
            let marker = if i == self.active_tab { '>' } else { ' ' };
            lines.push(format!("{marker} {name}"));
        }
        self.info_popup = Some(InfoPopup::new("tabs", lines.join("\n")));
    }

    // ─── Tab helpers ─────────────────────────────────────────────────────────

    /// `:tabnew [file]` / `:tabedit [file]` / `:tabe [file]`
    ///
    /// Open a new tab. With a file argument: load the file into a new slot.
    /// Without: open an empty unnamed buffer. The new tab gets its own layout
    /// and focused window; windows and slots are shared globally.
    pub(crate) fn do_tabnew(&mut self, arg: &str) {
        self.open_tab(Path::new(arg));
    }

    /// [`Self::do_tabnew`] for a path taken as it is: nothing in it is parsed
    /// or expanded. An empty one opens an unnamed buffer.
    pub(crate) fn open_tab(&mut self, file: &Path) {
        use crate::app::window::{
            LayoutTree,
            Tab,
            Window,
        };
        use hjkl_buffer::View;

        // Save current tab's viewport state before switching.
        self.sync_viewport_from_editor();

        // Determine the slot for the new tab.
        let new_slot_idx = if file.as_os_str().is_empty() {
            // Empty scratch buffer. No editor built here (#151 Stage 2b —
            // see `do_vnew` / `build_slot`'s doc).
            let buffer_id = self.next_buffer_id;
            self.next_buffer_id += 1;
            let slot =
                super::super::BufferSlot::new(buffer_id, View::new(), self.settings_from_config());
            self.slots.push(slot);
            self.slots.len() - 1
        } else {
            match self.open_new_slot(file.to_path_buf()) {
                Ok(idx) => idx,
                Err(msg) => {
                    self.bus.error(msg);
                    return;
                }
            }
        };

        // Allocate a new window for the new tab.
        let new_win_id = self.next_window_id;
        self.next_window_id += 1;
        self.windows.push(Some(Window::new(new_slot_idx)));

        // Push the new tab and switch to it.
        self.tabs
            .push(Tab::new(LayoutTree::Leaf(new_win_id), new_win_id));
        self.active_tab = self.tabs.len() - 1;

        // Build the new window's editor (#151 Stage 2b — previously implicit:
        // `active_editor_mut()` fell back to the now-removed slot bridge
        // editor when `window_editors` had no entry yet; there is no such
        // fallback anymore, so this must run before `sync_viewport_to_editor`
        // below touches `active_editor_mut()`).
        self.reconcile_window_editors();

        // Sync viewport for the new tab's editor.
        self.sync_viewport_to_editor();
        let outcome = if !file.as_os_str().is_empty() {
            self.check_and_arm_opened_slot(new_slot_idx)
        } else {
            super::super::recovery::RecoveryOutcome::None
        };
        if !matches!(
            outcome,
            super::super::recovery::RecoveryOutcome::Prompted
                | super::super::recovery::RecoveryOutcome::LiveLocked
        ) {
            self.bus.info("tabnew");
        }
    }

    /// `:tabnext` / `:tabn` — cycle to the next tab (wraps).
    pub(crate) fn do_tabnext(&mut self) {
        if self.tabs.len() <= 1 {
            self.bus.warn("only one tab");
            return;
        }
        let new_tab = (self.active_tab + 1) % self.tabs.len();
        self.switch_tab(new_tab);
        let n = self.active_tab + 1;
        let m = self.tabs.len();
        self.bus.info(format!("tab {n}/{m}"));
    }

    /// `:tabprev` / `:tabp` / `:tabN` — cycle to the previous tab (wraps).
    pub(crate) fn do_tabprev(&mut self) {
        if self.tabs.len() <= 1 {
            self.bus.warn("only one tab");
            return;
        }
        let new_tab = (self.active_tab + self.tabs.len() - 1) % self.tabs.len();
        self.switch_tab(new_tab);
        let n = self.active_tab + 1;
        let m = self.tabs.len();
        self.bus.info(format!("tab {n}/{m}"));
    }

    /// `:tabclose` / `:tabc` — close the current tab.
    ///
    /// Refuses when only one tab remains (E444). On success, drops all windows
    /// that belonged exclusively to this tab and adjusts `active_tab`.
    pub(crate) fn do_tabclose(&mut self) {
        if self.tabs.len() <= 1 {
            self.bus.error("E444: Cannot close last tab");
            return;
        }
        // Dispose the closing tab's docks first — the plain window drop below
        // would leak their scratch slots (#63 Phase 3).
        self.dispose_tab_panes(self.active_tab);
        // Collect window ids in the closing tab.
        let closing_leaves = self.tabs[self.active_tab].layout.leaves();
        // Drop those windows.
        for wid in closing_leaves {
            self.windows[wid] = None;
            self.window_folds.remove(&wid);
        }

        // Remove the tab.
        self.tabs.remove(self.active_tab);

        // Adjust active_tab: clamp to last if we were at the end.
        if self.active_tab >= self.tabs.len() {
            self.active_tab = self.tabs.len() - 1;
        }

        // Drop window_editors entries for the windows just closed above —
        // otherwise their dead ids keep pinning the old slots' rope Arcs.
        self.reconcile_window_editors();
        // Restore the new active tab's cursor/scroll into the editor.
        self.sync_viewport_to_editor();
        let n = self.active_tab + 1;
        let m = self.tabs.len();
        self.bus.info(format!("tab {n}/{m}"));
    }
}
