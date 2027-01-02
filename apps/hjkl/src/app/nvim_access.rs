//! What the `nvim_*` RPC methods read and change in [`App`].

use std::path::PathBuf;

use super::{
    App,
    BufferSlot,
};

impl App {
    /// View ids of all regular (non-special-pane) slots, as `u64` (nvim wire
    /// format).
    pub(crate) fn nvim_buffer_ids(&self) -> Vec<u64> {
        (0..self.slots.len())
            .filter(|&idx| !self.slot_is_special(idx))
            .map(|idx| self.slots[idx].buffer_id)
            .collect()
    }

    /// View id of the currently focused slot, as `u64`.
    pub(crate) fn nvim_current_buffer_id(&self) -> u64 {
        self.active().buffer_id
    }

    /// Index into `self.slots` whose `buffer_id` matches `id`, or `None`.
    pub(crate) fn nvim_slot_index_for_buffer(&self, id: u64) -> Option<usize> {
        self.slots.iter().position(|s| s.buffer_id == id)
    }

    /// Absolute-path filename for the slot with `buffer_id == id`.
    /// Returns `""` when the slot has no filename (unnamed scratch buffer).
    pub(crate) fn nvim_buffer_name(&self, id: u64) -> Option<String> {
        let slot = self.slots.iter().find(|s| s.buffer_id == id)?;
        Some(match &slot.filename {
            None => String::new(),
            Some(p) => {
                // Try to canonicalize (resolves symlinks + relative paths);
                // fall back to whatever we have if the file doesn't exist yet.
                std::fs::canonicalize(p)
                    .unwrap_or_else(|_| {
                        if p.is_absolute() {
                            p.clone()
                        } else {
                            std::env::current_dir().map_or_else(|_| p.clone(), |cwd| cwd.join(p))
                        }
                    })
                    .display()
                    .to_string()
            }
        })
    }

    /// Set the filename for the slot with `buffer_id == id`.
    pub(crate) fn nvim_set_buffer_name(&mut self, id: u64, name: &str) {
        let Some(idx) = self.slots.iter().position(|s| s.buffer_id == id) else {
            return;
        };
        let new_path = (!name.is_empty()).then(|| PathBuf::from(name));
        self.slots[idx].filename.clone_from(&new_path);
        self.slots[idx].git_repo_present = None;
        if let Some(p) = new_path {
            self.swap_on_rename(idx, &p);
        } else {
            self.release_named_swap_on_unname(idx);
        }
    }

    /// Shared reference to the slot with the given buffer id — used by
    /// nvim-api handlers that need buffer content for a buffer id that may
    /// not be the currently-focused one (#151 Stage 2b: was "the slot-level
    /// editor"; slots no longer carry one, so callers now read/write
    /// through the `BufferSlot` document-handle accessors directly).
    pub(crate) fn nvim_slot(&self, id: u64) -> Option<&super::BufferSlot> {
        self.slots.iter().find(|s| s.buffer_id == id)
    }

    /// Mutable reference to the slot with the given buffer id.
    pub(crate) fn nvim_slot_mut(&mut self, id: u64) -> Option<&mut super::BufferSlot> {
        self.slots.iter_mut().find(|s| s.buffer_id == id)
    }

    /// `dirty_gen` of the slot's buffer the last time it was
    /// didChange-notified to the LSP (`None` = never sent). Test-only
    /// accessor (audit R2, fix 1) — `slots` is private to the `app` module,
    /// so nvim-api's own test module needs this to verify a non-focused
    /// slot got synced.
    #[cfg(test)]
    pub(crate) fn nvim_slot_last_lsp_dirty_gen(&self, id: u64) -> Option<u64> {
        self.slots
            .iter()
            .find(|s| s.buffer_id == id)
            .and_then(|s| s.last_lsp_dirty_gen)
    }

    /// First buffer id whose stored filename string contains `name` as a
    /// substring, or `None` if no slot matches. Used by `nvim_call_function`
    /// `bufnr("name")` semantics.
    pub(crate) fn nvim_buffer_id_for_name(&self, name: &str) -> Option<u64> {
        self.slots.iter().find_map(|s| {
            let fname = s.filename.as_ref()?.to_string_lossy();
            if fname.contains(name) {
                Some(s.buffer_id)
            } else {
                None
            }
        })
    }

    /// Allocate a fresh empty unnamed buffer slot (nvim_create_buf).
    /// The slot is appended but NOT switched to; returns the new buffer id.
    pub(crate) fn nvim_create_buffer(&mut self) -> u64 {
        use hjkl_buffer::View;

        let buffer_id = self.next_buffer_id;
        self.next_buffer_id += 1;
        // No editor to build here (#151 Stage 2b) — the register/marks/
        // search/change-bank Arcs and the viewport are wired onto the
        // window editor whenever this slot is first shown in a window
        // (`reconcile_window_editors` / `make_view_editor`), not here.
        let settings = self.settings_from_config();
        self.slots
            .push(BufferSlot::new(buffer_id, View::new(), settings));
        buffer_id
    }

    // ── nvim-api window accessors ─────────────────────────────────────────

    /// Window ids that belong to tab `tab_idx`, in layout-leaf order.
    /// Returns `None` when `tab_idx` is out of bounds.
    pub(crate) fn nvim_tab_window_ids(&self, tab_idx: usize) -> Option<Vec<u64>> {
        let tab = self.tabs.get(tab_idx)?;
        Some(
            tab.layout
                .leaves()
                .into_iter()
                .map(|id| id as u64)
                .collect(),
        )
    }

    /// All open window ids (index `i` where `windows[i].is_some()`), as `u64`.
    pub(crate) fn nvim_window_ids(&self) -> Vec<u64> {
        self.windows
            .iter()
            .enumerate()
            .filter_map(|(i, w)| w.as_ref().map(|_| i as u64))
            .collect()
    }

    /// The currently focused window id, as `u64`.
    pub(crate) fn nvim_current_window_id(&self) -> u64 {
        self.focused_window() as u64
    }

    /// `true` when `id` refers to an open window.
    pub(crate) fn nvim_window_is_valid(&self, id: u64) -> bool {
        self.windows.get(id as usize).is_some_and(Option::is_some)
    }

    /// View id of the slot backing window `id`, or `None` when `id` is invalid.
    pub(crate) fn nvim_window_buffer_id(&self, id: u64) -> Option<u64> {
        let slot = self.windows.get(id as usize)?.as_ref()?.slot;
        self.slots.get(slot).map(|s| s.buffer_id)
    }

    /// Focus window `id`. Returns `true` on success, `false` when `id` is invalid.
    pub(crate) fn nvim_set_focused_window_checked(&mut self, id: u64) -> bool {
        if !self.nvim_window_is_valid(id) {
            return false;
        }
        self.switch_focus(id as super::window::WindowId);
        true
    }

    /// Point window `win` at the slot whose `buffer_id == buffer_id`.
    /// Returns `true` on success; `false` when the window or buffer is invalid.
    pub(crate) fn nvim_set_window_buffer(&mut self, win: u64, buffer_id: u64) -> bool {
        // A dock or the command-line window shows only its own buffer, and no
        // other window shows theirs.
        if !self.nvim_window_is_valid(win) || self.window_is_pane(win as super::window::WindowId) {
            return false;
        }
        let Some(slot) = self
            .nvim_slot_index_for_buffer(buffer_id)
            .filter(|&idx| !self.slot_is_special(idx))
        else {
            return false;
        };
        if let Some(Some(w)) = self.windows.get_mut(win as usize) {
            w.slot = slot;
        } else {
            return false;
        }
        self.reconcile_window_editors();
        true
    }

    /// Cursor `(row, col)` for window `id` (0-based char-col), or `None` when invalid.
    pub(crate) fn nvim_window_cursor(&self, id: u64) -> Option<(usize, usize)> {
        let win_id = id as super::window::WindowId;
        if !self.nvim_window_is_valid(id) {
            return None;
        }
        let ed = self.window_editor(win_id);
        Some(ed.cursor())
    }

    /// Set cursor for window `id` to `(row, col)` (0-based char-col).
    /// Returns `true` on success, `false` when `id` is invalid.
    pub(crate) fn nvim_set_window_cursor(&mut self, id: u64, row: usize, col: usize) -> bool {
        let win_id = id as super::window::WindowId;
        if !self.nvim_window_is_valid(id) {
            return false;
        }
        self.window_editors
            .get_mut(&win_id)
            .expect("window_editors must have an entry for every open window")
            .jump_cursor(row, col);
        true
    }
}
