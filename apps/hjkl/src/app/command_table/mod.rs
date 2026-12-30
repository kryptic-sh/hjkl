//! The app's one command table and its lookup.
//!
//! Every ex command the app itself handles has an entry here: its name, exact
//! aliases, abbreviation prefix length, argument kind and choices, and the
//! rules dispatch enforces (bar, range, argument expansion, needs). Dispatch
//! resolves a command word through [`lookup`], enforces its [`Needs`], and the
//! handler runs it; completion reads the same lookup through [`resolve`] (the
//! table first, then the registries the table does not carry yet) and
//! [`completion_names`].
//!
//! The table owns the names the app used to match by hand in
//! `ex_dispatch.rs` — including the ones the [`hjkl_ex`] registry also carries
//! for headless and embed use (`write`, `wall`, `qall`, `wqall`, `xall`, `x`,
//! `set`) and the host commands that used to live in the separate host
//! registry (`split`, `tabnext`, `colorscheme`, … in the `host` child module).
//! The app entry wins by lookup; names the table does not carry still go to
//! `hjkl_ex::try_dispatch`. The vim location-list commands (`:lopen`, `:lnext`,
//! `:lprev`, `:lfirst`, `:llast`, `:lgrep`, …) are deliberately not table
//! entries: they fall through to `hjkl-ex` and drive the location list.
//! Diagnostics use the hjkl-only `:LspDiagnostics` entry here.
//!
//! A handler gets the whole expanded command line (trimmed) and returns
//! [`Handled::FallThrough`] when the invocation is not the shape the app used
//! to intercept (for example `:wall foo`, which never matched the old
//! whole-line `match cmd` arm). Dispatch then continues with the `hjkl-ex`
//! registry, keeping the old precedence exactly.

use std::path::PathBuf;

use hjkl_ex::ArgKind;

use crate::set_tokens::SetLine;

use super::{
    App,
    Origin,
};

mod host;

/// Whether a leading range is allowed on the command.
///
/// Dispatch parses the leading range once with `hjkl_ex::parse_range` and
/// passes it to the handler. A range on a [`RangeRule::None`] entry does not
/// claim the line — it falls through to the `hjkl-ex` registry exactly as it
/// did before the table existed.
#[expect(
    dead_code,
    reason = "`Required` has no entry yet; declared for the table's range rules"
)]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum RangeRule {
    /// No leading range.
    None,
    /// A leading range is accepted but not required.
    Optional,
    /// The command needs a leading range.
    Required,
}

impl RangeRule {
    /// Whether a command with this rule accepts `range`.
    pub fn admits(self, range: Option<hjkl_ex::LineRange>) -> bool {
        match self {
            Self::None => range.is_none(),
            Self::Optional => true,
            Self::Required => range.is_some(),
        }
    }
}

/// Where a `|` after the command goes (vim's `:help :bar`).
///
/// The type lives in `hjkl-ex` so the app table and the `hjkl-ex` registry
/// share one rule type; the ex splitter ([`split_ex_line`]) reads this rule
/// for the commands the table owns.
///
/// [`split_ex_line`]: super::ex_dispatch::split_ex_line
pub use hjkl_ex::BarRule;

/// Whether `%`, `#`, `<cword>`, `<cWORD>` and `<cfile>` expand in the
/// command's argument (vim's `:help cmdline-special`).
///
/// The type lives in `hjkl-ex` so the app table and the `hjkl-ex` registry
/// share one rule type; `dispatch_ex_inner` honours an app entry's rule and
/// asks [`hjkl_ex::expand_rule`] for the commands the table does not own.
pub use hjkl_ex::ExpandRule;

/// What a command needs from the editor before it can run.
///
/// `dispatch_ex_inner` calls [`Needs::refuse`] once, after range admission and
/// before the handler; the checks run in field order and each one emits the
/// exact error its handler used to push. Shared helpers keep their own guard
/// until their other callers go through the table.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct Needs {
    /// When shell-outs are disabled, which refusal message the command prints
    /// (see [`ShellRule`]).
    pub shell: ShellRule,
    /// Reads the active buffer's file by name: dispatch refuses with the
    /// `resolve_read_path` error when the name escapes the fs policy
    /// (`App::refuse_unreadable_name`: no-op for an unnamed buffer). Path
    /// arguments and write-path confinement stay in the handlers.
    pub file: bool,
    /// Changes the active buffer: dispatch refuses with E21 when
    /// `'modifiable'` is off, or when the read-only blame view is active
    /// (`App::refuse_unmodifiable`).
    pub modifiable: bool,
    /// Whether the command may run in a special window (see [`SpecialRule`]).
    pub special: SpecialRule,
    /// Discards unsaved changes: dispatch refuses with E37 naming the first
    /// dirty non-special buffer (`App::refuse_unsaved_changes`). Commands that
    /// save first (`:wq`, `:x`) keep their check in the handler.
    pub unsaved: bool,
    /// Acts on a window: dispatch reroutes focus off a dock or the
    /// command-line window with `App::focus_editor_window_for_open` before the
    /// handler runs. A reroute, never a refusal.
    pub window: bool,
}

impl Needs {
    /// Nothing required beyond an open editor.
    pub const NONE: Self = Self {
        shell: ShellRule::None,
        file: false,
        modifiable: false,
        special: SpecialRule::Any,
        unsaved: false,
        window: false,
    };

    /// Enforce every declared need in field order.
    ///
    /// Returns `true` when the command is refused: the error is already on the
    /// bus and the handler must not run. A declared [`Needs::window`] reroute
    /// runs after every refusal check.
    pub fn refuse(&self, app: &mut App) -> bool {
        match self.shell {
            ShellRule::None => {}
            ShellRule::ShellOut => {
                if app.refuse_without_shell() {
                    return true;
                }
            }
            ShellRule::ShellCommands => {
                if app.refuse_shell_commands() {
                    return true;
                }
            }
        }
        if self.file && app.refuse_unreadable_name() {
            return true;
        }
        if self.modifiable && app.refuse_unmodifiable() {
            return true;
        }
        if self.special == SpecialRule::NotCmdlineWindow && app.is_cmdline_win_focused() {
            app.bus.error(super::window::E11);
            return true;
        }
        if self.unsaved && app.refuse_unsaved_changes() {
            return true;
        }
        if self.window {
            app.focus_editor_window_for_open();
        }
        false
    }
}

/// The shell-policy refusal `:rg` and the git hunk commands print when
/// shell-outs are disabled (`App::refuse_without_shell`).
pub(super) const SHELL_OUT_DISABLED: &str =
    "shell-out is disabled (--embed / --nvim-api / --headless without --allow-shell)";

/// The shell-policy refusal `:Anvil` prints (on the bus as `E: …`). One copy:
/// the `hjkl-ex` needs gate publishes the same text and returns it for the
/// shell-needing builtins (`:!`, `:r !cmd`, `:grep`, `:make`, …).
pub(super) const SHELL_COMMANDS_DISABLED: &str = hjkl_ex::SHELL_COMMANDS_DISABLED;

/// What a command does when shell-outs are disabled
/// ([`hjkl_engine::policy::shell_disabled`]).
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum ShellRule {
    /// Spawns no process.
    None,
    /// Spawns a process; refused with [`SHELL_OUT_DISABLED`].
    ShellOut,
    /// Spawns a process; refused with [`SHELL_COMMANDS_DISABLED`], on the bus
    /// as `E: …`.
    ShellCommands,
}

/// Whether the command runs in a special window or refuses there.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum SpecialRule {
    /// Runs with any window focused; a dock or the command-line window is the
    /// command's own business (`:close` closes the dock, `:split` reroutes).
    Any,
    /// Refuses with E11 while the command-line window has focus. A focused
    /// dock is not a refusal — the handler keeps its own no-op (`:only`).
    NotCmdlineWindow,
}

/// What an app-side handler did with one invocation.
pub enum Handled {
    /// The handler ran the command (any messages went to the bus).
    Done,
    /// The invocation is not the shape the app intercepts; dispatch continues
    /// with the `hjkl-ex` registry.
    FallThrough,
}

/// The handler a table entry runs.
///
/// It gets the expanded, canonicalised command line (range stripped) and the
/// parsed leading range, if any.
pub type Handler = fn(&mut App, &str, Origin, Option<hjkl_ex::LineRange>) -> Handled;

/// One entry of the app's command table.
pub struct CommandSpec {
    /// Canonical command name.
    pub name: &'static str,
    /// Exact alternate spellings (vim aliases such as `wa` for `wall`).
    pub aliases: &'static [&'static str],
    /// Shortest prefix that resolves to this entry. Matches the `hjkl-ex`
    /// registry's value for every name the two share, so an abbreviation
    /// resolves the same way either side of the lookup.
    pub min_prefix: usize,
    /// What kind of argument the command takes.
    pub arg: ArgKind,
    /// Fixed choices for an [`ArgKind::Enum`] argument (e.g. `:debug on`).
    pub arg_choices: &'static [&'static str],
    /// Whether a leading range is allowed.
    pub range: RangeRule,
    /// How a `|` after the command is treated.
    pub bar: BarRule,
    /// Whether `%`/`#`/`<cword>` expand in the argument.
    pub expand: ExpandRule,
    /// What the command needs.
    pub needs: Needs,
    /// Runs the command with the expanded, canonicalised line (range
    /// stripped) and the parsed leading range.
    pub handler: Handler,
}

/// Split `line` into the command word and the rest of the line, the separator
/// kept with the rest.
///
/// The word runs to the first whitespace, except that an alphabetic word
/// followed by `!` and more glued text splits right after the `!`
/// (`write!foo` → `("write!", "foo")`), matching how `hjkl-ex` splits a
/// trailing `!` off a command name.
pub fn split_word(line: &str) -> (&str, &str) {
    let end = line.find(char::is_whitespace).unwrap_or(line.len());
    let token = &line[..end];
    if let Some(bang) = token.find('!')
        && bang > 0
        && bang + 1 < token.len()
        && token[..bang].bytes().all(|b| b.is_ascii_alphabetic())
    {
        return (&line[..=bang], &line[bang + 1..]);
    }
    (&line[..end], &line[end..])
}

/// The command word of `line`, as [`lookup`] wants it.
pub fn word_of(line: &str) -> &str {
    split_word(line).0
}

/// Resolve `word` to a table entry.
///
/// Priority is the same as `hjkl_ex::Registry::resolve`:
/// 1. exact match against a name;
/// 2. exact match against an alias;
/// 3. unambiguous prefix of a name, input length at least `min_prefix`.
pub fn lookup(word: &str) -> Option<&'static CommandSpec> {
    if word.is_empty() {
        return None;
    }
    if let Some(spec) = entries().find(|s| s.name == word) {
        return Some(spec);
    }
    if let Some(spec) = entries().find(|s| s.aliases.contains(&word)) {
        return Some(spec);
    }
    let mut candidates =
        entries().filter(|s| s.name.starts_with(word) && word.len() >= s.min_prefix);
    let first = candidates.next()?;
    candidates.next().is_none().then_some(first)
}

/// Every entry of the table, in declaration order: the app arms first, then
/// the host commands.
pub fn entries() -> impl Iterator<Item = &'static CommandSpec> {
    TABLE.iter().chain(host::ENTRIES.iter())
}

/// The `hjkl-ex` builtin registry — built once. The tail of [`resolve`] for the
/// names the app table does not carry; see `docs/plan/command-seam.md`.
static EDITOR_REGISTRY: std::sync::LazyLock<hjkl_ex::Registry<crate::host::TuiHost>> =
    std::sync::LazyLock::new(hjkl_ex::default_registry::<crate::host::TuiHost>);

/// Resolve `word` via the completion lookup: the app table first (exact name,
/// alias, then unambiguous prefix via [`lookup`]), then the `hjkl-ex`
/// builtins. Dispatch reaches the same entry: it canonicalises an abbreviation
/// through `hjkl-ex` and then calls [`lookup`], falling through to the same
/// registry when the table does not claim the command. The tail lives here so
/// moving the remaining commands onto the table changes one function.
pub fn resolve(word: &str) -> Option<hjkl_ex::ResolvedCommand> {
    if let Some(spec) = lookup(word) {
        return Some(hjkl_ex::ResolvedCommand {
            name: spec.name,
            arg_kind: spec.arg,
            arg_choices: spec.arg_choices,
        });
    }
    let cmd = EDITOR_REGISTRY.resolve(word)?;
    Some(hjkl_ex::ResolvedCommand {
        name: cmd.name,
        arg_kind: cmd.arg_kind,
        arg_choices: &[],
    })
}

/// Every command name and alias completion offers: the table's names and
/// aliases merged with the `hjkl-ex` registry names it does not own.
pub fn completion_names() -> &'static [String] {
    static NAMES: std::sync::LazyLock<Vec<String>> = std::sync::LazyLock::new(|| {
        let mut names: Vec<String> = entries()
            .flat_map(|spec| {
                std::iter::once(spec.name.to_string())
                    .chain(spec.aliases.iter().map(|a| (*a).to_string()))
            })
            .collect();
        names.extend(hjkl_ex::collect_registry_names(&EDITOR_REGISTRY));
        names.sort();
        names.dedup();
        names
    });
    &NAMES
}

static TABLE: &[CommandSpec] = &[
    CommandSpec {
        name: "write",
        aliases: &[],
        min_prefix: 1,
        arg: ArgKind::Path,
        arg_choices: &[],
        range: RangeRule::Optional,
        bar: BarRule::Splits,
        expand: ExpandRule::Args,
        needs: Needs::NONE,
        handler: write,
    },
    CommandSpec {
        name: "write!",
        aliases: &["w!"],
        min_prefix: 6,
        arg: ArgKind::Path,
        arg_choices: &[],
        range: RangeRule::Optional,
        bar: BarRule::Splits,
        expand: ExpandRule::Args,
        needs: Needs::NONE,
        handler: write_force,
    },
    CommandSpec {
        name: "wall",
        aliases: &["wa"],
        min_prefix: 2,
        arg: ArgKind::None,
        arg_choices: &[],
        range: RangeRule::None,
        bar: BarRule::Splits,
        expand: ExpandRule::None,
        needs: Needs::NONE,
        handler: wall,
    },
    CommandSpec {
        name: "wall!",
        aliases: &["wa!"],
        min_prefix: 5,
        arg: ArgKind::None,
        arg_choices: &[],
        range: RangeRule::None,
        bar: BarRule::Splits,
        expand: ExpandRule::None,
        needs: Needs::NONE,
        handler: wall_force,
    },
    CommandSpec {
        name: "qall",
        aliases: &["qa"],
        min_prefix: 2,
        arg: ArgKind::None,
        arg_choices: &[],
        range: RangeRule::None,
        bar: BarRule::Splits,
        expand: ExpandRule::None,
        needs: Needs::NONE,
        handler: qall,
    },
    CommandSpec {
        name: "qall!",
        aliases: &["qa!"],
        min_prefix: 3,
        arg: ArgKind::None,
        arg_choices: &[],
        range: RangeRule::None,
        bar: BarRule::Splits,
        expand: ExpandRule::None,
        needs: Needs::NONE,
        handler: qall_force,
    },
    CommandSpec {
        name: "wqall",
        aliases: &["wqa"],
        min_prefix: 3,
        arg: ArgKind::None,
        arg_choices: &[],
        range: RangeRule::None,
        bar: BarRule::Splits,
        expand: ExpandRule::None,
        needs: Needs::NONE,
        handler: wqall,
    },
    CommandSpec {
        name: "wqall!",
        aliases: &["wqa!"],
        min_prefix: 5,
        arg: ArgKind::None,
        arg_choices: &[],
        range: RangeRule::None,
        bar: BarRule::Splits,
        expand: ExpandRule::None,
        needs: Needs::NONE,
        handler: wqall_force,
    },
    CommandSpec {
        name: "xall",
        aliases: &["xa"],
        min_prefix: 2,
        arg: ArgKind::None,
        arg_choices: &[],
        range: RangeRule::None,
        bar: BarRule::Splits,
        expand: ExpandRule::None,
        needs: Needs::NONE,
        handler: wqall,
    },
    CommandSpec {
        name: "xall!",
        aliases: &["xa!"],
        min_prefix: 5,
        arg: ArgKind::None,
        arg_choices: &[],
        range: RangeRule::None,
        bar: BarRule::Splits,
        expand: ExpandRule::None,
        needs: Needs::NONE,
        handler: wqall_force,
    },
    CommandSpec {
        name: "x",
        aliases: &["xi", "xit"],
        min_prefix: 1,
        arg: ArgKind::None,
        arg_choices: &[],
        range: RangeRule::Optional,
        bar: BarRule::Splits,
        expand: ExpandRule::None,
        needs: Needs::NONE,
        handler: x,
    },
    CommandSpec {
        name: "x!",
        aliases: &["xi!", "xit!"],
        min_prefix: 2,
        arg: ArgKind::None,
        arg_choices: &[],
        range: RangeRule::Optional,
        bar: BarRule::Splits,
        expand: ExpandRule::None,
        needs: Needs::NONE,
        handler: x_force,
    },
    CommandSpec {
        name: "set",
        aliases: &[],
        min_prefix: 2,
        arg: ArgKind::Setting,
        arg_choices: &[],
        range: RangeRule::None,
        bar: BarRule::Splits,
        expand: ExpandRule::None,
        needs: Needs::NONE,
        handler: set,
    },
    CommandSpec {
        name: "b#",
        aliases: &[],
        min_prefix: 2,
        arg: ArgKind::None,
        arg_choices: &[],
        range: RangeRule::None,
        bar: BarRule::Splits,
        expand: ExpandRule::None,
        needs: Needs::NONE,
        handler: buffer_alt,
    },
    CommandSpec {
        name: "debug",
        aliases: &[],
        min_prefix: 5,
        arg: ArgKind::Enum,
        arg_choices: &["on", "off"],
        range: RangeRule::None,
        bar: BarRule::Splits,
        expand: ExpandRule::None,
        needs: Needs::NONE,
        handler: debug,
    },
    CommandSpec {
        name: "LspDiagnostics",
        aliases: &[],
        min_prefix: 4,
        arg: ArgKind::None,
        arg_choices: &[],
        range: RangeRule::None,
        bar: BarRule::Splits,
        expand: ExpandRule::None,
        needs: Needs::NONE,
        handler: lsp_diagnostics,
    },
    // The `:map` family — parsed by `keymap::parse_runtime_map_command`, which
    // accepts these exact verbs only (no abbreviations). `min_prefix` equals
    // the name length so the shared lookup never prefix-matches one.
    map_verb("map", 3),
    map_verb("noremap", 7),
    map_verb("nm", 2),
    map_verb("nmap", 4),
    map_verb("nnoremap", 8),
    map_verb("nunmap", 6),
    map_verb("nmapclear", 9),
    map_verb("vmap", 4),
    map_verb("vnoremap", 8),
    map_verb("vunmap", 6),
    map_verb("vmapclear", 9),
    map_verb("xmap", 4),
    map_verb("xnoremap", 8),
    map_verb("xunmap", 6),
    map_verb("xmapclear", 9),
    map_verb("imap", 4),
    map_verb("inoremap", 8),
    map_verb("iunmap", 6),
    map_verb("imapclear", 9),
    map_verb("omap", 4),
    map_verb("onoremap", 8),
    map_verb("ounmap", 6),
    map_verb("omapclear", 9),
    map_verb("cmap", 4),
    map_verb("cnoremap", 8),
    map_verb("cunmap", 6),
    map_verb("cmapclear", 9),
    map_verb("tmap", 4),
    map_verb("tnoremap", 8),
    map_verb("tunmap", 6),
    map_verb("tmapclear", 9),
    map_verb("unmap", 5),
    map_verb("mapclear", 8),
];

/// A `:map`-family entry: exact name only, no aliases, raw key-notation args.
/// Its `%`/`#` tokens are keystrokes in the right-hand side, so the argument
/// is never expanded.
const fn map_verb(name: &'static str, min_prefix: usize) -> CommandSpec {
    CommandSpec {
        name,
        aliases: &[],
        min_prefix,
        arg: ArgKind::Raw,
        arg_choices: &[],
        range: RangeRule::None,
        bar: BarRule::Splits,
        expand: ExpandRule::None,
        needs: Needs::NONE,
        handler: map,
    }
}

/// Whether the line carries no arguments after the command word.
fn arg_is_blank(line: &str) -> bool {
    split_word(line).1.is_empty()
}

/// Whether the line carries no arguments, or only space-separated ones (the
/// old `x` arm split on `' '`, so a tab sent the line to `hjkl-ex` instead).
fn arg_is_blank_or_space_led(line: &str) -> bool {
    let args = split_word(line).1;
    args.is_empty() || args.starts_with(' ')
}

/// `:write [path]` — the app's `do_save` path (a path writes to that file).
fn write(
    app: &mut App,
    line: &str,
    _origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    let (_word, args) = split_word(line);
    // The old write arm took `:`write``, `:`write`` followed by a space, and
    // `:`write!``; a tab after `write` fell through to `hjkl-ex`. Keep that.
    if !args.is_empty() && !args.starts_with(' ') {
        return Handled::FallThrough;
    }
    save_to(app, args.trim(), false);
    Handled::Done
}

/// `:write! [path]`.
fn write_force(
    app: &mut App,
    line: &str,
    _origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    let (_word, args) = split_word(line);
    save_to(app, args.trim(), true);
    Handled::Done
}

/// Run the app's save with an optional target path.
fn save_to(app: &mut App, path: &str, force: bool) {
    let target = if path.is_empty() {
        None
    } else {
        Some(PathBuf::from(path))
    };
    app.do_save(target, force);
}

/// `:wa[ll]` — write every changed buffer.
fn wall(app: &mut App, line: &str, _origin: Origin, _range: Option<hjkl_ex::LineRange>) -> Handled {
    if !arg_is_blank(line) {
        return Handled::FallThrough;
    }
    app.write_all(false);
    Handled::Done
}

/// `:wa[ll]!`.
fn wall_force(
    app: &mut App,
    line: &str,
    _origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    if !arg_is_blank(line) {
        return Handled::FallThrough;
    }
    app.write_all(true);
    Handled::Done
}

/// `:qa[ll]` — quit all without writing.
fn qall(app: &mut App, line: &str, _origin: Origin, _range: Option<hjkl_ex::LineRange>) -> Handled {
    if !arg_is_blank(line) {
        return Handled::FallThrough;
    }
    app.quit_all(false);
    Handled::Done
}

/// `:qa[ll]!`.
fn qall_force(
    app: &mut App,
    line: &str,
    _origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    if !arg_is_blank(line) {
        return Handled::FallThrough;
    }
    app.quit_all(true);
    Handled::Done
}

/// `:wqa[ll]` / `:xa[ll]` — write every changed buffer, then quit.
fn wqall(
    app: &mut App,
    line: &str,
    _origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    if !arg_is_blank(line) {
        return Handled::FallThrough;
    }
    app.write_quit_all(false);
    Handled::Done
}

/// `:wqa[ll]!` / `:xa[ll]!`.
fn wqall_force(
    app: &mut App,
    line: &str,
    _origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    if !arg_is_blank(line) {
        return Handled::FallThrough;
    }
    app.write_quit_all(true);
    Handled::Done
}

/// `:x[it]` — write the buffer only when it is modified, then quit.
fn x(app: &mut App, line: &str, origin: Origin, _range: Option<hjkl_ex::LineRange>) -> Handled {
    if !arg_is_blank_or_space_led(line) {
        return Handled::FallThrough;
    }
    let save = app.active_is_dirty();
    app.handle_ex_effect(hjkl_ex::ExEffect::Quit { force: false, save }, origin);
    Handled::Done
}

/// `:x[it]!`.
fn x_force(
    app: &mut App,
    line: &str,
    origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    if !arg_is_blank_or_space_led(line) {
        return Handled::FallThrough;
    }
    let save = app.active_is_dirty();
    app.handle_ex_effect(hjkl_ex::ExEffect::Quit { force: true, save }, origin);
    Handled::Done
}

/// `:b#` — switch to the previously active buffer.
fn buffer_alt(
    app: &mut App,
    line: &str,
    _origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    if !arg_is_blank(line) {
        return Handled::FallThrough;
    }
    app.buffer_alt();
    Handled::Done
}

/// `:debug [on|off]` — toggle or set the global debug flag.
fn debug(
    app: &mut App,
    line: &str,
    _origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    match split_word(line).1 {
        "" => {
            app.debug_mode = !app.debug_mode;
            app.bus.info(format!(
                "debug mode {}",
                if app.debug_mode { "on" } else { "off" }
            ));
        }
        " on" => {
            app.debug_mode = true;
            app.bus.info("debug mode on");
        }
        " off" => {
            app.debug_mode = false;
            app.bus.info("debug mode off");
        }
        _ => return Handled::FallThrough,
    }
    Handled::Done
}

/// `:LspDiagnostics` — open the LSP diagnostics picker (the old `:lopen`
/// action; vim's `:lopen` belongs to the location list).
fn lsp_diagnostics(
    app: &mut App,
    _line: &str,
    _origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    app.open_diag_picker();
    app.sync_viewport_from_editor();
    Handled::Done
}

/// `:set ...` — host-owned tokens, then `background=` tokens, then the
/// engine's `:set` (which persists a clean apply back to the config file).
fn set(app: &mut App, line: &str, origin: Origin, _range: Option<hjkl_ex::LineRange>) -> Handled {
    let (_word, args) = split_word(line);
    // Only a space after `set` reached the old `set ` interception; bare
    // `:set` (the engine lists options) and tab-separated forms did not.
    if !args.starts_with(' ') {
        return Handled::FallThrough;
    }
    let body = args[1..].trim();
    let intercepted = if body.is_empty() {
        SetLine::PassThrough
    } else {
        crate::set_tokens::intercept_set_tokens(body, app)
    };
    let rebuilt: String;
    let cmd: &str = match intercepted {
        SetLine::PassThrough => line,
        SetLine::Swallow => return Handled::Done,
        SetLine::Rebuild(rebuilt_line) => {
            rebuilt = rebuilt_line;
            &rebuilt
        }
    };

    // `:set background=`/`:set bg=` are host state the theme reloads, and vim
    // lets them share the line with other options (`:set background=light nu`).
    // Apply them token by token and hand the remaining tokens to the engine's
    // `:set`; a bad value stops the line, as vim stops at the failing option.
    let (_word, args) = split_word(cmd);
    let mut remaining: Vec<&str> = Vec::new();
    let mut any_background = false;
    for token in args.split_whitespace() {
        if let Some(value) = background_value(token) {
            any_background = true;
            if !apply_background(app, value) {
                return Handled::Done;
            }
        } else {
            remaining.push(token);
        }
    }
    if !any_background {
        app.dispatch_ex_fallthrough(cmd, origin);
        return Handled::Done;
    }
    if remaining.is_empty() {
        return Handled::Done;
    }
    let rest_line = format!("set {}", remaining.join(" "));
    app.dispatch_ex_fallthrough(&rest_line, origin);
    Handled::Done
}

/// The value of a `background=<value>` or `bg=<value>` `:set` token, or `None`
/// when `token` is not a background token (`:set background = light` is not a
/// `background=` token, and vim rejects it too).
fn background_value(token: &str) -> Option<&str> {
    token
        .strip_prefix("background=")
        .or_else(|| token.strip_prefix("bg="))
}

/// Apply one `:set background=` value, reporting an error for anything but
/// vim's `dark`/`light`. Returns `false` after reporting so the caller stops
/// the rest of the line, as vim stops at the failing token.
fn apply_background(app: &mut App, value: &str) -> bool {
    match value {
        "dark" => {
            app.apply_colorscheme("dark");
            app.bus.info("background=dark");
            true
        }
        "light" => {
            app.apply_colorscheme("light");
            app.bus.info("background=light");
            true
        }
        other => {
            app.bus
                .error(format!("E: unknown background value: {other}"));
            false
        }
    }
}

/// A `:map`-family verb — the parser reads the whole line itself.
fn map(app: &mut App, line: &str, _origin: Origin, _range: Option<hjkl_ex::LineRange>) -> Handled {
    if app.try_handle_runtime_map(line) {
        Handled::Done
    } else {
        Handled::FallThrough
    }
}
