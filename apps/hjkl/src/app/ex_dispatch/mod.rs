//! Running an ex command line.

mod effects;
mod expand;
mod put;
mod set_host;
mod splits;
mod write;

use hjkl_engine::Query;
use hjkl_ex::ExEffect;
use hjkl_info_popup::InfoPopup;
use std::path::PathBuf;

use super::App;
use super::Origin;
use super::Outcome;
use super::command_table;
use super::run::Command;
use crate::host::TuiHost;

pub use expand::build_expand_context;
use expand::classify_expand_rule;
use expand::expand_word;

/// The text an `ExEffect::Error` reaches the bus with: the message as it is
/// when it already carries an `E: ` prefix or a vim error code (`E21: …`),
/// which the engine, the app and the `hjkl-ex` needs gate emit as the user
/// reads it; otherwise it gains the `E: ` prefix.
pub(super) fn ex_error_text(msg: &str) -> String {
    let coded = msg.starts_with("E: ")
        || msg
            .strip_prefix('E')
            .and_then(|rest| rest.chars().next())
            .is_some_and(|c| c.is_ascii_digit());
    if coded {
        msg.to_string()
    } else {
        format!("E: {msg}")
    }
}

/// The refusal for a `!` filter whose origin has no keys to answer its prompt
/// ([`Origin::drives_key_prompts`]): the prompt would never be answered, so
/// the filter reports this and leaves the buffer unchanged.
pub(super) const FILTER_NEEDS_PROMPT: &str = "! needs a prompt, which this caller cannot show";

/// The refusal for a `/` `?` search whose origin has no keys to answer its
/// prompt ([`Origin::drives_key_prompts`]): the search reports this and leaves
/// the search state unchanged.
pub(super) const SEARCH_NEEDS_PROMPT: &str = "search needs a prompt, which this caller cannot show";

/// The `|` rule for a command `word` with `args`: the app table first, then
/// the `hjkl-ex` registry's [`hjkl_ex::bar_rule`] on the resolved canonical
/// name (a special form or unknown word goes to `bar_rule` raw). Each command
/// table stays the one source of its own rule.
fn classify_bar_rule(word: &str, args: &str) -> hjkl_ex::BarRule {
    if let Some(spec) = command_table::lookup(word) {
        return spec.bar;
    }
    match command_table::resolve(word) {
        Some(cmd) => hjkl_ex::bar_rule(cmd.name, args),
        None => hjkl_ex::bar_rule(word, args),
    }
}

/// Split an ex line on unescaped `|` into the commands vim would run from it
/// (vim's `:help :bar`), each classified by the app table and the `hjkl-ex`
/// registry.
pub(super) fn split_ex_line(line: &str) -> Vec<&str> {
    hjkl_ex::split_commands(line, &classify_bar_rule)
}

impl App {
    /// Execute an ex command line (without the leading `:`) as a typed
    /// command, and settle.
    ///
    /// This is the default-origin wrapper for [`Self::dispatch_ex_from`].
    /// Only tests call it; every production path carries its own origin.
    #[cfg(test)]
    pub(crate) fn dispatch_ex(&mut self, cmd: &str) -> Outcome {
        self.dispatch_ex_from(cmd, Origin::Typed)
    }

    /// Execute an ex command line (without the leading `:`) on behalf of
    /// `origin` and settle.
    ///
    /// The line may hold several `|`-separated commands (vim's `:help :bar`):
    /// [`split_ex_line`] splits it first and each command runs in order,
    /// stopping after the first error or exit request.
    ///
    /// Only an origin whose [`Origin::records_history`] is true (typed
    /// commands) records `last_ex_command` (the `@:` target), the `":`
    /// register and the ex history, once for the raw line; an empty command
    /// records nothing.
    ///
    /// The returned [`Outcome`] reports the messages the commands pushed, the
    /// last error and whether the line asked to exit; the bus itself is left
    /// untouched. The bus history is a ring capped at
    /// `hjkl_holler::DEFAULT_HISTORY_CAP`, so a line that pushes more messages
    /// than the cap loses the earliest ones from its outcome.
    pub(crate) fn dispatch_ex_from(&mut self, cmd: &str, origin: Origin) -> Outcome {
        self.run(Command::Ex(cmd), origin)
    }

    /// Run one `|`-free command segment through the app table, the `hjkl-ex`
    /// registry and the effect handler. [`split_ex_line`] has already cut the
    /// segment out of the line.
    pub(super) fn dispatch_ex_inner(&mut self, cmd: &str, origin: Origin) {
        let raw = cmd.trim();
        if raw.is_empty() {
            return;
        }

        // Parse the leading range once: the argument expansion below must
        // never rewrite it, and a table entry that accepts a range receives
        // it. A parse error is left to the `hjkl-ex` tail to report, as it was
        // before the table existed.
        let (range, after_range) = match hjkl_ex::parse_range(raw, self.active_editor()) {
            Ok((range, rest)) => (range, rest),
            Err(_) => (None, raw),
        };
        let range_len = raw.len() - after_range.len();

        // Expand `%`, `#`, `<cword>`, `<cWORD>` and `<cfile>` in the command's
        // argument only where the command's `ExpandRule` says so — the app
        // table's rule when it owns the word, else `hjkl_ex::expand_rule`.
        // Neither the leading range (a leading `%` is "whole buffer", `:%s`)
        // nor the command word itself (`:b#` is a command name) is expanded;
        // only the argument slice after the word is.
        let cmd_expanded = {
            let (word, word_len) = expand_word(after_range);
            if classify_expand_rule(word) == hjkl_ex::ExpandRule::Args {
                let ctx = build_expand_context(self);
                let head = &raw[..range_len];
                let (word_text, args) = after_range.split_at(word_len);
                let expanded = hjkl_ex::expand_args(&ctx, args);
                // A glued argument whose expansion starts with an ASCII
                // alphanumeric would otherwise join the command word (`:w%`
                // with a relative or Windows path becomes `wrel.txt`) and be
                // read back as the command `wrel`. One space keeps the word
                // boundary the original line had.
                let sep = if !args.starts_with(char::is_whitespace)
                    && expanded.starts_with(|c: char| c.is_ascii_alphanumeric())
                {
                    " "
                } else {
                    ""
                };
                format!("{head}{word_text}{sep}{expanded}")
            } else {
                raw.to_string()
            }
        };
        // Shadow `raw` so dispatch sees the expanded text.
        let raw = cmd_expanded.as_str();
        let body = &raw[range_len..];

        // Resolve abbreviations via hjkl-ex registry (replaces legacy
        // ex::canonical_command_name). Splits the first word, resolves it
        // through the registry's prefix-match table, and reconstructs the
        // full command with the canonical name so the command table sees
        // `"wall"` when the user typed `:wa`, etc.
        let canon_buf: String;
        let body: &str = {
            let reg = hjkl_ex::default_registry::<TuiHost>();
            let first_space = body.find(' ');
            let first_word = first_space.map_or(body, |i| &body[..i]);
            if let Some(resolved) = reg.resolve(first_word) {
                if resolved.name != first_word {
                    canon_buf = match first_space {
                        Some(i) => format!("{}{}", resolved.name, &body[i..]),
                        None => resolved.name.to_string(),
                    };
                    &canon_buf
                } else {
                    body
                }
            } else {
                body
            }
        };

        // The app's command table: one lookup decides the app-side commands
        // (and the `:map` family). A range on an entry that declares none
        // leaves the line to the `hjkl-ex` tail, as it did before the table;
        // a handler that does not claim its invocation (e.g. `:wall foo`) also
        // falls through.
        if let Some(spec) = command_table::lookup(command_table::word_of(body))
            && spec.range.admits(range)
        {
            if spec.needs.refuse(self) {
                return;
            }
            if matches!(
                (spec.handler)(self, body, origin, range),
                command_table::Handled::Done
            ) {
                return;
            }
        }

        self.dispatch_ex_fallthrough(raw, origin);
    }

    /// The rest of ex dispatch for commands the app table does not claim:
    /// `hjkl-ex`, then [`Self::handle_ex_effect`]. A table handler's
    /// [`command_table::Handled::FallThrough`] path (and the `:set` residual
    /// line after host-token interception) lands here too.
    pub(super) fn dispatch_ex_fallthrough(&mut self, cmd: &str, origin: Origin) {
        // Remember the `:set` body so a successful apply can be written back
        // to the user's config file below. Captured before dispatch because
        // `cmd` borrows a buffer that the dispatch consumes.
        let set_body: Option<String> = cmd
            .strip_prefix("set ")
            .map(|b| b.trim().to_string())
            .filter(|b| !b.is_empty());

        // hjkl-ex is the sole dispatcher — no legacy fallback. Runs against the
        // focused window's editor (#151 Phase D) so `:set`, `:42`, `:s`, register
        // ex commands, etc. mutate the per-window editor that render reads.
        let before_settings = self.active_editor().settings().clone();
        let new_reg = hjkl_ex::default_registry::<TuiHost>();
        let effect =
            if let Some(eff) = hjkl_ex::try_dispatch(&new_reg, self.active_editor_mut(), cmd) {
                match eff {
                    ExEffect::EditFile { path, force } => {
                        self.do_edit(&path, force);
                        return;
                    }
                    ExEffect::BufferDelete { force, wipe } => {
                        if wipe {
                            self.buffer_wipe(force);
                        } else {
                            self.buffer_delete(force);
                        }
                        return;
                    }
                    other => other,
                }
            } else {
                // No command matched — surface as E492.
                ExEffect::Unknown(cmd.to_string())
            };
        self.sync_settings_from_active(&before_settings);
        // ex commands like `:100` (goto-line), `:/pat` (search address),
        // and `:nohl` mutate engine cursor / viewport without flipping
        // the dirty flag — they return ExEffect::Ok. The window cursor
        // cache (used at render time) must be re-synced or the cursor
        // appears stuck at its pre-`:` position even though the engine
        // moved it.
        self.sync_viewport_from_editor();
        // A `:set` that applied cleanly is written back to the user's config
        // file, so the session and the file never disagree. Runs before
        // `handle_ex_effect` only because that consumes `effect`; the guard is
        // on `effect` either way — a rejected `:set` must not persist.
        // A live `:set filetype=…` is buffer-local state the engine applies
        // only to the focused window's editor; mirror it onto the slot
        // template and re-attach grammar + LSP — vim's FileType autocmd,
        // which the bare engine `:set` never fired.
        if let Some(body) = set_body
            && !matches!(effect, ExEffect::Error(_) | ExEffect::Unknown(_))
        {
            self.persist_set_options(&body);
            if Self::set_body_names_filetype(&body) {
                self.apply_live_filetype_set();
            }
        }
        self.handle_ex_effect(effect, origin);
    }

    /// Format a one-line summary of the active clipboard backend for the
    /// status line. Used by `:clipboard`.
    pub(crate) fn clipboard_status(&self) -> String {
        let Some(cb) = self.active_editor().host().clipboard() else {
            return "clipboard: unavailable (probe failed)".into();
        };
        let kind = cb.kind();
        let caps = cb.capabilities();
        let flags = [
            (hjkl_clipboard::Capabilities::WRITE, "WRITE"),
            (hjkl_clipboard::Capabilities::READ, "READ"),
            (hjkl_clipboard::Capabilities::CLEAR, "CLEAR"),
            (hjkl_clipboard::Capabilities::AVAILABLE, "AVAILABLE"),
            (hjkl_clipboard::Capabilities::PRIMARY, "PRIMARY"),
            (hjkl_clipboard::Capabilities::IMAGE, "IMAGE"),
            (hjkl_clipboard::Capabilities::RICH_TEXT, "RICH_TEXT"),
            (hjkl_clipboard::Capabilities::URI_LIST, "URI_LIST"),
            (hjkl_clipboard::Capabilities::ASYNC_WRITE, "ASYNC_WRITE"),
            (hjkl_clipboard::Capabilities::ASYNC_READ, "ASYNC_READ"),
            (hjkl_clipboard::Capabilities::ASYNC_CLEAR, "ASYNC_CLEAR"),
            (
                hjkl_clipboard::Capabilities::ASYNC_AVAILABLE,
                "ASYNC_AVAILABLE",
            ),
        ];
        let active: Vec<&str> = flags
            .iter()
            .filter_map(|(f, name)| caps.contains(*f).then_some(*name))
            .collect();
        format!("clipboard: {kind} | {}", active.join(" "))
    }

    /// Open or reload a file via `:e [path]` / `:e!`.
    ///
    /// Switch-or-create semantics (Phase C):
    /// - `:e` with no arg → reload current buffer (blocked when dirty
    ///   unless `force`).
    /// - `:e %` → reload current (`%` expands to current filename).
    /// - `:e <path>` where `<path>` matches an open slot → switch to it.
    /// - `:e <path>` for a new path → load the file in a new slot,
    ///   append, and switch active. The previous slot is untouched.
    pub(crate) fn do_edit(&mut self, arg: &str, force: bool) {
        if arg.is_empty() {
            self.reload_current(force);
            return;
        }
        // Ex callers pass a line whose `%`/`#` expansion already happened
        // ONCE in `dispatch_ex_inner` (via `hjkl_ex::expand_args`, where the
        // command's `ExpandRule` allows it), so their arg
        // may legitimately contain literal `%` characters — e.g. a current
        // filename that itself contains `%`. Direct callers — the explorer,
        // the picker, the quickfix jump and swap recovery — pass a literal
        // path that never went through expansion. Re-expanding here corrupted
        // such paths (double expansion). A bare `%` that reaches here from the
        // ex path is the "no current file" case → vim's E499.
        if arg == "%" {
            self.bus.error("E499: Empty file name for '%'");
            return;
        }
        let path_str = arg.to_string();
        let mut path = PathBuf::from(&path_str);
        // Confine `:e` to the working-directory subtree while the RPC
        // filesystem policy is active: `check_fs_path` refuses absolute and
        // `..` paths outright, then `resolve_under` catches symlink escapes a
        // purely lexical check would miss. Every downstream use (slot
        // matching, `open_new_slot`, the reload read) then sees the resolved
        // path. No-op in the TUI, where the policy is off.
        if hjkl_engine::policy::fs_restricted() {
            if let Err(e) = hjkl_engine::policy::check_fs_path(&path) {
                self.bus.error(format!("{path_str}: {e}"));
                return;
            }
            let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
            match hjkl_fs::resolve_under(&cwd, &path) {
                Ok(resolved) => path = resolved,
                Err(e) => {
                    self.bus.error(format!("{path_str}: {e}"));
                    return;
                }
            }
        }
        let target = super::canon_for_match(&path);

        // Switch when the path matches an open slot.
        if let Some(idx) = self
            .slots
            .iter()
            .position(|s| s.filename.as_deref().map(super::canon_for_match) == Some(target.clone()))
        {
            if idx == self.focused_slot_idx() {
                self.reload_current(force);
                return;
            }
            self.switch_to(idx);
            self.bus.info(format!(
                "switched to buffer {}: \"{}\"",
                idx + 1,
                self.active()
                    .filename
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default()
            ));
            return;
        }

        // Otherwise create a new slot.
        //
        // Never into a dock: the focused window is about to be pointed at the
        // new slot, and if that window is the explorer / quickfix dock the
        // file lands INSIDE the dock — the window then reports `is_dock` while
        // showing a user file, and the tab still records it as its dock, so a
        // later `:cclose` / `<leader>e` disposes of the window and the slot
        // holding that file. Reroute first, exactly as `:sp`, `q:` and
        // `:DiffOrig` already do (`switch_to` does it for the switch path
        // above).
        self.focus_editor_window_for_open();
        let prev_idx = self.focused_slot_idx();
        let prev_pristine = {
            let s = &self.slots[prev_idx];
            // EVERY special scratch slot (explorer, quickfix/location dock,
            // `q:` cmdline history) is ALSO `filename.is_none() && !dirty` —
            // the same shape as the pristine-default buffer this check exists
            // to discard. Without the `is_special` guard, `:e <path>` with one
            // of those focused would delete that pane's own slot instead of a
            // throwaway default one (audit A8 follow-up; widened from
            // `is_explorer` in #63 Phase 5, which is when quickfix and cmdline
            // slots started satisfying it too).
            s.filename.is_none() && !self.is_dirty(prev_idx) && !s.is_special()
        };
        match self.open_new_slot(path) {
            Ok(new_slot_idx) => {
                // Track alt-buffer before switching.
                self.prev_active = Some(self.slots[prev_idx].buffer_id);
                // Point the focused window at the new slot.
                let fw = self.focused_window();
                self.windows[fw].as_mut().expect("focused_window open").slot = new_slot_idx;

                // Drop the pristine default buffer once a real file is open.
                if prev_pristine {
                    self.remove_slot(prev_idx);
                    self.prev_active = None;
                }

                // Rebuild the focused window's view editor onto the newly opened
                // slot's Buffer (#151 Phase D) before reading active_editor below.
                self.reconcile_window_editors();

                // Recovery check: if a swap file is newer than the on-disk
                // content, enter the recovery prompt instead of reporting
                // normal line count.  The slot is already loaded with the
                // disk content; 'y' replaces it from the swap.
                let current_slot_idx = self.focused_slot_idx();
                let recovery_pending = self.check_recovery_on_open(current_slot_idx);
                if !recovery_pending {
                    // Arm the PID-lock swap immediately on successful open so a
                    // concurrent second instance sees it before any edit is made.
                    self.arm_swap_on_open(current_slot_idx);
                    if !self.suppress_open_notice {
                        let line_count = self.active_editor().buffer().line_count() as usize;
                        let path_display = self
                            .active()
                            .filename
                            .as_ref()
                            .map(|p| p.display().to_string())
                            .unwrap_or_default();
                        self.bus.info(format!("\"{path_display}\" {line_count}L"));
                    }
                }
                self.refresh_git_signs_force();
                // Follow the opened buffer in the explorer (select its row).
                self.explorer_reveal_active();
            }
            Err(msg) => {
                self.bus.error(msg);
            }
        }
    }

    /// The path that may be read from disk for `path`, a path the caller typed
    /// or a buffer's stored name.
    ///
    /// Unconfined (the TUI), that is `path` unchanged. While
    /// [`hjkl_engine::policy::fs_restricted()`] is active, it is the resolved
    /// absolute path, which lies inside the working directory once symlinks and
    /// `..` are followed; `path` itself may be absolute, since `:e` stores the
    /// resolved path as a buffer's name.
    ///
    /// # Errors
    ///
    /// The reason the path is refused.
    pub(crate) fn resolve_read_path(
        &self,
        path: &std::path::Path,
    ) -> Result<std::path::PathBuf, String> {
        if !hjkl_engine::policy::fs_restricted() {
            return Ok(path.to_path_buf());
        }
        let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
        if let Err(e) = hjkl_engine::policy::check_fs_path(path) {
            // Refused spelling — but keep legitimately canonicalized absolute
            // filenames (files opened from inside the cwd) working.
            match hjkl_fs::resolve_under(&cwd, path) {
                Ok(resolved) => return Ok(resolved),
                Err(_) => return Err(format!("{}: {e}", path.display())),
            }
        }
        hjkl_fs::resolve_under(&cwd, path).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// The file of slot `idx`, for reading its content or its repository.
    /// `None` for an unnamed buffer, and for a name
    /// [`Self::resolve_read_path`] refuses.
    pub(crate) fn slot_read_path(&self, idx: usize) -> Option<std::path::PathBuf> {
        let name = self.slots.get(idx)?.filename.as_deref()?;
        self.resolve_read_path(name).ok()
    }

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
        self.bus.error(super::command_table::SHELL_OUT_DISABLED);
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
            super::command_table::SHELL_COMMANDS_DISABLED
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

    // ─── Phase 2 Tab helpers ──────────────────────────────────────────────────

    /// `:tabfirst` / `:tabrewind` / `:tabr` — jump to the first tab.
    pub(super) fn do_tabfirst(&mut self) {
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
    pub(super) fn do_tablast(&mut self) {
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
    pub(super) fn do_tabonly(&mut self) {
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
    pub(super) fn do_tabmove(&mut self, arg: &str) {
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
    pub(super) fn do_tabs(&mut self) {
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
    pub(super) fn do_tabnew(&mut self, arg: &str) {
        use crate::app::window::{
            LayoutTree,
            Tab,
            Window,
        };
        use hjkl_buffer::View;

        // Save current tab's viewport state before switching.
        self.sync_viewport_from_editor();

        // Determine the slot for the new tab.
        let new_slot_idx = if arg.is_empty() {
            // Empty scratch buffer. No editor built here (#151 Stage 2b —
            // see `do_vnew` / `build_slot`'s doc).
            let buffer_id = self.next_buffer_id;
            self.next_buffer_id += 1;
            let slot = super::BufferSlot::new(buffer_id, View::new(), self.settings_from_config());
            self.slots.push(slot);
            self.slots.len() - 1
        } else {
            match self.open_new_slot(std::path::PathBuf::from(arg)) {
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
        let outcome = if !arg.is_empty() {
            self.check_and_arm_opened_slot(new_slot_idx)
        } else {
            super::recovery::RecoveryOutcome::None
        };
        if !matches!(
            outcome,
            super::recovery::RecoveryOutcome::Prompted
                | super::recovery::RecoveryOutcome::LiveLocked
        ) {
            self.bus.info("tabnew");
        }
    }

    /// `:tabnext` / `:tabn` — cycle to the next tab (wraps).
    pub(super) fn do_tabnext(&mut self) {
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
    pub(super) fn do_tabprev(&mut self) {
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
    pub(super) fn do_tabclose(&mut self) {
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

    // ── LSP diagnostic navigation ─────────────────────────────────────────────

    /// `:LspDiagnostics` — open a picker listing all LSP diagnostics for the active buffer.
    pub(crate) fn open_diag_picker(&mut self) {
        let diags = self.active().lsp_diags.clone();
        if diags.is_empty() {
            self.bus.warn("no diagnostics");
            return;
        }

        let entries: Vec<crate::picker_sources::DiagEntry> = diags
            .iter()
            .map(|d| {
                let src = d.source.as_deref().unwrap_or("");
                let code = d.code.as_deref().unwrap_or("");
                let annotation = match (src, code) {
                    ("", "") => String::new(),
                    (s, "") | ("", s) => format!(" ({s})"),
                    (s, c) => format!(" ({s}[{c}])"),
                };
                crate::picker_sources::DiagEntry {
                    label: format!(
                        "{}:{} [{}]{} {}",
                        d.start_row + 1,
                        d.start_col + 1,
                        sev_label(d.severity),
                        annotation,
                        d.message.lines().next().unwrap_or("")
                    ),
                    start_row: d.start_row,
                    start_col: d.start_col,
                }
            })
            .collect();

        let source = Box::new(crate::picker_sources::DiagSource::new(entries));
        self.picker = Some(crate::picker::Picker::new(source));
    }

    /// Jump to the next diagnostic (optionally filtered by minimum severity).
    /// `severity` = `Some(Error)` means skip non-Error diags.
    pub(crate) fn lnext_severity(&mut self, severity: Option<super::DiagSeverity>) {
        let (row, col) = self.active_editor().cursor();
        // Clone data we need before any mutable borrow.
        let candidates: Vec<super::LspDiag> = self
            .active()
            .lsp_diags
            .iter()
            .filter(|d| severity.is_none_or(|s| d.severity <= s))
            .cloned()
            .collect();

        if candidates.is_empty() {
            self.bus.warn("no diagnostics");
            return;
        }

        // Find the first diag after the current cursor position; wrap around.
        let target = candidates
            .iter()
            .find(|d| (d.start_row, d.start_col) > (row, col))
            .or_else(|| candidates.first())
            .cloned();

        if let Some(d) = target {
            self.active_editor_mut()
                .jump_cursor(d.start_row, d.start_col);
            self.active_editor_mut().ensure_cursor_in_scrolloff();
            self.sync_viewport_from_editor();
            let msg = d.message.lines().next().unwrap_or("").to_string();
            self.bus
                .info(format!("[{}] {}", sev_label(d.severity), msg));
        }
    }

    /// Jump to the previous diagnostic (optionally filtered).
    pub(crate) fn lprev_severity(&mut self, severity: Option<super::DiagSeverity>) {
        let (row, col) = self.active_editor().cursor();
        let candidates: Vec<super::LspDiag> = self
            .active()
            .lsp_diags
            .iter()
            .filter(|d| severity.is_none_or(|s| d.severity <= s))
            .cloned()
            .collect();

        if candidates.is_empty() {
            self.bus.warn("no diagnostics");
            return;
        }

        // Find the last diag before the current cursor position; wrap around.
        let target = candidates
            .iter()
            .rev()
            .find(|d| (d.start_row, d.start_col) < (row, col))
            .or_else(|| candidates.last())
            .cloned();

        if let Some(d) = target {
            self.active_editor_mut()
                .jump_cursor(d.start_row, d.start_col);
            self.active_editor_mut().ensure_cursor_in_scrolloff();
            self.sync_viewport_from_editor();
            let msg = d.message.lines().next().unwrap_or("").to_string();
            self.bus
                .info(format!("[{}] {}", sev_label(d.severity), msg));
        }
    }

    /// Whether the active buffer has any LSP diagnostic that touches `row`
    /// (its span covers the row). Used by the gutter context menu (#114 P6)
    /// to decide whether to surface diagnostic-specific entries.
    pub(crate) fn diagnostic_on_row(&self, row: usize) -> bool {
        self.active()
            .lsp_diags
            .iter()
            .any(|d| d.start_row <= row && row <= d.end_row)
    }

    /// `<leader>d` — show all diagnostics overlapping the cursor in info popup.
    pub(crate) fn show_diag_at_cursor(&mut self) {
        let (row, col) = self.active_editor().cursor();
        let diags = &self.active().lsp_diags;
        let hits: Vec<_> = diags
            .iter()
            .filter(|d| {
                // Overlaps cursor if cursor falls within [start, end).
                let after_start = (row, col) >= (d.start_row, d.start_col);
                let before_end = (row, col) < (d.end_row, d.end_col)
                    || (row == d.end_row && d.end_col == 0 && row == d.start_row);
                after_start && (before_end || row == d.start_row)
            })
            .collect();

        if hits.is_empty() {
            self.bus.warn("no diagnostics at cursor");
            return;
        }

        let text = hits
            .iter()
            .map(|d| format!("[{}] {}", sev_label(d.severity), d.message))
            .collect::<Vec<_>>()
            .join("\n---\n");
        self.info_popup = Some(InfoPopup::new("diagnostics", text));
    }

    /// `:Anvil install <name>` — queue a background install job.
    pub(crate) fn anvil_install(&mut self, name: &str) {
        let Some(registry) = self.anvil_registry.as_ref() else {
            self.bus.error("anvil: registry not available");
            return;
        };
        let Some(spec) = registry.get(name) else {
            self.bus.error(format!("anvil: unknown tool `{name}`"));
            return;
        };
        let spec = spec.clone();
        let handle = self.anvil_pool.install(name.to_string(), spec);
        self.anvil_handles.insert(name.to_string(), handle);
        self.bus.info(format!("anvil: installing {name}\u{2026}"));
    }

    /// `:Anvil uninstall <name>` — remove the tool's package dir and bin symlink.
    pub(crate) fn anvil_uninstall(&mut self, name: &str) {
        let pkg_dir = hjkl_anvil::store::package_dir(name);
        let bin_dir = hjkl_anvil::store::bin_dir();
        match (pkg_dir, bin_dir) {
            (Ok(pkg), Ok(bin)) => {
                let _ = std::fs::remove_dir_all(&pkg);
                // Remove the bin symlink (name comes from spec.bin, not the tool key).
                if let Some(spec) = self.anvil_registry.as_ref().and_then(|r| r.get(name)) {
                    let link = bin.join(&spec.bin);
                    let _ = std::fs::remove_file(&link);
                }
                self.bus.info(format!("anvil: removed {name}"));
            }
            _ => {
                self.bus
                    .error(format!("anvil: failed to resolve paths for {name}"));
            }
        }
    }

    /// `:Anvil update <name>` — reinstall if the on-disk `.rev` doesn't match
    /// the registry's pinned version.
    pub(crate) fn anvil_update(&mut self, name: &str) {
        let Some(registry) = self.anvil_registry.as_ref() else {
            self.bus.error("anvil: registry not available");
            return;
        };
        let Some(spec) = registry.get(name) else {
            self.bus.error(format!("anvil: unknown tool `{name}`"));
            return;
        };
        let spec_version = spec.version.clone();
        let installed = hjkl_anvil::store::read_rev(name).ok().flatten();
        let needs_update = installed.is_none_or(|r| r.version != spec_version);
        if !needs_update {
            self.bus.info(format!("anvil: {name} already up to date"));
            return;
        }
        self.anvil_install(name);
    }

    /// `:Anvil update` (no args) — update every installed-but-outdated tool.
    pub(crate) fn anvil_update_all(&mut self) {
        let Some(registry) = self.anvil_registry.as_ref() else {
            self.bus.error("anvil: registry not available");
            return;
        };
        let names: Vec<String> = registry.names().map(String::from).collect();
        for name in &names {
            if let Ok(Some(_)) = hjkl_anvil::store::read_rev(name) {
                self.anvil_update(name);
            }
        }
        self.bus.info("anvil: update sweep started");
    }
}

/// Short severity label.
fn sev_label(s: super::DiagSeverity) -> &'static str {
    match s {
        super::DiagSeverity::Error => "E",
        super::DiagSeverity::Warning => "W",
        super::DiagSeverity::Info => "I",
        super::DiagSeverity::Hint => "H",
    }
}
