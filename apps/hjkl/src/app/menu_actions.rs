//! What the context menu does: its keys, actions and clipboard commands.

use super::{
    App,
    Origin,
    run,
};
use hjkl_engine::Host;
use hjkl_vim::VimEditorExt;

impl App {
    // ── Context menu keyboard dispatch (Phase 2, Round A) ────────────────

    /// Handle a keypress while the context menu is open.
    ///
    /// Returns `true` if the key was consumed by the menu (caller should
    /// `continue` the event loop). Returns `false` when the key is not a
    /// menu-nav key — caller should then dismiss the menu and fall through
    /// to normal dispatch.
    pub(crate) fn handle_context_menu_key(&mut self, key: ttyr::event::KeyEvent) -> bool {
        use ttyr::event::KeyCode;
        match key.key {
            // Navigation.
            KeyCode::Up | KeyCode::Char('k') => {
                if let Some(ref mut m) = self.context_menu {
                    m.move_up();
                }
                true
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if let Some(ref mut m) = self.context_menu {
                    m.move_down();
                }
                true
            }
            // Confirm.
            KeyCode::Enter => {
                let action = self.context_menu.as_ref().and_then(|m| m.selected_action());
                self.context_menu = None;
                if let Some(act) = action {
                    self.invoke_menu_action(act);
                }
                true
            }
            // Dismiss.
            KeyCode::Esc => {
                self.context_menu = None;
                true
            }
            // Any other key: caller dismisses and falls through.
            _ => false,
        }
    }

    /// Execute a [`crate::menu::MenuAction`] selected from the context menu.
    ///
    /// The action runs through [`Self::run`] as an `Internal` command, so it
    /// shares the action needs check and the deferred settle; the event loop
    /// flushes the recompute before the next draw.
    pub(crate) fn invoke_menu_action(&mut self, action: crate::menu::MenuAction) {
        // Dispatch through the exhaustive `MenuActionKind` view so no `_ => {}`
        // wildcard is needed despite `MenuAction` being `#[non_exhaustive]`.
        action.dispatch(|kind| {
            let _ = self.run(run::Command::Menu(kind), Origin::Internal);
        });
    }

    // ── Menu clipboard actions (Phase 2, Round A) ─────────────────────────

    /// Right-click Copy action.
    ///
    /// If a visual selection is active, yank the selection into the unnamed
    /// register (which the engine already mirrors to the system clipboard via
    /// `Host::write_clipboard`). If no selection is active, yank the current
    /// line (same as `yy` / `Y` line-yank semantics).
    pub(crate) fn menu_copy(&mut self) {
        use hjkl_engine::{
            RangeKind,
            VimMode,
        };
        let vim_mode = self.active_editor().vim_mode();
        match vim_mode {
            VimMode::VisualBlock => {
                if let Some((top_row, bot_row, left_col, right_col)) =
                    self.active_editor().block_highlight()
                {
                    self.active_editor_mut()
                        .yank_block(top_row, bot_row, left_col, right_col, '"');
                }
            }
            VimMode::Visual => {
                if let Some((start, end)) = self.active_editor().char_highlight() {
                    let (from, to, kind) =
                        hjkl_vim::charwise_visual_range(self.active_editor(), start, end);
                    self.active_editor_mut().yank_range(from, to, kind, '"');
                }
            }
            VimMode::VisualLine => {
                if let Some((top_row, bot_row)) = self.active_editor().line_highlight() {
                    self.active_editor_mut().yank_range(
                        (top_row, 0),
                        (bot_row, usize::MAX),
                        RangeKind::Linewise,
                        '"',
                    );
                }
            }
            _ => {
                // No selection — yank current line (yy semantics).
                self.active_editor_mut().yank_to_eol(1);
            }
        }
        self.sync_after_engine_mutation();
    }

    /// Right-click Cut action.
    ///
    /// Identical to [`menu_copy`] but also deletes the yanked region.
    /// On a visual selection this calls the appropriate `delete_range` /
    /// `delete_block` path. Without a selection it yanks and deletes the
    /// current line (`dd` semantics).
    pub(crate) fn menu_cut(&mut self) {
        use hjkl_engine::{
            RangeKind,
            VimMode,
        };
        let vim_mode = self.active_editor().vim_mode();
        match vim_mode {
            VimMode::VisualBlock => {
                if let Some((top_row, bot_row, left_col, right_col)) =
                    self.active_editor().block_highlight()
                {
                    self.active_editor_mut()
                        .delete_block(top_row, bot_row, left_col, right_col, '"');
                    self.exit_visual_mode();
                }
            }
            VimMode::Visual => {
                if let Some((start, end)) = self.active_editor().char_highlight() {
                    let (from, to, kind) =
                        hjkl_vim::charwise_visual_range(self.active_editor(), start, end);
                    self.active_editor_mut().delete_range(from, to, kind, '"');
                    self.exit_visual_mode();
                }
            }
            VimMode::VisualLine => {
                if let Some((top_row, bot_row)) = self.active_editor().line_highlight() {
                    self.active_editor_mut().delete_range(
                        (top_row, 0),
                        (bot_row, usize::MAX),
                        RangeKind::Linewise,
                        '"',
                    );
                    self.exit_visual_mode();
                }
            }
            _ => {
                // No selection — delete current line (dd semantics):
                // yank_to_eol then delete_to_eol is not quite right for full-line;
                // use the engine's delete_range for the full current row.
                let (row, _) = self.active_editor().cursor();
                self.active_editor_mut().delete_range(
                    (row, 0),
                    (row, usize::MAX),
                    hjkl_engine::RangeKind::Linewise,
                    '"',
                );
            }
        }
        self.sync_after_engine_mutation();
    }

    /// Right-click Paste action.
    ///
    /// Reads the system clipboard into the unnamed register (so the engine's
    /// `p` command sees fresh content) and then performs a `paste_after`.
    pub(crate) fn menu_paste(&mut self) {
        // Pull from system clipboard → unnamed register so paste_after uses it.
        if let Some(text) = self.active_editor_mut().host_mut().read_clipboard() {
            self.active_editor_mut().set_yank(text);
        }
        self.active_editor_mut().paste_after(1);
        self.sync_after_engine_mutation();
    }
}
