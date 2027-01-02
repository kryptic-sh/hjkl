//! Running an ex command line.

mod diagnostics;
mod edit;
mod effects;
mod expand;
mod needs;
mod put;
mod set_host;
mod splits;
mod tabs;
mod write;

use hjkl_ex::ExEffect;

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
