//! The checks a command makes before it may run.

use super::super::App;

impl App {
    /// Returns `true`, having reported why, when the active buffer's name is
    /// one [`Self::resolve_read_path`] refuses. For commands the user runs;
    /// background readers take [`Self::slot_read_path`] and stay silent.
    pub(crate) fn refuse_unreadable_name(&mut self) -> bool {
        let Some(name) = self.active().filename.clone() else {
            return false;
        };
        match self.resolve_read_path(&name) {
            Ok(_) => false,
            Err(msg) => {
                self.bus.error(msg);
                true
            }
        }
    }

    /// Returns `true`, having reported the refusal, when this process may not
    /// start others ([`hjkl_engine::policy::shell_disabled()`]).
    pub(crate) fn refuse_without_shell(&mut self) -> bool {
        if !hjkl_engine::policy::shell_disabled() {
            return false;
        }
        self.bus
            .error(super::super::command_table::SHELL_OUT_DISABLED);
        true
    }

    /// Returns `true`, having reported the `E:`-prefixed refusal, when this
    /// process may not start others
    /// ([`hjkl_engine::policy::shell_disabled()`]) and the command prints the
    /// shell-policy message (`:Anvil`).
    pub(crate) fn refuse_shell_commands(&mut self) -> bool {
        if !hjkl_engine::policy::shell_disabled() {
            return false;
        }
        self.bus.error(format!(
            "E: {}",
            super::super::command_table::SHELL_COMMANDS_DISABLED
        ));
        true
    }

    /// Returns `true`, having reported E21 before any mutation, when the active
    /// buffer cannot be edited: `'modifiable'` is off, or the read-only blame
    /// view is active. Mirrors the engine's edit refusal
    /// (`Editor::unmodifiable_reason`), which carries the same texts.
    pub(crate) fn refuse_unmodifiable(&mut self) -> bool {
        let Some(msg) = self.active_editor().unmodifiable_reason() else {
            return false;
        };
        self.bus.error(msg);
        true
    }
}
