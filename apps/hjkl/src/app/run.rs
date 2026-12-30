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
//!     [`App::run_action`], which captures, settles deferred and reports;
//!     an action the editor cannot run is refused by its needs first.
//!   - [`Command::Picker`] runs a picker action through
//!     [`App::run_picker_action`], which does the same for the picker path.
//!   - [`Command::Menu`] runs a context-menu action through
//!     [`App::run_menu_action`]: kinds that are also a key action share
//!     [`App::run_action`], the rest settle deferred in the same envelope.
//!
//! [`App::format_or_auto_indent`] lives here too: the shared way the `=`
//! family runs the external formatter or its fallback.

use crate::keymap_actions::AppAction;
use crate::menu::MenuActionKind;
use crate::picker::PickerAction;

use super::command_table::{
    Needs,
    ShellRule,
    SpecialRule,
};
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
    /// A context-menu action picked from a menu.
    Menu(MenuActionKind),
}

/// What an action needs from the editor before [`App::run_action`] may
/// dispatch it.
///
/// The same [`Needs`] the command table declares, checked with the same
/// [`Needs::refuse`] messages: an action gated here carries no second guard
/// in its handler. Only `shell`, `file` and `special` are set; no
/// unsaved-changes need is expressed here yet (actions such as `QuitOrClose`
/// keep that logic, and actions that read the buffer file by name but are not
/// gated here, such as `GitFileHistory`, keep their own guard).
fn action_needs(action: &AppAction) -> Needs {
    match action {
        // The grep picker's source runs a grep program.
        AppAction::OpenGrepPicker => Needs {
            shell: ShellRule::ShellOut,
            ..Needs::NONE
        },
        // `:only`'s handler refuses the command-line window through the table's
        // special need; the `<C-w>o` action runs the same handler.
        AppAction::OnlyFocusedWindow => Needs {
            special: SpecialRule::NotCmdlineWindow,
            ..Needs::NONE
        },
        _ => Needs::NONE,
    }
}

/// What a menu-only action needs; mirrors [`action_needs`] for the
/// [`MenuActionKind`]s that have no [`AppAction`].
fn menu_needs(kind: &MenuActionKind) -> Needs {
    match kind {
        // The git hunk actions read the active buffer's file by name and run
        // `git apply`; showing the hunk is read-only.
        MenuActionKind::GitStageHunk
        | MenuActionKind::GitUnstageHunk
        | MenuActionKind::GitRevertHunk => Needs {
            shell: ShellRule::ShellOut,
            file: true,
            ..Needs::NONE
        },
        MenuActionKind::GitShowHunk => Needs {
            file: true,
            ..Needs::NONE
        },
        _ => Needs::NONE,
    }
}

/// The app action a menu kind runs, where one exists.
fn menu_app_action(kind: &MenuActionKind) -> Option<AppAction> {
    Some(match kind {
        MenuActionKind::LspGotoDefinition => AppAction::LspGotoDef,
        MenuActionKind::LspGotoReferences => AppAction::LspGotoRef,
        MenuActionKind::LspHover => AppAction::LspHover,
        MenuActionKind::LspCodeActions => AppAction::LspCodeActions,
        MenuActionKind::DiagnosticDetail => AppAction::ShowDiagAtCursor,
        MenuActionKind::LspRename => AppAction::LspRename,
        MenuActionKind::OpenFilePicker => AppAction::OpenFilePicker,
        MenuActionKind::WindowEqualize => AppAction::EqualizeLayout,
        MenuActionKind::WindowClose => AppAction::CloseFocusedWindow,
        _ => return None,
    })
}

impl App {
    /// The one way to run a command: execute it and report what it produced.
    pub(crate) fn run(&mut self, command: Command<'_>, origin: Origin) -> Outcome {
        match command {
            Command::Ex(cmd) => self.run_ex(cmd, origin),
            Command::Action { action, count } => self.run_action(action, count, origin),
            Command::Picker(action) => self.run_picker_action(action, origin),
            Command::Menu(kind) => self.run_menu_action(kind, origin),
        }
    }

    /// Execute an ex command line for `origin` and settle.
    ///
    /// The line is split on unescaped `|` first (vim's `:help :bar`, through
    /// `ex_dispatch::split_ex_line`) and each command runs in order until one
    /// pushes an error or asks the app to exit. Only an origin whose
    /// [`Origin::records_history`] is true (typed commands) records
    /// `last_ex_command` (the `@:` target), the `":` register and the ex
    /// history, once for the raw line; an empty command records nothing. The
    /// returned [`Outcome`] reports the messages the line pushed, its error
    /// and whether it asked to exit; the bus itself is left untouched.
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
        // Split the line on unescaped `|` (vim's `:help :bar`) and run each
        // command in order inside this one outcome envelope. A segment that
        // pushes an error or asks the app to exit stops the rest of the line,
        // as vim does; the check goes through `Outcome::capture` so a
        // repeated identical error that collapses into the bus's tail entry
        // still counts.
        for segment in super::ex_dispatch::split_ex_line(raw) {
            let before = BusMark::take(&self.bus);
            self.dispatch_ex_inner(segment, origin);
            let pushed = Outcome::capture(&self.bus, before, false);
            if pushed.error.is_some() || (!was_exit && self.exit_requested) {
                break;
            }
        }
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
    /// An action that declares a need ([`action_needs`]) is refused before
    /// its handler runs: the refusal is on the bus and in the outcome.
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
        if action_needs(&action).refuse(self) {
            return Outcome::capture(&self.bus, mark, !was_exit && self.exit_requested);
        }
        self.dispatch_action_table(action, count.max(1));
        self.settle_deferred();
        Outcome::capture(&self.bus, mark, !was_exit && self.exit_requested)
    }

    /// Run one context-menu action with `origin`, settle deferred and report
    /// what it pushed.
    ///
    /// A kind that is also a key action goes through [`Self::run_action`] and
    /// shares its needs check; the rest are gated by [`menu_needs`] and
    /// dispatched in the same outcome envelope. Settlement is deferred for
    /// the same reason as [`Self::run_action`]: both menu callers (the mouse
    /// handler and the context-menu keys) leave the recompute to the event
    /// loop's `pending_recompute` flush before the next draw.
    fn run_menu_action(&mut self, kind: MenuActionKind, origin: Origin) -> Outcome {
        if let Some(action) = menu_app_action(&kind) {
            return self.run_action(action, 1, origin);
        }
        let _ = origin;
        let mark = BusMark::take(&self.bus);
        let was_exit = self.exit_requested;
        if menu_needs(&kind).refuse(self) {
            return Outcome::capture(&self.bus, mark, !was_exit && self.exit_requested);
        }
        match kind {
            MenuActionKind::Copy => self.menu_copy(),
            MenuActionKind::Cut => self.menu_cut(),
            MenuActionKind::Paste => self.menu_paste(),
            MenuActionKind::TabClose => self.do_tabclose(),
            MenuActionKind::TabCloseOthers => self.do_tabonly(),
            MenuActionKind::TabCloseRight => self.close_tabs_to_right(),
            MenuActionKind::TabCloseLeft => self.close_tabs_to_left(),
            MenuActionKind::LspFormat => self.lsp_format(),
            MenuActionKind::LspRestart => self.restart_lsp(),
            MenuActionKind::PickerOpen => self.picker_accept(),
            MenuActionKind::PickerOpenSplit => self.picker_open_in_split(),
            MenuActionKind::PickerOpenVSplit => self.picker_open_in_vsplit(),
            MenuActionKind::PickerOpenTab => self.picker_open_in_tab(),
            MenuActionKind::PickerCopyPath => self.picker_copy_path(),
            MenuActionKind::GitStageHunk => self.git_stage_hunk_at_cursor(),
            MenuActionKind::GitUnstageHunk => self.git_unstage_hunk_at_cursor(),
            MenuActionKind::GitRevertHunk => self.git_revert_hunk_at_cursor(),
            MenuActionKind::GitShowHunk => self.git_show_hunk_diff(),
            MenuActionKind::Separator | MenuActionKind::Info => {}
            // Claimed by `menu_app_action` above.
            MenuActionKind::LspGotoDefinition
            | MenuActionKind::LspGotoReferences
            | MenuActionKind::LspHover
            | MenuActionKind::LspCodeActions
            | MenuActionKind::DiagnosticDetail
            | MenuActionKind::LspRename
            | MenuActionKind::OpenFilePicker
            | MenuActionKind::WindowEqualize
            | MenuActionKind::WindowClose => {}
        }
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
