//! The picker overlay: opening it, its keys and what a chosen row does.

mod git;

use std::path::PathBuf;

use crate::picker_action::AppAction;

use hjkl_engine::Host;

use super::{
    App,
    Origin,
    run::Command,
};
use crate::picker_sources::{
    FileSourceWithOpen,
    RgSourceWithOpen,
};

/// Window radius (in lines) around the cursor when snapshotting a buffer
/// for the picker preview. Bounds the per-frame tree-sitter parse cost
/// so huge buffers don't stall the picker.
const BUFFER_PREVIEW_WINDOW_RADIUS: usize = 250;

/// Snapshot a window of `buf` around the cursor as a `String`, returning
/// the content, the cursor row *within that window* (0-based), and the
/// original-buffer row of the first line in the window (`window_start`).
fn snapshot_buffer_window(buf: &hjkl_buffer::View) -> (String, usize, usize) {
    let total = buf.row_count();
    // A view's cursor can lie past rows another view has since deleted.
    let cursor_row = buf.cursor().row.min(total.saturating_sub(1));
    let start = cursor_row.saturating_sub(BUFFER_PREVIEW_WINDOW_RADIUS);
    let end = (cursor_row + BUFFER_PREVIEW_WINDOW_RADIUS).min(total);
    let mut content = String::with_capacity((end - start).saturating_mul(80));
    let preview_rope = buf.rope();
    for r in start..end {
        let line = hjkl_buffer::rope_line_str(&preview_rope, r);
        content.push_str(&line);
        content.push('\n');
    }
    (content, cursor_row - start, start)
}

impl App {
    /// Open the fuzzy file picker.
    pub(crate) fn open_picker(&mut self) {
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let source = Box::new(FileSourceWithOpen::new(cwd));
        self.picker = Some(crate::picker::Picker::new(source));
    }

    /// Open the buffer picker over the currently open slots (special-pane
    /// slots excluded).
    pub(crate) fn open_buffer_picker(&mut self) {
        // Collect only regular slots for the picker so the explorer buffer /
        // bottom qf-dock buffer never appear in `:buffers` / buffer picker
        // results.
        let real_slots: Vec<&crate::app::BufferSlot> = (0..self.slots.len())
            .filter(|&idx| !self.slot_is_special(idx))
            .map(|idx| &self.slots[idx])
            .collect();
        let modified: std::collections::HashSet<u64> = (0..self.slots.len())
            .filter(|&idx| self.is_dirty(idx))
            .map(|idx| self.slots[idx].buffer_id)
            .collect();
        let source = Box::new(crate::picker::BufferSource::new(
            &real_slots,
            |s| {
                s.filename
                    .as_ref()
                    .and_then(|p| p.to_str())
                    .unwrap_or("[No Name]")
                    .to_owned()
            },
            |s| modified.contains(&s.buffer_id),
            |s| snapshot_buffer_window(s.buffer()).0,
            |s| s.filename.clone(),
            |s| snapshot_buffer_window(s.buffer()).1,
            |s| snapshot_buffer_window(s.buffer()).2,
        ));
        self.picker = Some(crate::picker::Picker::new(source));
    }

    /// Open the ripgrep content-search picker, optionally prepopulating
    /// the query with `pattern`.
    ///
    /// The source runs a grep program, so every caller is gated on the shell
    /// policy: `:rg` declares `ShellRule::ShellOut` on the command table and
    /// the grep-picker action declares it in `run.rs`.
    pub(crate) fn open_grep_picker(&mut self, pattern: Option<&str>) {
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let source = Box::new(RgSourceWithOpen::new(cwd));
        self.picker = Some(match pattern {
            Some(p) if !p.is_empty() => crate::picker::Picker::new_with_query(source, p),
            _ => crate::picker::Picker::new(source),
        });
    }

    /// Dismiss the picker and release the preview-pane parse it kept warm.
    ///
    /// Every picker teardown goes through here so the retained tree never
    /// outlives the picker that produced it.
    pub(crate) fn close_picker(&mut self) {
        self.picker = None;
        self.clear_preview_cache();
        // The code actions a closed picker listed, and the texts kept for them.
        self.pending_code_actions.clear();
        self.pending_code_actions_basis = Default::default();
    }

    /// Close the picker on the item chosen in it, then run its action, which
    /// may be one of the code actions held for it.
    fn run_picked(&mut self, action: crate::picker::PickerAction) {
        let actions = std::mem::take(&mut self.pending_code_actions);
        let basis = std::mem::take(&mut self.pending_code_actions_basis);
        self.close_picker();
        self.pending_code_actions = actions;
        self.pending_code_actions_basis = basis;
        let _ = self.run(Command::Picker(action), Origin::Internal);
    }

    /// Accept the currently highlighted picker item — same as pressing Enter.
    ///
    /// Dismisses the picker and dispatches the item's action.
    pub(crate) fn picker_accept(&mut self) {
        let event = match self.picker.as_mut() {
            Some(p) => p.accept(),
            None => return,
        };
        match event {
            crate::picker::PickerEvent::Select(action) => self.run_picked(action),
            _ => self.close_picker(),
        }
    }

    /// Open the currently focused picker row in a horizontal split.
    ///
    /// Gets the path from the focused row, dismisses the picker, then opens
    /// it with [`Self::do_split`].
    pub(crate) fn picker_open_in_split(&mut self) {
        let Some(path) = self
            .picker
            .as_ref()
            .and_then(|p| p.path_for_visible_row(p.selected))
        else {
            self.bus.warn("picker: no path for selected item");
            return;
        };
        self.close_picker();
        // Split a regular window, not a special pane (explorer/cmdline).
        self.focus_editor_window_for_open();
        self.do_split(&path.to_string_lossy());
    }

    /// Open the currently focused picker row in a vertical split.
    pub(crate) fn picker_open_in_vsplit(&mut self) {
        let Some(path) = self
            .picker
            .as_ref()
            .and_then(|p| p.path_for_visible_row(p.selected))
        else {
            self.bus.warn("picker: no path for selected item");
            return;
        };
        self.close_picker();
        // Split a regular window, not a special pane (explorer/cmdline).
        self.focus_editor_window_for_open();
        self.do_vsplit(&path.to_string_lossy());
    }

    /// Open the currently focused picker row in a new tab.
    pub(crate) fn picker_open_in_tab(&mut self) {
        let Some(path) = self
            .picker
            .as_ref()
            .and_then(|p| p.path_for_visible_row(p.selected))
        else {
            self.bus.warn("picker: no path for selected item");
            return;
        };
        self.close_picker();
        // `tabnew` creates its own fresh window, but leave the CURRENT
        // tab's focus on a regular window too so returning to this tab
        // doesn't strand focus on a hijack-prone special pane.
        self.focus_editor_window_for_open();
        self.do_tabnew(&path.to_string_lossy());
    }

    /// Copy the path of the currently focused picker row to the system clipboard.
    pub(crate) fn picker_copy_path(&mut self) {
        let Some(path) = self
            .picker
            .as_ref()
            .and_then(|p| p.path_for_visible_row(p.selected))
        else {
            self.bus.warn("picker: no path for selected item");
            return;
        };
        let s = path.to_string_lossy().to_string();
        self.active_editor_mut()
            .host_mut()
            .write_clipboard(s.clone());
        self.bus.info(format!("copied: {s}"));
    }

    pub(crate) fn handle_picker_key(&mut self, key: ttyr::event::KeyEvent) {
        let event = match self.picker.as_mut() {
            Some(p) => hjkl_picker_tui::handle_key(p, &key),
            None => return,
        };
        match event {
            crate::picker::PickerEvent::None => {}
            crate::picker::PickerEvent::Cancel => {
                self.close_picker();
            }
            crate::picker::PickerEvent::Select(action) => self.run_picked(action),
        }
    }

    pub(super) fn dispatch_picker_action(&mut self, action: crate::picker::PickerAction) {
        let boxed = match action {
            crate::picker::PickerAction::Custom(b) => b,
            crate::picker::PickerAction::None => return,
        };
        let app_action = match boxed.downcast::<AppAction>() {
            Ok(a) => *a,
            Err(_) => {
                self.bus.warn("picker: unknown action type");
                return;
            }
        };
        match app_action {
            AppAction::OpenPath(path) => {
                // Route the file to a regular editor window — picking from
                // a special pane (explorer focused) must not hijack it.
                self.focus_editor_window_for_open();
                let s = path.to_string_lossy().to_string();
                self.do_edit(&s, false);
            }
            AppAction::SwitchSlot(idx) => {
                if idx < self.slots.len() {
                    self.focus_editor_window_for_open();
                    self.switch_to(idx);
                }
            }
            AppAction::OpenPathAtLine(path, line) => {
                self.focus_editor_window_for_open();
                let s = path.to_string_lossy().to_string();
                self.do_edit(&s, false);
                // goto_line is 1-based and clamps to buffer length; the run
                // seam's trailing settle records the moved viewport.
                if line > 0 {
                    self.active_editor_mut().goto_line(line as usize);
                }
            }
            AppAction::ShowCommit(sha) => self.do_show_commit(&sha),
            AppAction::CheckoutBranch(name) => self.do_checkout_branch(&name),
            AppAction::CheckoutTag(name) => self.do_checkout_tag(&name),
            AppAction::FetchRemote(name) => self.do_fetch_remote(&name),
            AppAction::StashApply(oid) => self.do_stash_apply(oid),
            AppAction::StashPop(oid) => self.do_stash_pop(oid),
            AppAction::StashDrop(oid) => self.confirm_stash_drop(oid),
            AppAction::JumpToRowCol(row, col) => {
                self.active_editor_mut().jump_cursor(row, col);
            }
            AppAction::ApplyCodeAction(idx) => {
                // Take the action from pending_code_actions by index.
                if idx < self.pending_code_actions.len() {
                    let action = self.pending_code_actions.remove(idx);
                    self.pending_code_actions.clear();
                    let basis = std::mem::take(&mut self.pending_code_actions_basis);
                    self.apply_code_action_or_command(action, &basis);
                } else {
                    self.bus.error("E: code action index out of range");
                }
            }
            AppAction::AnvilInstall(name) => {
                self.anvil_install(&name);
            }
            AppAction::AnvilNoOp(_name) => {
                // Tool already installed — no-op from picker <CR>.
                // TODO: could show the install log popup here.
            }
        }
    }

    /// Open the anvil tool picker.
    pub(crate) fn open_anvil_picker(&mut self) {
        let Some(registry) = self.anvil_registry.as_ref() else {
            self.bus.error("anvil: registry not available");
            return;
        };
        let source = Box::new(crate::picker_sources::AnvilPickerSource::from_registry(
            registry,
        ));
        self.picker = Some(crate::picker::Picker::new(source));
    }
}
