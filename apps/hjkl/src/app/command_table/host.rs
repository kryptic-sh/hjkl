//! The host commands that moved off `hjkl_ex::HostRegistry` and onto the app's
//! one command table. Each handler calls the same `App` method the old
//! `HostCmd::run` called and applies the same effect.

use hjkl_ex::{
    ArgKind,
    ExEffect,
};

use super::super::{
    App,
    Origin,
};
use super::{
    BarRule,
    CommandSpec,
    ExpandRule,
    Handled,
    Handler,
    Needs,
    RangeRule,
    ShellRule,
    SpecialRule,
    split_word,
};

/// One host entry: no range, `|` splits, a literal argument (`%`/`#` stay as
/// typed) and no declared needs.
const fn spec(
    name: &'static str,
    aliases: &'static [&'static str],
    min_prefix: usize,
    arg: ArgKind,
    arg_choices: &'static [&'static str],
    handler: Handler,
) -> CommandSpec {
    spec_rules(
        name,
        aliases,
        min_prefix,
        arg,
        arg_choices,
        HostRules {
            needs: Needs::NONE,
            expand: ExpandRule::None,
        },
        handler,
    )
}

/// One host entry that declares [`Needs`] with a literal argument.
const fn spec_needs(
    name: &'static str,
    aliases: &'static [&'static str],
    min_prefix: usize,
    arg: ArgKind,
    arg_choices: &'static [&'static str],
    needs: Needs,
    handler: Handler,
) -> CommandSpec {
    spec_rules(
        name,
        aliases,
        min_prefix,
        arg,
        arg_choices,
        HostRules {
            needs,
            expand: ExpandRule::None,
        },
        handler,
    )
}

/// The rules a host entry declares: its [`Needs`] and its `%` expansion rule.
struct HostRules {
    needs: Needs,
    expand: ExpandRule,
}

/// The shared host-entry constructor.
const fn spec_rules(
    name: &'static str,
    aliases: &'static [&'static str],
    min_prefix: usize,
    arg: ArgKind,
    arg_choices: &'static [&'static str],
    rules: HostRules,
    handler: Handler,
) -> CommandSpec {
    CommandSpec {
        name,
        aliases,
        min_prefix,
        arg,
        arg_choices,
        range: RangeRule::None,
        bar: BarRule::Splits,
        expand: rules.expand,
        needs: rules.needs,
        handler,
    }
}

/// Apply a host command's [`ExEffect`] the way the old host-registry step in
/// `dispatch_ex_fallthrough` did: sync the viewport, then handle the effect.
fn done(app: &mut App, effect: ExEffect, origin: Origin) -> Handled {
    app.sync_viewport_from_editor();
    app.handle_ex_effect(effect, origin);
    Handled::Done
}

/// `:tabnext` / `:tabn` — cycle to the next tab, wrapping around.
fn tabnext(
    app: &mut App,
    _line: &str,
    origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    app.do_tabnext();
    done(app, ExEffect::Ok, origin)
}

/// `:split` / `:sp` — open a horizontal split (optional file arg).
fn split(app: &mut App, line: &str, origin: Origin, _range: Option<hjkl_ex::LineRange>) -> Handled {
    let (_word, args) = split_word(line);
    app.do_split(args.trim());
    done(app, ExEffect::Ok, origin)
}

/// `:vsplit` / `:vsp` — open a vertical split (optional file arg).
fn vsplit(
    app: &mut App,
    line: &str,
    origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    let (_word, args) = split_word(line);
    app.do_vsplit(args.trim());
    done(app, ExEffect::Ok, origin)
}

/// `:close` / `:clo` — close the focused window.
fn close(
    app: &mut App,
    _line: &str,
    origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    app.close_focused_window();
    done(app, ExEffect::Ok, origin)
}

/// `:tabnew` / `:tabedit` / `:tabe` — open a new tab (optional file arg).
fn tabnew(
    app: &mut App,
    line: &str,
    origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    let (_word, args) = split_word(line);
    app.do_tabnew(args.trim());
    done(app, ExEffect::Ok, origin)
}

/// `:tabprevious` / `:tabp` / `:tabN` / `:tabNext` — cycle to the previous tab,
/// wrapping. The canonical name MUST be the full vim word so prefix matching
/// (`name.starts_with(typed)`) accepts the full `:tabprevious` form — not just
/// `:tabprev` (#263).
fn tabprevious(
    app: &mut App,
    _line: &str,
    origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    app.do_tabprev();
    done(app, ExEffect::Ok, origin)
}

/// `:tabclose` / `:tabc` — close the current tab.
fn tabclose(
    app: &mut App,
    _line: &str,
    origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    app.do_tabclose();
    done(app, ExEffect::Ok, origin)
}

/// `:tabmove` — reorder the current tab (optional N/+N/-N arg).
fn tabmove(
    app: &mut App,
    line: &str,
    origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    let (_word, args) = split_word(line);
    app.do_tabmove(args.trim());
    done(app, ExEffect::Ok, origin)
}

/// `:only` / `:on` — close all windows except the focused one.
fn only(app: &mut App, _line: &str, origin: Origin, _range: Option<hjkl_ex::LineRange>) -> Handled {
    app.only_focused_window();
    done(app, ExEffect::Ok, origin)
}

/// `:bnext` / `:bn` — advance to the next buffer slot, wrapping.
fn bnext(
    app: &mut App,
    _line: &str,
    origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    app.buffer_next();
    done(app, ExEffect::Ok, origin)
}

/// `:bprevious` / `:bp` / `:bNext` — retreat to the previous buffer slot,
/// wrapping.
fn bprevious(
    app: &mut App,
    _line: &str,
    origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    app.buffer_prev();
    done(app, ExEffect::Ok, origin)
}

/// `:bfirst` / `:bf` — jump to the first buffer slot (index 0).
fn bfirst(
    app: &mut App,
    _line: &str,
    origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    app.switch_to(0);
    done(app, ExEffect::Ok, origin)
}

/// `:blast` / `:bl` — jump to the last buffer slot.
fn blast(
    app: &mut App,
    _line: &str,
    origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    let last = app.slots.len().saturating_sub(1);
    app.switch_to(last);
    done(app, ExEffect::Ok, origin)
}

/// `:buffers` / `:ls` / `:files` — display the buffer list in the status area.
fn buffers(
    app: &mut App,
    _line: &str,
    origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    let info = app.list_buffers();
    done(app, ExEffect::Info(info), origin)
}

/// `:clipboard` — display the clipboard backend capabilities.
fn clipboard(
    app: &mut App,
    _line: &str,
    origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    let info = app.clipboard_status();
    done(app, ExEffect::Info(info), origin)
}

/// `:picker` — open the fuzzy file picker.
fn picker(
    app: &mut App,
    _line: &str,
    origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    app.open_picker();
    done(app, ExEffect::Ok, origin)
}

/// `:rg [pattern]` — open the ripgrep content-search picker.
fn rg(app: &mut App, line: &str, origin: Origin, _range: Option<hjkl_ex::LineRange>) -> Handled {
    let (_word, args) = split_word(line);
    let args = args.trim();
    let pattern = if args.is_empty() { None } else { Some(args) };
    app.open_grep_picker(pattern);
    done(app, ExEffect::Ok, origin)
}

/// `:b [num|name]` — switch to a buffer by 1-based index or filename fragment.
fn b(app: &mut App, line: &str, origin: Origin, _range: Option<hjkl_ex::LineRange>) -> Handled {
    let (_word, args) = split_word(line);
    let arg = args.trim();
    if arg.is_empty() {
        return done(
            app,
            ExEffect::Error("E94: No matching buffer".into()),
            origin,
        );
    }
    if arg.chars().all(|c| c.is_ascii_digit()) {
        let n: usize = arg.parse().unwrap_or(0);
        // Buffer numbers are raw 1-based slot indices (matches `:ls`'s
        // `i + 1` numbering, which is never renumbered/compacted around
        // the special panes). NO special slot is a valid `:b N` target —
        // every one of them is excluded from `:ls`'s listing and
        // `switch_to` silently no-ops on all of them — so treat them the
        // same as out-of-range.
        let is_valid = n != 0 && app.slots.get(n - 1).is_some_and(|s| !s.is_special());
        if !is_valid {
            return done(
                app,
                ExEffect::Error(format!("E86: Buffer {n} does not exist")),
                origin,
            );
        }
        app.switch_to(n - 1);
    } else {
        let arg_lower = arg.to_lowercase();
        let matches: Vec<usize> = app
            .slots
            .iter()
            .enumerate()
            .filter(|(_, s)| {
                // Match the whole buffer name (not only its last component):
                // an expanded `:b %`/`:b #` argument is the full path, and
                // vim matches the buffer name as a pattern.
                s.filename
                    .as_ref()
                    .is_some_and(|p| p.to_string_lossy().to_lowercase().contains(&arg_lower))
            })
            .map(|(i, _)| i)
            .collect();
        match matches.len() {
            0 => {
                return done(
                    app,
                    ExEffect::Error(format!("E94: No matching buffer for {arg}")),
                    origin,
                );
            }
            1 => {
                app.switch_to(matches[0]);
            }
            _ => {
                return done(
                    app,
                    ExEffect::Error(format!("E93: More than one match for {arg}")),
                    origin,
                );
            }
        }
    }
    done(app, ExEffect::Ok, origin)
}

/// `:bpicker` — open the buffer picker.
fn bpicker(
    app: &mut App,
    _line: &str,
    origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    app.open_buffer_picker();
    done(app, ExEffect::Ok, origin)
}

/// `:checktime` — reload buffers that changed on disk.
fn checktime(
    app: &mut App,
    _line: &str,
    origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    app.checktime_all();
    done(app, ExEffect::Ok, origin)
}

/// `:DiffOrig` — read-only split with the unified diff of the buffer vs disk
/// (#208).
fn diff_orig(
    app: &mut App,
    _line: &str,
    origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    app.diff_orig();
    done(app, ExEffect::Ok, origin)
}

/// `:diffthis` — mark the focused window for diff mode (#208 Phase 2).
fn diffthis(
    app: &mut App,
    _line: &str,
    origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    app.diff_this();
    done(app, ExEffect::Ok, origin)
}

/// `:diffsplit {file}` — open `{file}` in a vertical split and diff it (#208).
fn diffsplit(
    app: &mut App,
    line: &str,
    origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    let (_word, args) = split_word(line);
    app.diff_split(args.trim());
    done(app, ExEffect::Ok, origin)
}

/// `:diffoff` — remove the focused window from diff mode (#208 Phase 2).
fn diffoff(
    app: &mut App,
    _line: &str,
    origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    app.diff_off();
    done(app, ExEffect::Ok, origin)
}

/// `:vnew` — open a vertical split with a fresh empty unnamed buffer.
fn vnew(app: &mut App, _line: &str, origin: Origin, _range: Option<hjkl_ex::LineRange>) -> Handled {
    app.do_vnew();
    done(app, ExEffect::Ok, origin)
}

/// `:new` — open a horizontal split with a fresh empty unnamed buffer.
fn new(app: &mut App, _line: &str, origin: Origin, _range: Option<hjkl_ex::LineRange>) -> Handled {
    app.do_new();
    done(app, ExEffect::Ok, origin)
}

/// `:tabfirst` / `:tabrewind` / `:tabr` — jump to the first tab.
fn tabfirst(
    app: &mut App,
    _line: &str,
    origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    app.do_tabfirst();
    done(app, ExEffect::Ok, origin)
}

/// `:tablast` — jump to the last tab.
fn tablast(
    app: &mut App,
    _line: &str,
    origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    app.do_tablast();
    done(app, ExEffect::Ok, origin)
}

/// `:tabonly` / `:tabo` — close all tabs except the current one.
fn tabonly(
    app: &mut App,
    _line: &str,
    origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    app.do_tabonly();
    done(app, ExEffect::Ok, origin)
}

/// `:tabs` — show an info popup listing all tabs.
fn tabs(app: &mut App, _line: &str, origin: Origin, _range: Option<hjkl_ex::LineRange>) -> Handled {
    app.do_tabs();
    done(app, ExEffect::Ok, origin)
}

/// Parse a resize argument string (`"+N"`, `"-N"`, or `"N"`) into an i32 delta.
fn parse_resize_arg(arg: &str) -> Option<i32> {
    let arg = arg.trim();
    if arg.is_empty() {
        return None;
    }
    if let Some(rest) = arg.strip_prefix('+') {
        rest.trim().parse::<i32>().ok()
    } else if let Some(rest) = arg.strip_prefix('-') {
        rest.trim().parse::<i32>().ok().map(|n| -n)
    } else {
        arg.parse::<i32>().ok()
    }
}

/// `:resize [+|-]N` — adjust focused window height.
fn resize(
    app: &mut App,
    line: &str,
    origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    let (_word, args) = split_word(line);
    if let Some(delta) = parse_resize_arg(args.trim()) {
        app.resize_height(delta);
        done(app, ExEffect::Ok, origin)
    } else {
        done(
            app,
            ExEffect::Error("E: invalid resize argument".into()),
            origin,
        )
    }
}

/// `:vertical resize [+|-]N` / `:vert res [+|-]N` — adjust focused window width.
///
/// `split_word` gives name=`"vertical"` (or `"vert"`), args=`"resize +5"` etc.
/// We strip the leading `resize`/`res` sub-word and parse the delta.
fn vertical(
    app: &mut App,
    line: &str,
    origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    let (_word, args) = split_word(line);
    let args = args.trim();
    // Strip the mandatory "resize"/"res" sub-word; defer if absent.
    let Some(rest) = args
        .strip_prefix("resize")
        .or_else(|| args.strip_prefix("res"))
    else {
        return Handled::FallThrough;
    };
    if let Some(delta) = parse_resize_arg(rest) {
        app.resize_width(delta);
        done(app, ExEffect::Ok, origin)
    } else {
        done(
            app,
            ExEffect::Error("E: invalid resize argument".into()),
            origin,
        )
    }
}

/// `:Rename <newname>` — LSP symbol rename.
fn rename(
    app: &mut App,
    line: &str,
    origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    let (_word, args) = split_word(line);
    let new_name = args.trim().to_string();
    if new_name.is_empty() {
        // TODO: open prompt-based rename UI (Phase 6).
        done(
            app,
            ExEffect::Error("E: usage: :Rename <newname>".into()),
            origin,
        )
    } else {
        app.lsp_rename(new_name);
        done(app, ExEffect::Ok, origin)
    }
}

/// `:LspFormat` / `:Format` — LSP whole-file format.
fn lsp_format(
    app: &mut App,
    _line: &str,
    origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    // TODO: range formatting when invoked from visual mode (Phase 6).
    app.lsp_format();
    done(app, ExEffect::Ok, origin)
}

/// `:GitDiff` — preview the git hunk under the cursor in an info popup (#115).
fn git_diff(
    app: &mut App,
    _line: &str,
    origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    app.git_show_hunk_diff();
    done(app, ExEffect::Ok, origin)
}

/// `:GitStage` — stage the git hunk under the cursor into the index (#115).
fn git_stage(
    app: &mut App,
    _line: &str,
    origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    app.git_stage_hunk_at_cursor();
    done(app, ExEffect::Ok, origin)
}

/// `:GitRevert` — discard the git hunk under the cursor, restoring HEAD (#115).
fn git_revert(
    app: &mut App,
    _line: &str,
    origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    app.git_revert_hunk_at_cursor();
    done(app, ExEffect::Ok, origin)
}

/// `:GitUnstage` — unstage the staged git hunk under the cursor from the index
/// (#115).
fn git_unstage(
    app: &mut App,
    _line: &str,
    origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    app.git_unstage_hunk_at_cursor();
    done(app, ExEffect::Ok, origin)
}

/// `:GitBlame` — toggle the left-side git blame column for the active buffer
/// (#202).
fn git_blame(
    app: &mut App,
    _line: &str,
    origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    app.toggle_blame_column();
    done(app, ExEffect::Ok, origin)
}

/// `:LspCodeAction` / `:CodeAction` — LSP code actions.
fn lsp_code_action(
    app: &mut App,
    _line: &str,
    origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    app.lsp_code_actions();
    done(app, ExEffect::Ok, origin)
}

/// `:LspInfo` — display LSP server status.
fn lsp_info(
    app: &mut App,
    _line: &str,
    origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    app.show_lsp_info();
    done(app, ExEffect::Ok, origin)
}

/// `:Anvil [install|uninstall|update] [name]` — plugin manager.
///
/// # Security: gated on the shell policy, like `:!`
///
/// Anvil installs download archives and run package-manager build scripts
/// (`cargo`/`npm`/`pip`/`go`), so they are shell-out in disguise. The entry
/// declares `ShellRule::ShellCommands`, so the dispatch needs gate refuses the
/// whole surface (install/uninstall/update and the no-arg picker, whose
/// selection triggers installs) in `--embed` / `--nvim-api` / `--headless`
/// mode unless the host passed `--allow-shell`, before this handler runs.
/// Auditors: the shell gate lives in `crates/hjkl-ex/src/builtins/needs.rs`
/// (`Needs::refuse` / `SHELL_COMMANDS_DISABLED`) — same policy; `:!`,
/// `:grep`/`:lgrep` and `:make`/`:lmake` print this same `E: ` message (the
/// app-table `ShellRule::ShellOut` entries print `SHELL_OUT_DISABLED`).
fn anvil(app: &mut App, line: &str, origin: Origin, _range: Option<hjkl_ex::LineRange>) -> Handled {
    let (_word, args) = split_word(line);
    let parts: Vec<&str> = args.split_whitespace().collect();
    match parts.as_slice() {
        [] => {
            app.open_anvil_picker();
            done(app, ExEffect::Ok, origin)
        }
        ["install", name] => {
            app.anvil_install(name);
            done(app, ExEffect::Ok, origin)
        }
        ["uninstall", name] => {
            app.anvil_uninstall(name);
            done(app, ExEffect::Ok, origin)
        }
        ["update"] => {
            app.anvil_update_all();
            done(app, ExEffect::Ok, origin)
        }
        ["update", name] => {
            app.anvil_update(name);
            done(app, ExEffect::Ok, origin)
        }
        _ => done(
            app,
            ExEffect::Error("usage: :Anvil [install|uninstall|update] [name]".into()),
            origin,
        ),
    }
}

/// `:notifications` / `:notif` — dump the notification ring as an info popup.
///
/// Newest entry first. Format: `[-HH:MM:SS] [SEVERITY] body`.
fn notifications(
    app: &mut App,
    _line: &str,
    origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    use std::time::SystemTime;
    let now = SystemTime::now();
    let entries: Vec<String> = app
        .bus
        .history()
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .map(|h| {
            let elapsed = now.duration_since(h.ts).map_or_else(
                |_| "?".to_string(),
                |d| {
                    let secs = d.as_secs();
                    format!(
                        "-{:02}:{:02}:{:02}",
                        secs / 3600,
                        (secs % 3600) / 60,
                        secs % 60
                    )
                },
            );
            format!(
                "[{}] [{}] {}",
                elapsed,
                h.severity.label(),
                h.display_body()
            )
        })
        .collect();
    let content = if entries.is_empty() {
        "(no notifications)".to_string()
    } else {
        entries.join("\n")
    };
    done(app, ExEffect::Info(content), origin)
}

/// `:syntax [on|off|enable|disable|...]` — toggle bonsai syntax highlighting.
///
/// `on`/`enable` re-attaches grammars for every open slot's path and triggers
/// a fresh recompute. `off`/`disable` clears installed spans on every slot
/// and short-circuits future parses. Other args (e.g. `:syntax sync`,
/// `:syntax clear`) are accepted as no-ops for vim parity. Bare `:syntax`
/// reports current state.
fn syntax(
    app: &mut App,
    line: &str,
    origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    let (_word, args) = split_word(line);
    let arg = args.trim();
    if arg.is_empty() {
        let state = if app.syntax_enabled { "ON" } else { "OFF" };
        return done(app, ExEffect::Info(format!("syntax: {state}")), origin);
    }
    match arg.to_ascii_lowercase().as_str() {
        "on" | "enable" => {
            app.set_syntax_enabled(true);
            done(app, ExEffect::Ok, origin)
        }
        "off" | "disable" => {
            app.set_syntax_enabled(false);
            done(app, ExEffect::Ok, origin)
        }
        // Vim-permissive: accept other subcommands (`sync`, `clear`,
        // `reset`, language names, …) as no-ops rather than errors.
        _ => done(app, ExEffect::Ok, origin),
    }
}

/// `:colorscheme [name]` / `:colo` — switch the active theme (UI chrome +
/// syntax). Any registered scheme (`theme::bundled_theme_names()`:
/// dark/light/tokyonight/catppuccin/gruvbox/nord/dracula/onedark) is accepted;
/// unknown names → `E185`. Bare `:colorscheme` (or `?`) reports the current
/// scheme.
fn colorscheme(
    app: &mut App,
    line: &str,
    origin: Origin,
    _range: Option<hjkl_ex::LineRange>,
) -> Handled {
    let (_word, args) = split_word(line);
    let arg = args.split_whitespace().next().unwrap_or("");
    match arg {
        "" | "?" => {
            let cur = app.colorscheme.clone();
            app.bus.info(format!("colorscheme {cur}"));
        }
        name if crate::theme::load_named(name).is_some() => {
            app.apply_colorscheme(name);
            app.bus.info(format!("colorscheme {name}"));
        }
        other => {
            let avail = crate::theme::bundled_theme_names().join(", ");
            app.bus.error(format!(
                "E185: cannot find colorscheme '{other}' (available: {avail})"
            ));
        }
    }
    done(app, ExEffect::Ok, origin)
}

/// The host command table, in the old registry's registration order.
pub(super) static ENTRIES: &[CommandSpec] = &[
    // Phase 4a
    spec("tabnext", &["tabn"], 4, ArgKind::None, &[], tabnext),
    // Phase 4b
    spec_rules(
        "split",
        &["sp"],
        2,
        ArgKind::Path,
        &[],
        HostRules {
            needs: Needs {
                window: true,
                ..Needs::NONE
            },
            expand: ExpandRule::Args,
        },
        split,
    ),
    spec_rules(
        "vsplit",
        &["vsp"],
        2,
        ArgKind::Path,
        &[],
        HostRules {
            needs: Needs {
                window: true,
                ..Needs::NONE
            },
            expand: ExpandRule::Args,
        },
        vsplit,
    ),
    spec("close", &["clo"], 3, ArgKind::None, &[], close),
    spec_rules(
        "tabnew",
        &["tabedit", "tabe"],
        4,
        ArgKind::Path,
        &[],
        HostRules {
            needs: Needs::NONE,
            expand: ExpandRule::Args,
        },
        tabnew,
    ),
    spec(
        "tabprevious",
        &["tabN", "tabNext"],
        4,
        ArgKind::None,
        &[],
        tabprevious,
    ),
    spec("tabclose", &["tabc"], 4, ArgKind::None, &[], tabclose),
    spec("tabmove", &[], 4, ArgKind::Raw, &[], tabmove),
    spec_needs(
        "only",
        &["on"],
        2,
        ArgKind::None,
        &[],
        Needs {
            special: SpecialRule::NotCmdlineWindow,
            ..Needs::NONE
        },
        only,
    ),
    // Phase 4c
    spec("bnext", &["bn"], 2, ArgKind::None, &[], bnext),
    spec(
        "bprevious",
        &["bp", "bNext"],
        2,
        ArgKind::None,
        &[],
        bprevious,
    ),
    spec("bfirst", &["bf"], 2, ArgKind::None, &[], bfirst),
    spec("blast", &["bl"], 2, ArgKind::None, &[], blast),
    spec("buffers", &["ls", "files"], 2, ArgKind::None, &[], buffers),
    spec("clipboard", &[], 4, ArgKind::None, &[], clipboard),
    // Phase 4d2
    spec("picker", &[], 6, ArgKind::None, &[], picker),
    // `:rg` runs a grep program through the picker's source.
    spec_needs(
        "rg",
        &[],
        2,
        ArgKind::Raw,
        &[],
        Needs {
            shell: ShellRule::ShellOut,
            ..Needs::NONE
        },
        rg,
    ),
    spec_rules(
        "b",
        &[],
        1,
        ArgKind::View,
        &[],
        HostRules {
            needs: Needs::NONE,
            expand: ExpandRule::Args,
        },
        b,
    ),
    spec("bpicker", &[], 6, ArgKind::None, &[], bpicker),
    // `:checktime` reads the active buffer's file by name (`checktime_slot`
    // calls `resolve_read_path`), so dispatch refuses an escaping name first.
    spec_needs(
        "checktime",
        &[],
        5,
        ArgKind::None,
        &[],
        Needs {
            file: true,
            ..Needs::NONE
        },
        checktime,
    ),
    // `:DiffOrig` reads the active buffer's file by name.
    spec_needs(
        "DiffOrig",
        &[],
        "DiffOrig".len(),
        ArgKind::None,
        &[],
        Needs {
            file: true,
            ..Needs::NONE
        },
        diff_orig,
    ),
    spec("diffthis", &[], 5, ArgKind::None, &[], diffthis),
    spec_rules(
        "diffsplit",
        &[],
        5,
        ArgKind::Path,
        &[],
        HostRules {
            needs: Needs::NONE,
            expand: ExpandRule::Args,
        },
        diffsplit,
    ),
    spec("diffoff", &[], 5, ArgKind::None, &[], diffoff),
    spec_rules(
        "vnew",
        &[],
        4,
        ArgKind::None,
        &[],
        HostRules {
            needs: Needs {
                window: true,
                ..Needs::NONE
            },
            expand: ExpandRule::Args,
        },
        vnew,
    ),
    spec_rules(
        "new",
        &[],
        3,
        ArgKind::None,
        &[],
        HostRules {
            needs: Needs {
                window: true,
                ..Needs::NONE
            },
            expand: ExpandRule::Args,
        },
        new,
    ),
    spec(
        "tabfirst",
        &["tabrewind", "tabr"],
        4,
        ArgKind::None,
        &[],
        tabfirst,
    ),
    spec("tablast", &[], 4, ArgKind::None, &[], tablast),
    // Phase 4f
    spec("tabonly", &["tabo"], 4, ArgKind::None, &[], tabonly),
    spec("tabs", &[], 4, ArgKind::None, &[], tabs),
    spec("resize", &[], 6, ArgKind::Raw, &[], resize),
    spec("vertical", &["vert"], 4, ArgKind::Raw, &[], vertical),
    spec("Rename", &[], 6, ArgKind::Raw, &[], rename),
    spec("LspFormat", &["Format"], 9, ArgKind::None, &[], lsp_format),
    // The git commands read the active buffer's file by name; Stage, Unstage
    // and Revert also run `git apply`.
    spec_needs(
        "GitDiff",
        &[],
        "GitDiff".len(),
        ArgKind::None,
        &[],
        Needs {
            file: true,
            ..Needs::NONE
        },
        git_diff,
    ),
    spec_needs(
        "GitStage",
        &[],
        "GitStage".len(),
        ArgKind::None,
        &[],
        Needs {
            shell: ShellRule::ShellOut,
            file: true,
            ..Needs::NONE
        },
        git_stage,
    ),
    spec_needs(
        "GitRevert",
        &[],
        "GitRevert".len(),
        ArgKind::None,
        &[],
        Needs {
            shell: ShellRule::ShellOut,
            file: true,
            ..Needs::NONE
        },
        git_revert,
    ),
    spec_needs(
        "GitUnstage",
        &[],
        "GitUnstage".len(),
        ArgKind::None,
        &[],
        Needs {
            shell: ShellRule::ShellOut,
            file: true,
            ..Needs::NONE
        },
        git_unstage,
    ),
    // `:GitBlame`'s unreadable-name guard fires only when blame is turned on,
    // so it stays in `toggle_blame_column` rather than at the gate.
    spec(
        "GitBlame",
        &[],
        "GitBlame".len(),
        ArgKind::None,
        &[],
        git_blame,
    ),
    spec(
        "LspCodeAction",
        &["CodeAction"],
        13,
        ArgKind::None,
        &[],
        lsp_code_action,
    ),
    spec("LspInfo", &[], 7, ArgKind::None, &[], lsp_info),
    // `:Anvil` installs run package-manager build scripts: shell-out in
    // disguise, gated on the shell policy like `:!` and `:make`.
    spec_needs(
        "Anvil",
        &[],
        5,
        ArgKind::Enum,
        &["install", "uninstall", "update"],
        Needs {
            shell: ShellRule::ShellCommands,
            ..Needs::NONE
        },
        anvil,
    ),
    spec(
        "notifications",
        &["notif"],
        5,
        ArgKind::None,
        &[],
        notifications,
    ),
    spec(
        "syntax",
        &[],
        3,
        ArgKind::Enum,
        &["disable", "enable", "off", "on"],
        syntax,
    ),
    spec(
        "colorscheme",
        &[],
        4,
        ArgKind::Colorscheme,
        &[],
        colorscheme,
    ),
];
