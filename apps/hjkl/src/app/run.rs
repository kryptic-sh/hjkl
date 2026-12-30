//! The command seam: every ex line, key action and picker action runs
//! through [`App::run`].
//!
//! `run` takes a [`Command`] and the [`Origin`] that asked for it, executes
//! it, settles and reports an [`Outcome`]:
//!
//!   - [`Command::Ex`] runs here: `run_ex` captures the bus, records typed
//!     history, executes through the ex dispatcher, settles and builds the
//!     outcome.
//!   - [`Command::Action`] runs the app-action table through
//!     [`App::run_action`], which captures, settles deferred and reports.
//!   - [`Command::Picker`] runs a picker action through
//!     [`App::run_picker_action`], which does the same for the picker path.
//!
//! [`App::format_or_auto_indent`] lives here too: the shared way the `=`
//! family runs the external formatter or its fallback.

use crate::keymap_actions::AppAction;
use crate::picker::PickerAction;

use super::{
    App,
    BusMark,
    IndentFlash,
    Origin,
    Outcome,
};

/// A unit of work [`App::run`] accepts.
pub enum Command<'a> {
    /// An ex command line (without the leading `:`).
    Ex(&'a str),
    /// A key action with its repeat count.
    Action {
        /// The action to run.
        action: AppAction,
        /// The requested repeat count; clamped to at least one.
        count: usize,
    },
    /// A picker action picked from a picker overlay.
    Picker(PickerAction),
}

impl App {
    /// The one way to run a command: execute it and report what it produced.
    pub(crate) fn run(&mut self, command: Command<'_>, origin: Origin) -> Outcome {
        match command {
            Command::Ex(cmd) => self.run_ex(cmd, origin),
            Command::Action { action, count } => self.run_action(action, count, origin),
            Command::Picker(action) => self.run_picker_action(action, origin),
        }
    }

    /// Execute an ex command line for `origin` and settle.
    ///
    /// Only an origin whose [`Origin::records_history`] is true (typed
    /// commands) records `last_ex_command` (the `@:` target), the `":`
    /// register and the ex history; an empty command records nothing. The
    /// returned [`Outcome`] reports the messages the command pushed, its
    /// error and whether it asked to exit; the bus itself is left untouched.
    fn run_ex(&mut self, cmd: &str, origin: Origin) -> Outcome {
        let mark = BusMark::take(&self.bus);
        let was_exit = self.exit_requested;
        let raw = cmd.trim();
        if !raw.is_empty() && origin.records_history() {
            // Capture for `@:` repeat (Phase 5d, kryptic-sh/hjkl#71).
            // Vim captures every typed command including errored ones; match
            // that. The literal user text is stored; replay re-runs through
            // `run` with a non-typed origin, so it does not record again.
            self.last_ex_command = Some(raw.to_string());
            self.registers
                .lock()
                .unwrap()
                .set_last_command(Some(raw.to_string()));
            // Phase 1 (#37): push to ex history ring.
            let raw_owned = raw.to_string();
            Self::push_history(&mut self.ex_history, &raw_owned);
        }
        self.dispatch_ex_inner(cmd, origin);
        self.settle();
        Outcome::capture(&self.bus, mark, !was_exit && self.exit_requested)
    }

    /// Run one key action with `origin`, settle and report what it pushed.
    ///
    /// Settling is deferred ([`Self::settle_deferred`]) so a burst of actions
    /// in one event-loop tick collapses into a single syntax recompute; the
    /// event loop flushes `pending_recompute` before drawing. An action whose
    /// own arm settles synchronously (via `sync_after_engine_mutation`) has
    /// already recorded the view, so the trailing deferred settle finds
    /// nothing new to queue.
    ///
    /// `origin` is carried for the prompt policy, which is not decided yet;
    /// an action records no history.
    pub(crate) fn run_action(
        &mut self,
        action: AppAction,
        count: usize,
        origin: Origin,
    ) -> Outcome {
        let _ = origin;
        let mark = BusMark::take(&self.bus);
        let was_exit = self.exit_requested;
        self.dispatch_action_table(action, count.max(1));
        self.settle_deferred();
        Outcome::capture(&self.bus, mark, !was_exit && self.exit_requested)
    }

    /// Run one picker action with `origin`, settle deferred and report what it
    /// pushed.
    ///
    /// Settling is deferred for the same reason as [`Self::run_action`]: the
    /// event loop flushes `pending_recompute` before drawing, and an arm whose
    /// own work already settled synchronously leaves nothing new to queue.
    ///
    /// `origin` is carried for the prompt policy, which is not decided yet;
    /// a picker action records no history.
    fn run_picker_action(&mut self, action: PickerAction, origin: Origin) -> Outcome {
        let _ = origin;
        let mark = BusMark::take(&self.bus);
        let was_exit = self.exit_requested;
        self.dispatch_picker_action(action);
        self.settle_deferred();
        Outcome::capture(&self.bus, mark, !was_exit && self.exit_requested)
    }

    /// Run the external formatter for `range`, or `fallback` when no
    /// formatter handled it. A fallback indent edit arms the indent flash.
    ///
    /// Refuses with E21 on a buffer that cannot be edited (`'modifiable'` is
    /// off or the read-only blame view shows it), leaving the buffer alone.
    /// Returns `true` when a formatter job was submitted.
    pub(crate) fn format_or_auto_indent(
        &mut self,
        range: Option<hjkl_mangler::RangeSpec>,
        fallback: impl FnOnce(&mut Self),
    ) -> bool {
        if let Some(reason) = self.slot_unmodifiable_reason(self.focused_slot_idx()) {
            self.bus.error(reason);
            return false;
        }
        if self.submit_external_format(range) {
            return true;
        }
        fallback(self);
        if let Some((top, bot)) = self.active_editor_mut().take_last_indent_range() {
            self.indent_flash = Some(IndentFlash {
                top,
                bot,
                started_at: std::time::Instant::now(),
            });
        }
        false
    }
}
