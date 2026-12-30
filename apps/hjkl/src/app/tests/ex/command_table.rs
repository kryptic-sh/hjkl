//! The app's command table: its names, its lookup, and the commands it
//! carries where the old dispatch chain matched them by hand.

use super::super::*;
use super::app_with_file;

use crate::app::command_table::{
    self as table,
    BarRule,
    ExpandRule,
    Needs,
    RangeRule,
    ShellRule,
    SpecialRule,
};

#[test]
fn table_names_and_aliases_are_unique() {
    let mut seen: std::collections::HashMap<&str, &str> = std::collections::HashMap::new();
    for spec in table::entries() {
        for word in std::iter::once(spec.name).chain(spec.aliases.iter().copied()) {
            if let Some(other) = seen.insert(word, spec.name) {
                panic!("`{word}` is claimed by both `{other}` and `{}`", spec.name);
            }
        }
    }
}

#[test]
fn every_name_and_alias_looks_up_to_its_own_entry() {
    for spec in table::entries() {
        for word in std::iter::once(spec.name).chain(spec.aliases.iter().copied()) {
            let found = table::lookup(word).unwrap_or_else(|| panic!("`{word}` must resolve"));
            assert_eq!(
                found.name, spec.name,
                "`{word}` resolved to `{}` instead of `{}`",
                found.name, spec.name
            );
        }
    }
}

/// No prefix of an entry's name resolves to a different entry: it reaches that
/// entry, is ambiguous (`None`), or is another entry's exact name/alias — the
/// same rules `hjkl_ex::Registry::resolve` applied for the names the app
/// shadows.
#[test]
fn no_prefix_resolves_to_a_different_entry() {
    for spec in table::entries() {
        for end in spec.min_prefix..spec.name.len() {
            let prefix = &spec.name[..end];
            let Some(found) = table::lookup(prefix) else {
                continue;
            };
            let exact_of_found = found.name == prefix || found.aliases.contains(&prefix);
            assert!(
                found.name == spec.name || exact_of_found,
                "prefix `{prefix}` of `{}` resolved to `{}`",
                spec.name,
                found.name
            );
        }
    }
}

/// A table word that `hjkl-ex` also resolves exactly must resolve to the same
/// canonical command on both sides: no host alias can silently shadow a
/// different `hjkl-ex` command.
#[test]
fn table_and_ex_registry_agree_on_shared_spellings() {
    let reg = hjkl_ex::default_registry::<crate::host::TuiHost>();
    for spec in table::entries() {
        for word in std::iter::once(spec.name).chain(spec.aliases.iter().copied()) {
            if let Some(ex) = reg.resolve(word) {
                assert_eq!(
                    ex.name, spec.name,
                    "`{word}` is table `{}` but hjkl-ex `{}`",
                    spec.name, ex.name
                );
            }
        }
    }
}

/// Every host command that moved off the host registry (since deleted) kept
/// its name, aliases, abbreviation minimum, argument kind and choices, less the
/// five location-list shadows that were removed.
#[test]
fn the_table_carries_every_moved_host_command() {
    use hjkl_ex::ArgKind;
    type OldHost = (
        &'static str,
        &'static [&'static str],
        usize,
        ArgKind,
        &'static [&'static str],
    );
    let old: &[OldHost] = &[
        ("tabnext", &["tabn"], 4, ArgKind::None, &[]),
        ("split", &["sp"], 2, ArgKind::Path, &[]),
        ("vsplit", &["vsp"], 2, ArgKind::Path, &[]),
        ("close", &["clo"], 3, ArgKind::None, &[]),
        ("tabnew", &["tabedit", "tabe"], 4, ArgKind::Path, &[]),
        ("tabprevious", &["tabN", "tabNext"], 4, ArgKind::None, &[]),
        ("tabclose", &["tabc"], 4, ArgKind::None, &[]),
        ("tabmove", &[], 4, ArgKind::Raw, &[]),
        ("only", &["on"], 2, ArgKind::None, &[]),
        ("bnext", &["bn"], 2, ArgKind::None, &[]),
        ("bprevious", &["bp", "bNext"], 2, ArgKind::None, &[]),
        ("bfirst", &["bf"], 2, ArgKind::None, &[]),
        ("blast", &["bl"], 2, ArgKind::None, &[]),
        ("buffers", &["ls", "files"], 2, ArgKind::None, &[]),
        ("clipboard", &[], 4, ArgKind::None, &[]),
        ("picker", &[], 6, ArgKind::None, &[]),
        ("rg", &[], 2, ArgKind::Raw, &[]),
        ("b", &[], 1, ArgKind::View, &[]),
        ("bpicker", &[], 6, ArgKind::None, &[]),
        ("checktime", &[], 5, ArgKind::None, &[]),
        ("DiffOrig", &[], 8, ArgKind::None, &[]),
        ("diffthis", &[], 5, ArgKind::None, &[]),
        ("diffsplit", &[], 5, ArgKind::Path, &[]),
        ("diffoff", &[], 5, ArgKind::None, &[]),
        ("vnew", &[], 4, ArgKind::None, &[]),
        ("new", &[], 3, ArgKind::None, &[]),
        ("tabfirst", &["tabrewind", "tabr"], 4, ArgKind::None, &[]),
        ("tablast", &[], 4, ArgKind::None, &[]),
        ("tabonly", &["tabo"], 4, ArgKind::None, &[]),
        ("tabs", &[], 4, ArgKind::None, &[]),
        ("resize", &[], 6, ArgKind::Raw, &[]),
        ("vertical", &["vert"], 4, ArgKind::Raw, &[]),
        ("Rename", &[], 6, ArgKind::Raw, &[]),
        ("LspFormat", &["Format"], 9, ArgKind::None, &[]),
        ("GitDiff", &[], 7, ArgKind::None, &[]),
        ("GitStage", &[], 8, ArgKind::None, &[]),
        ("GitRevert", &[], 9, ArgKind::None, &[]),
        ("GitUnstage", &[], 10, ArgKind::None, &[]),
        ("GitBlame", &[], 8, ArgKind::None, &[]),
        ("LspCodeAction", &["CodeAction"], 13, ArgKind::None, &[]),
        ("LspInfo", &[], 7, ArgKind::None, &[]),
        (
            "Anvil",
            &[],
            5,
            ArgKind::Enum,
            &["install", "uninstall", "update"],
        ),
        ("notifications", &["notif"], 5, ArgKind::None, &[]),
        (
            "syntax",
            &[],
            3,
            ArgKind::Enum,
            &["disable", "enable", "off", "on"],
        ),
        ("colorscheme", &[], 4, ArgKind::Colorscheme, &[]),
    ];
    for &(name, aliases, min_prefix, arg, choices) in old {
        let spec = table::lookup(name).unwrap_or_else(|| panic!("`{name}` missing from table"));
        assert_eq!(spec.name, name, "canonical name for `{name}`");
        assert_eq!(spec.aliases, aliases, "`{name}` aliases");
        assert_eq!(spec.min_prefix, min_prefix, "`{name}` min_prefix");
        assert_eq!(spec.arg, arg, "`{name}` argument kind");
        assert_eq!(spec.arg_choices, choices, "`{name}` argument choices");
        for alias in aliases {
            let found = table::lookup(alias).unwrap_or_else(|| panic!("alias `{alias}` missing"));
            assert_eq!(
                found.name, name,
                "alias `{alias}` resolves to `{}`",
                found.name
            );
        }
    }
}

#[test]
fn lsp_diagnostics_is_resolvable_and_unshadowed() {
    let reg = hjkl_ex::default_registry::<crate::host::TuiHost>();
    for word in ["LspDiagnostics", "LspDiag", "LspD"] {
        let spec = table::lookup(word).unwrap_or_else(|| panic!("`{word}` must resolve"));
        assert_eq!(spec.name, "LspDiagnostics");
        let resolved = table::resolve(word).unwrap_or_else(|| panic!("`{word}` must resolve"));
        assert_eq!(resolved.name, "LspDiagnostics");
    }
    for word in ["LspFormat", "LspInfo", "LspCodeAction"] {
        assert_eq!(
            table::lookup(word).map(|spec| spec.name),
            Some(word),
            "`{word}` must keep its own entry"
        );
    }
    assert!(
        reg.resolve("LspDiagnostics").is_none(),
        ":LspDiagnostics is app-only; hjkl-ex must not carry it"
    );
}

#[test]
fn table_abbreviations_resolve_to_the_expected_names() {
    for (word, name) in [
        ("w", "write"),
        ("wr", "write"),
        ("wri", "write"),
        ("writ", "write"),
        ("write", "write"),
        ("w!", "write!"),
        ("write!", "write!"),
        ("wa", "wall"),
        ("wal", "wall"),
        ("wall", "wall"),
        ("wa!", "wall!"),
        ("wall!", "wall!"),
        ("qa", "qall"),
        ("qall", "qall"),
        ("qa!", "qall!"),
        ("qall!", "qall!"),
        ("wqa", "wqall"),
        ("wqal", "wqall"),
        ("wqall", "wqall"),
        ("wqa!", "wqall!"),
        ("wqall!", "wqall!"),
        ("xa", "xall"),
        ("xal", "xall"),
        ("xall", "xall"),
        ("xa!", "xall!"),
        ("xall!", "xall!"),
        ("x", "x"),
        ("xi", "x"),
        ("xit", "x"),
        ("x!", "x!"),
        ("xi!", "x!"),
        ("xit!", "x!"),
        ("se", "set"),
        ("set", "set"),
        ("b#", "b#"),
        ("debug", "debug"),
        ("b", "b"),
        ("sp", "split"),
        ("vsp", "vsplit"),
        ("clo", "close"),
        ("bn", "bnext"),
        ("bp", "bprevious"),
        ("bf", "bfirst"),
        ("bl", "blast"),
        ("ls", "buffers"),
        ("tabn", "tabnext"),
        ("tabN", "tabprevious"),
        ("tabr", "tabfirst"),
        ("colo", "colorscheme"),
        ("syn", "syntax"),
        ("notif", "notifications"),
        ("vert", "vertical"),
        ("LspDiagnostics", "LspDiagnostics"),
        ("LspDiag", "LspDiagnostics"),
        ("LspD", "LspDiagnostics"),
        ("LspFormat", "LspFormat"),
        ("LspInfo", "LspInfo"),
        ("LspCodeAction", "LspCodeAction"),
        ("map", "map"),
        ("nmap", "nmap"),
        ("nnoremap", "nnoremap"),
        ("unmap", "unmap"),
        ("mapclear", "mapclear"),
    ] {
        let spec = table::lookup(word).unwrap_or_else(|| panic!("`:{}` must resolve", word));
        assert_eq!(spec.name, name, "`:{}` resolved to `{}`", word, spec.name);
    }
    for word in [
        "qal",
        "wq",
        "wal!",
        "deb",
        "mapc",
        "setx",
        "substitute",
        "global",
        "Lsp",
        "lopen",
        "lnext",
        "lprev",
        "lfirst",
        "llast",
    ] {
        assert!(
            table::lookup(word).is_none(),
            "`:{}` must not resolve in the app table",
            word
        );
    }
}

/// Every table entry declares exactly the needs it has. One row per entry: a
/// new entry without a row fails, and a row naming no entry fails.
#[test]
fn every_entry_declares_the_needs_it_has() {
    let none = Needs::NONE;
    let window = Needs {
        window: true,
        ..Needs::NONE
    };
    let file = Needs {
        file: true,
        ..Needs::NONE
    };
    let shell_out = Needs {
        shell: ShellRule::ShellOut,
        ..Needs::NONE
    };
    let shell_out_and_file = Needs {
        shell: ShellRule::ShellOut,
        file: true,
        ..Needs::NONE
    };
    let expected: &[(&str, Needs)] = &[
        // App entries.
        ("write", none),
        ("write!", none),
        ("wall", none),
        ("wall!", none),
        // `:qall` declines non-blank args and falls through to `hjkl-ex`
        // (`qall_handler` ignores them), so its E37 check stays in `quit_all`
        // until argument validation lives in the table.
        ("qall", none),
        ("qall!", none),
        ("wqall", none),
        ("wqall!", none),
        ("xall", none),
        ("xall!", none),
        ("x", none),
        ("x!", none),
        ("set", none),
        ("b#", none),
        ("debug", none),
        ("LspDiagnostics", none),
        ("map", none),
        ("noremap", none),
        ("nm", none),
        ("nmap", none),
        ("nnoremap", none),
        ("nunmap", none),
        ("nmapclear", none),
        ("vmap", none),
        ("vnoremap", none),
        ("vunmap", none),
        ("vmapclear", none),
        ("xmap", none),
        ("xnoremap", none),
        ("xunmap", none),
        ("xmapclear", none),
        ("imap", none),
        ("inoremap", none),
        ("iunmap", none),
        ("imapclear", none),
        ("omap", none),
        ("onoremap", none),
        ("ounmap", none),
        ("omapclear", none),
        ("cmap", none),
        ("cnoremap", none),
        ("cunmap", none),
        ("cmapclear", none),
        ("tmap", none),
        ("tnoremap", none),
        ("tunmap", none),
        ("tmapclear", none),
        ("unmap", none),
        ("mapclear", none),
        // Host entries.
        ("tabnext", none),
        ("split", window),
        ("vsplit", window),
        ("close", none),
        ("tabnew", none),
        ("tabprevious", none),
        ("tabclose", none),
        ("tabmove", none),
        (
            "only",
            Needs {
                special: SpecialRule::NotCmdlineWindow,
                ..Needs::NONE
            },
        ),
        ("bnext", none),
        ("bprevious", none),
        ("bfirst", none),
        ("blast", none),
        ("buffers", none),
        ("clipboard", none),
        ("picker", none),
        ("rg", shell_out),
        ("b", none),
        ("bpicker", none),
        // `:checktime` resolves the active buffer's file name (`checktime_slot`
        // reads it back from disk), so it declares the file need.
        ("checktime", file),
        ("DiffOrig", file),
        ("diffthis", none),
        ("diffsplit", none),
        ("diffoff", none),
        ("vnew", window),
        ("new", window),
        ("tabfirst", none),
        ("tablast", none),
        ("tabonly", none),
        ("tabs", none),
        ("resize", none),
        ("vertical", none),
        ("Rename", none),
        ("LspFormat", none),
        ("GitDiff", file),
        ("GitStage", shell_out_and_file),
        ("GitRevert", shell_out_and_file),
        ("GitUnstage", shell_out_and_file),
        // `:GitBlame`'s unreadable-name guard fires only when blame is turned
        // on, so it stays in `toggle_blame_column`.
        ("GitBlame", none),
        ("LspCodeAction", none),
        ("LspInfo", none),
        (
            "Anvil",
            Needs {
                shell: ShellRule::ShellCommands,
                ..Needs::NONE
            },
        ),
        ("notifications", none),
        ("syntax", none),
        ("colorscheme", none),
    ];

    let mut rows: std::collections::HashMap<&str, Needs> = std::collections::HashMap::new();
    for (name, needs) in expected {
        assert!(
            rows.insert(name, *needs).is_none(),
            "duplicate needs row for `{name}`"
        );
    }
    for spec in table::entries() {
        let Some(needs) = rows.remove(spec.name) else {
            panic!("`{}` has no needs row", spec.name);
        };
        assert_eq!(spec.needs, needs, "`{}` needs changed", spec.name);
    }
    let mut stale: Vec<&&str> = rows.keys().collect();
    stale.sort_unstable();
    assert!(
        stale.is_empty(),
        "needs rows name no table entry: {stale:?}"
    );
}

#[test]
fn table_rule_fields_are_declared() {
    let reg = hjkl_ex::default_registry::<crate::host::TuiHost>();
    for spec in table::entries() {
        let expected_range = match spec.name {
            // Vim's `:[range]w[rite]` and `:[range]x[it]` forms take a range.
            "write" | "write!" | "x" | "x!" => RangeRule::Optional,
            _ => RangeRule::None,
        };
        assert_eq!(spec.range, expected_range, "`{}`", spec.name);
        // Probed in neovim 0.13: `:set nu | set rnu`, `:map a b | set nu`
        // and `:unmap a|set nu` all split, and no app entry takes a rest
        // argument, so every entry splits at an unescaped `|`.
        assert_eq!(spec.bar, BarRule::Splits, "`{}`", spec.name);
        assert!(
            spec.min_prefix > 0 && spec.min_prefix <= spec.name.len(),
            "`{}` has min_prefix {} for a {} letter name",
            spec.name,
            spec.min_prefix,
            spec.name.len()
        );
        for end in spec.min_prefix..spec.name.len() {
            let prefix = &spec.name[..end];
            if let Some(ex) = reg.resolve(prefix) {
                // Reaching another entry's exact name or alias is the same
                // exception `no_prefix_resolves_to_a_different_entry` allows.
                let exact_table = table::lookup(prefix)
                    .is_some_and(|found| found.name == prefix || found.aliases.contains(&prefix));
                assert!(
                    ex.name == spec.name || exact_table,
                    "prefix `{prefix}` of `{}` would shadow hjkl-ex `{}`",
                    spec.name,
                    ex.name
                );
            }
        }
    }
}

#[test]
fn the_table_and_hjkl_ex_agree_on_bar_rules() {
    let reg = hjkl_ex::default_registry::<crate::host::TuiHost>();
    let mut shared = 0usize;
    for spec in table::entries() {
        let Some(ex) = reg.resolve(spec.name) else {
            continue;
        };
        shared += 1;
        assert_eq!(
            spec.bar,
            hjkl_ex::bar_rule(ex.name, ""),
            "`{}` has a different bar rule in the app table and hjkl-ex",
            spec.name
        );
    }
    assert_eq!(shared, 14, "expected the shared names, got {shared}");
}

/// A name the app table and `hjkl-ex` both resolve has one expansion rule: the
/// two tables cannot disagree about whether `%` expands.
#[test]
fn the_table_and_hjkl_ex_agree_on_expand_rules() {
    let reg = hjkl_ex::default_registry::<crate::host::TuiHost>();
    let mut shared = 0usize;
    for spec in table::entries() {
        let Some(ex) = reg.resolve(spec.name) else {
            continue;
        };
        shared += 1;
        assert_eq!(
            spec.expand,
            hjkl_ex::expand_rule(ex.name),
            "`{}` has a different expand rule in the app table and hjkl-ex",
            spec.name
        );
    }
    assert_eq!(shared, 14, "expected the shared names, got {shared}");
}

/// Every table entry declares whether `%`/`#`/`<cword>` expand in its
/// argument. One row per entry: a new entry without a row fails, and a row
/// naming no entry fails. The `Args` rows follow probed nvim 0.13 behaviour:
/// commands taking a file name or a shell-command argument expand; commands
/// with no argument, option values, keystrokes and pattern, register or buffer
/// arguments stay literal.
#[test]
fn every_entry_declares_its_expand_rule() {
    let args = ExpandRule::Args;
    let literal = ExpandRule::None;
    let expected: &[(&str, ExpandRule)] = &[
        // App entries.
        ("write", args),
        ("write!", args),
        // No argument: the handlers decline non-blank args (or ignore them).
        ("wall", literal),
        ("wall!", literal),
        ("qall", literal),
        ("qall!", literal),
        ("wqall", literal),
        ("wqall!", literal),
        ("xall", literal),
        ("xall!", literal),
        ("x", literal),
        ("x!", literal),
        // `:set` values are literal (`:set errorformat=%f:%l:%m`).
        ("set", literal),
        // `b#` names the alternate-buffer command; its `#` is not a filename.
        ("b#", literal),
        ("debug", literal),
        ("LspDiagnostics", literal),
        // The `:map` family's right-hand side is keystrokes (`5%` stays `5%`).
        ("map", literal),
        ("noremap", literal),
        ("nm", literal),
        ("nmap", literal),
        ("nnoremap", literal),
        ("nunmap", literal),
        ("nmapclear", literal),
        ("vmap", literal),
        ("vnoremap", literal),
        ("vunmap", literal),
        ("vmapclear", literal),
        ("xmap", literal),
        ("xnoremap", literal),
        ("xunmap", literal),
        ("xmapclear", literal),
        ("imap", literal),
        ("inoremap", literal),
        ("iunmap", literal),
        ("imapclear", literal),
        ("omap", literal),
        ("onoremap", literal),
        ("ounmap", literal),
        ("omapclear", literal),
        ("cmap", literal),
        ("cnoremap", literal),
        ("cunmap", literal),
        ("cmapclear", literal),
        ("tmap", literal),
        ("tnoremap", literal),
        ("tunmap", literal),
        ("tmapclear", literal),
        ("unmap", literal),
        ("mapclear", literal),
        // Host entries.
        ("tabnext", literal),
        // File arguments: probed `:split %`, `:vsplit %`, `:tabnew %`,
        // `:new %`, `:vnew %`, `:diffsplit %`, `:b %` and `:b #` all expand.
        ("split", args),
        ("vsplit", args),
        ("close", literal),
        ("tabnew", args),
        ("tabprevious", literal),
        ("tabclose", literal),
        ("tabmove", literal),
        ("only", literal),
        ("bnext", literal),
        ("bprevious", literal),
        ("bfirst", literal),
        ("blast", literal),
        ("buffers", literal),
        ("clipboard", literal),
        ("picker", literal),
        // `:rg` takes only a search pattern; `%` there is a literal character.
        ("rg", literal),
        ("b", args),
        ("bpicker", literal),
        ("checktime", literal),
        ("DiffOrig", literal),
        ("diffthis", literal),
        ("diffsplit", args),
        ("diffoff", literal),
        ("vnew", args),
        ("new", args),
        ("tabfirst", literal),
        ("tablast", literal),
        ("tabonly", literal),
        ("tabs", literal),
        // `:resize` takes a numeric delta.
        ("resize", literal),
        // hjkl's `:vertical` only handles `:vertical resize [±]N`; other
        // forms fall through (E492), so there is no inner command for `%` to
        // expand into.
        ("vertical", literal),
        // hjkl-only commands: an LSP symbol name, a package name, a scheme
        // name or a flag list — none is a filename.
        ("Rename", literal),
        ("LspFormat", literal),
        ("GitDiff", literal),
        ("GitStage", literal),
        ("GitRevert", literal),
        ("GitUnstage", literal),
        ("GitBlame", literal),
        ("LspCodeAction", literal),
        ("LspInfo", literal),
        ("Anvil", literal),
        ("notifications", literal),
        ("syntax", literal),
        ("colorscheme", literal),
    ];

    let mut rows: std::collections::HashMap<&str, ExpandRule> = std::collections::HashMap::new();
    for (name, rule) in expected {
        assert!(
            rows.insert(name, *rule).is_none(),
            "duplicate expand row for `{name}`"
        );
    }
    for spec in table::entries() {
        let Some(rule) = rows.remove(spec.name) else {
            panic!("`{}` has no expand row", spec.name);
        };
        assert_eq!(spec.expand, rule, "`{}` expand rule changed", spec.name);
    }
    let mut stale: Vec<&&str> = rows.keys().collect();
    stale.sort_unstable();
    assert!(
        stale.is_empty(),
        "expand rows name no table entry: {stale:?}"
    );
}

#[test]
fn the_table_keeps_the_ex_registry_spelling_for_shared_names() {
    let reg = hjkl_ex::default_registry::<crate::host::TuiHost>();
    let mut shared = 0usize;
    for spec in table::entries() {
        let Some(ex) = reg.resolve(spec.name) else {
            continue;
        };
        shared += 1;
        assert_eq!(ex.name, spec.name, "canonical name changed");
        assert_eq!(
            spec.min_prefix, ex.min_prefix,
            "`{}` must abbreviate like the registry entry",
            spec.name
        );
        if spec.arg != ex.arg_kind {
            assert!(
                spec.arg == hjkl_ex::ArgKind::Enum && !spec.arg_choices.is_empty(),
                "`{}` changed argument kind without offering enum choices",
                spec.name
            );
        }
        for alias in spec.aliases {
            let resolved = reg
                .resolve(alias)
                .unwrap_or_else(|| panic!("alias `{alias}` of `{}` left the registry", spec.name));
            assert_eq!(resolved.name, spec.name, "alias `{alias}` moved");
        }
    }
    assert_eq!(
        shared, 14,
        "expected the shadowed names to be shared, got {shared}"
    );

    // The names the app arms used to shadow — the table owns them, while
    // hjkl-ex keeps them for headless and embed.
    for name in [
        "write", "write!", "wall", "wall!", "qall", "qall!", "wqall", "wqall!", "xall", "xall!",
        "x", "x!", "set",
    ] {
        let spec = table::lookup(name).unwrap_or_else(|| panic!("`{name}` must be in the table"));
        assert_eq!(
            spec.name, name,
            "lookup must return the app entry for `{name}`"
        );
        assert!(
            reg.resolve(name).is_some(),
            "`{name}` must stay in hjkl-ex for headless/embed"
        );
    }

    // The app-only names no registry carries.
    for name in [
        "map", "nmap", "nnoremap", "unmap", "mapclear", "b#", "debug",
    ] {
        let spec = table::lookup(name).unwrap_or_else(|| panic!("`{name}` must be in the table"));
        assert_eq!(spec.name, name);
        assert!(
            reg.resolve(name).is_none(),
            "`{name}` must not be in the hjkl-ex registry"
        );
    }
}

/// Completion offers exactly the table's names and aliases plus the `hjkl-ex`
/// registry names and aliases: nothing hand-listed, no duplicates, and every
/// offered name resolves through the one lookup.
#[test]
fn completion_names_are_the_table_and_ex_union() {
    let editor_reg = hjkl_ex::default_registry::<crate::host::TuiHost>();
    let mut expected: Vec<String> = table::entries()
        .flat_map(|spec| {
            std::iter::once(spec.name.to_string())
                .chain(spec.aliases.iter().map(|a| (*a).to_string()))
        })
        .collect();
    expected.extend(hjkl_ex::collect_registry_names(&editor_reg));
    expected.sort();
    expected.dedup();

    let offered = table::completion_names();
    assert_eq!(offered, expected.as_slice());
    for pair in offered.windows(2) {
        assert!(
            pair[0] < pair[1],
            "completion names must be unique and sorted: {pair:?}"
        );
    }
    for name in offered {
        let resolved = table::resolve(name)
            .unwrap_or_else(|| panic!("offered command `{name}` does not resolve"));
        let source = if let Some(spec) = table::lookup(name) {
            assert!(
                spec.name == name.as_str() || spec.aliases.contains(&name.as_str()),
                "`{name}` resolves through a table prefix, not an exact name or alias"
            );
            (spec.name, spec.arg)
        } else {
            let cmd = editor_reg
                .resolve(name)
                .unwrap_or_else(|| panic!("offered command `{name}` is in no source"));
            (cmd.name, cmd.arg_kind)
        };
        assert_eq!(
            (resolved.name, resolved.arg_kind),
            source,
            "`{name}` resolved to a different source than its owner"
        );
    }
    for name in [
        "split",
        "tabnext",
        "colorscheme",
        "syntax",
        "LspDiagnostics",
    ] {
        assert!(
            table::lookup(name).is_some(),
            "host command `{name}` must be a table entry"
        );
    }
    for name in ["lopen", "lnext", "lprev", "lfirst", "llast"] {
        assert!(
            table::lookup(name).is_none(),
            "`:l*` location-list command `{name}` must not be a table entry"
        );
    }
}

/// Completion's resolver agrees with the table lookup for abbreviations, and
/// table entries (including the ones shadowing `hjkl-ex`) report the table's
/// argument kind and choices.
#[test]
fn completion_resolution_agrees_with_the_table_lookup() {
    for word in [
        "w", "wr", "wri", "writ", "wa", "wal", "qa", "qal", "wqa", "wqal", "xa", "xal", "se",
        "set", "b#", "debug", "map", "nmap",
    ] {
        assert_eq!(
            table::resolve(word).map(|c| (c.name, c.arg_kind)),
            table::lookup(word).map(|s| (s.name, s.arg)),
            "resolve and lookup disagree for `{word}`"
        );
    }

    for (name, arg) in [
        ("write", hjkl_ex::ArgKind::Path),
        ("wall", hjkl_ex::ArgKind::None),
        ("xall", hjkl_ex::ArgKind::None),
        ("set", hjkl_ex::ArgKind::Setting),
    ] {
        let spec = table::lookup(name).unwrap_or_else(|| panic!("`{name}` must be a table entry"));
        assert_eq!(spec.arg, arg, "table entry `{name}`");
        let resolved = table::resolve(name).unwrap_or_else(|| panic!("`{name}` must resolve"));
        assert_eq!(
            (resolved.name, resolved.arg_kind, resolved.arg_choices),
            (spec.name, spec.arg, spec.arg_choices),
            "`{name}` must take its metadata from the table"
        );
    }

    // :debug is table-only and carries its enum choices there.
    let debug = table::lookup("debug").expect("debug entry");
    assert_eq!(debug.arg, hjkl_ex::ArgKind::Enum);
    assert_eq!(debug.arg_choices, &["on", "off"]);
    let resolved = table::resolve("debug").expect("debug resolves");
    assert_eq!(
        (resolved.name, resolved.arg_kind),
        ("debug", hjkl_ex::ArgKind::Enum)
    );
    assert_eq!(resolved.arg_choices, &["on", "off"]);

    // Host commands resolve from the table entry, with its argument kind and
    // choices.
    for (name, arg) in [
        ("split", hjkl_ex::ArgKind::Path),
        ("tabnext", hjkl_ex::ArgKind::None),
        ("colorscheme", hjkl_ex::ArgKind::Colorscheme),
        ("b", hjkl_ex::ArgKind::View),
        ("syntax", hjkl_ex::ArgKind::Enum),
    ] {
        let spec = table::lookup(name).unwrap_or_else(|| panic!("`{name}` must be a table entry"));
        assert_eq!(spec.arg, arg, "table entry `{name}`");
        let resolved = table::resolve(name).unwrap_or_else(|| panic!("`{name}` must resolve"));
        assert_eq!(
            (resolved.name, resolved.arg_kind, resolved.arg_choices),
            (spec.name, spec.arg, spec.arg_choices),
            "`{name}` must take its metadata from the table"
        );
    }
    let syntax = table::lookup("syntax").expect("syntax entry");
    assert_eq!(syntax.arg_choices, &["disable", "enable", "off", "on"]);

    let editor_reg = hjkl_ex::default_registry::<crate::host::TuiHost>();
    for (word, want_name, want_kind) in [
        ("e", "edit", hjkl_ex::ArgKind::Path),
        ("q", "quit", hjkl_ex::ArgKind::None),
        ("g", "global", hjkl_ex::ArgKind::ExCommand),
        ("lopen", "lopen", hjkl_ex::ArgKind::None),
        ("lnext", "lnext", hjkl_ex::ArgKind::None),
        ("lprev", "lprevious", hjkl_ex::ArgKind::None),
        ("lfirst", "lfirst", hjkl_ex::ArgKind::None),
        ("llast", "llast", hjkl_ex::ArgKind::None),
    ] {
        let ex = editor_reg
            .resolve(word)
            .unwrap_or_else(|| panic!("editor registry resolves `{word}`"));
        assert_eq!(
            (ex.name, ex.arg_kind),
            (want_name, want_kind),
            "fixture for `{word}`"
        );
        let resolved = table::resolve(word).unwrap_or_else(|| panic!("`{word}` resolves"));
        assert_eq!(
            (resolved.name, resolved.arg_kind),
            (want_name, want_kind),
            "`{word}` must fall through to the editor registry"
        );
    }
}

/// Argument completion for table entries whose kinds used to come from the
/// host or `hjkl-ex` registries still behaves the same: `:write` completes
/// paths, `:set` completes settings, `:wall` takes no argument.
#[test]
fn table_arg_completion_keeps_path_setting_and_no_arg_kinds() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("out.txt"), b"x").unwrap();
    let settings: Vec<String> = hjkl_ex::all_setting_names();
    let names = table::completion_names();
    let sources = hjkl_ex::ArgSources {
        cwd: Some(tmp.path()),
        settings: &settings,
        ..Default::default()
    };

    let write = hjkl_ex::complete_with_lookup("write ", 6, names, &sources, table::resolve);
    assert_eq!(write.kind, hjkl_ex::CompletionKind::Path);
    assert_eq!(write.candidates, vec!["out.txt".to_string()]);

    let set = hjkl_ex::complete_with_lookup("set foldmet", 11, names, &sources, table::resolve);
    assert_eq!(set.kind, hjkl_ex::CompletionKind::Setting);
    assert_eq!(set.candidates, vec!["foldmethod".to_string()]);

    let wall = hjkl_ex::complete_with_lookup("wall ", 5, names, &sources, table::resolve);
    assert_eq!(wall.kind, hjkl_ex::CompletionKind::None);
    assert!(wall.candidates.is_empty(), "wall takes no argument");
}

/// `:wall` is in the table and wins over `hjkl-ex`'s single-buffer `:wall`:
/// every changed buffer is written, not only the active one.
#[test]
fn wall_in_the_table_writes_every_changed_buffer() {
    let td = tempfile::tempdir().unwrap();
    let a = td.path().join("a.txt");
    let b = td.path().join("b.txt");
    std::fs::write(&a, "a\n").unwrap();
    std::fs::write(&b, "b\n").unwrap();
    let mut app = App::new(Some(a.clone()), false, None, None).unwrap();
    seed_buffer(&mut app, "new a");
    app.dispatch_ex(&format!("e {}", b.display()));
    seed_buffer(&mut app, "new b");

    app.dispatch_ex("wa");

    assert_eq!(std::fs::read_to_string(&a).unwrap(), "new a\n");
    assert_eq!(std::fs::read_to_string(&b).unwrap(), "new b\n");
}

/// `:wall foo` never matched the app's whole-line `wall` arm and still falls
/// through to the host/`hjkl-ex` path, where `:wall` saves only the active
/// buffer. Pinned so the fallthrough shape is not changed silently.
#[test]
fn wall_with_an_argument_still_falls_through_to_the_ex_registry() {
    let td = tempfile::tempdir().unwrap();
    let a = td.path().join("a.txt");
    let b = td.path().join("b.txt");
    std::fs::write(&a, "a\n").unwrap();
    std::fs::write(&b, "b\n").unwrap();
    let mut app = App::new(Some(a.clone()), false, None, None).unwrap();
    seed_buffer(&mut app, "new a");
    app.dispatch_ex(&format!("e {}", b.display()));
    seed_buffer(&mut app, "new b");

    app.dispatch_ex("wall ignored");

    assert_eq!(
        std::fs::read_to_string(&b).unwrap(),
        "new b\n",
        "the fallthrough saves the active buffer"
    );
    assert_eq!(
        std::fs::read_to_string(&a).unwrap(),
        "a\n",
        "the app's write_all did not run"
    );
    assert!(app.is_dirty(0));
}

/// `:qall foo` declines in the table handler (non-blank args) and falls
/// through to `hjkl-ex`'s `:qall`, which ignores the args: on a dirty
/// multi-window session it closes the focused window without the E37 a dirty
/// `:qall` gives. Pinned so the table's `:qall` keeps `Needs::NONE` until
/// argument validation lives in the table.
#[test]
fn qall_with_an_argument_still_falls_through_to_the_ex_registry() {
    let (mut app, _td) = app_with_file("alpha");
    app.dispatch_ex("split");
    assert_eq!(
        app.layout().leaves().len(),
        2,
        "precondition: two windows to close one of"
    );
    edit_slot(&mut app, 0);
    assert!(app.is_dirty(0), "precondition: a dirty buffer");

    app.dispatch_ex("qall foo");

    assert_eq!(
        app.layout().leaves().len(),
        1,
        "`:qall foo` falls through and closes the focused window"
    );
    assert!(
        !app.exit_requested,
        "`:qall foo` closes a window, it does not quit"
    );
    let msg = app.bus.last_body_or_empty().to_string();
    assert!(
        !msg.contains("E37"),
        "`:qall foo` must not refuse E37 at the gate, got: {msg}"
    );

    app.dispatch_ex("qall");
    assert!(
        !app.exit_requested,
        "plain `:qall` on a dirty buffer must refuse"
    );
    let msg = app.bus.last_body_or_empty().to_string();
    assert!(msg.contains("E37"), "expected E37, got: {msg}");
}

#[test]
fn b_hash_reaches_the_table_and_reports_a_lone_buffer() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("b#");
    assert_eq!(app.active_index(), 0);
    let msg = app.bus.last_body_or_empty().to_string();
    assert!(
        msg.contains("only one buffer"),
        "expected the alt-buffer message, got: {msg}"
    );
}

/// With an alternate file, `:b#` switches to it, as vim does: the `b#` command
/// word is not a filename argument, so its `#` does not expand.
#[test]
fn b_hash_switches_to_the_alternate_buffer() {
    let td = tempfile::tempdir().unwrap();
    let a = td.path().join("a.txt");
    let b = td.path().join("b.txt");
    std::fs::write(&a, "a\n").unwrap();
    std::fs::write(&b, "b\n").unwrap();
    let mut app = App::new(Some(a.clone()), false, None, None).unwrap();
    app.dispatch_ex(&format!("e {}", b.display()));
    assert_eq!(app.active_index(), 1);

    app.dispatch_ex("b#");

    assert_eq!(
        app.active_index(),
        0,
        "`:b#` must switch to the alternate buffer"
    );
    assert_eq!(app.active().filename.as_deref(), Some(a.as_path()));
}

#[test]
fn debug_with_other_words_still_errors_and_leaves_the_flag_alone() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("debug on");
    assert!(app.debug_mode);

    app.dispatch_ex("debug maybe");

    assert!(app.debug_mode, "`:debug maybe` must not toggle the flag");
    let msg = app.bus.last_body_or_empty().to_string();
    assert!(msg.contains("E492"), "expected E492, got: {msg}");
}

/// The `:se` abbreviation reaches the engine's `:set` through the table.
#[test]
fn set_abbreviation_reaches_the_engine() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("se nu");
    assert!(
        app.active_editor().settings().number,
        "`:se nu` must reach the engine `:set`"
    );
}

/// `:set background=light nu` applies both tokens, as vim does: the
/// `background=light` token is the background value and `nu` still reaches the
/// engine `:set`.
#[test]
fn set_background_with_trailing_tokens_sets_both() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.active_editor_mut().settings_mut().number = false;

    app.dispatch_ex("set background=light nu");

    assert_eq!(app.colorscheme, "light", "`background=light` must apply");
    assert!(
        app.active_editor().settings().number,
        "the trailing `nu` token must still reach `:set`"
    );
}

/// `:set bg=…` is vim's short spelling for `:set background=…`, and a
/// background token may follow other tokens.
#[test]
fn set_bg_alias_and_token_order_apply_background() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.active_editor_mut().settings_mut().number = false;

    app.dispatch_ex("set nu bg=light");
    assert_eq!(app.colorscheme, "light", "`bg=light` must apply");
    assert!(
        app.active_editor().settings().number,
        "`:set nu bg=light` must also set `number`"
    );

    app.dispatch_ex("set bg=light background=dark");
    assert_eq!(
        app.colorscheme, "dark",
        "the last background token on the line wins"
    );
}

/// A bad `background=` value errors at its token and stops the line, as vim
/// stops at the failing option; `:set background = light` is not a
/// `background=` token and errors too, leaving the background alone.
#[test]
fn set_background_rejects_a_bad_value_and_spaces() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.active_editor_mut().settings_mut().number = false;

    app.dispatch_ex("set background=purple nu");
    assert_eq!(
        app.bus.last_body_or_empty(),
        "E: unknown background value: purple"
    );
    assert!(
        !app.active_editor().settings().number,
        "the line must stop at the bad token"
    );
    assert_eq!(app.colorscheme, "dark", "the colorscheme stays unchanged");

    app.dispatch_ex("set background = light");
    assert_eq!(
        app.colorscheme, "dark",
        "spaced `background =` must not apply"
    );
    let msg = app.bus.last_body_or_empty().to_string();
    assert!(
        msg.starts_with("E: "),
        "`:set background = light` must error, got: {msg}"
    );
}

#[test]
fn ex_only_names_still_dispatch_through_the_ex_registry() {
    let (mut app, _td) = app_with_file("alpha\nbeta\nalpha");
    assert!(table::lookup("substitute").is_none());
    assert!(table::lookup("global").is_none());

    app.dispatch_ex("s/alpha/omega/");
    app.dispatch_ex("g/beta/d");

    let lines = rope_to_lines_vec(&app.active_editor().buffer().rope());
    assert_eq!(lines, vec!["omega", "alpha"]);
}

/// `RangeRule::Optional` routes a ranged line to the table handler, not the
/// `hjkl-ex` `x`/`wq` handler: `:%x` on an unmodified named buffer quits
/// without writing (the app `x` saves only when dirty), whereas the old
/// fall-through saved unconditionally and refused to quit on a changed file.
#[test]
fn percent_range_x_quits_unmodified_without_writing() {
    let td = tempfile::tempdir().unwrap();
    let path = td.path().join("range.txt");
    std::fs::write(&path, "old\n").unwrap();

    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();
    assert!(!app.is_dirty(0));
    std::fs::write(&path, "external\n").unwrap();

    app.dispatch_ex("%x");

    assert!(app.exit_requested, ":%x on an unmodified buffer must quit");
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "external\n",
        ":%x must not write an unmodified buffer"
    );
}

/// Pins the pre-table fall-through: a range on a `RangeRule::None` entry does
/// not claim the line, so `%wall` still saves only the active buffer through
/// `hjkl-ex`. This is the base behaviour, not a vim-parity claim.
#[test]
fn percent_range_on_a_no_range_command_still_falls_through() {
    let td = tempfile::tempdir().unwrap();
    let a = td.path().join("a.txt");
    let b = td.path().join("b.txt");
    std::fs::write(&a, "a\n").unwrap();
    std::fs::write(&b, "b\n").unwrap();
    let mut app = App::new(Some(a.clone()), false, None, None).unwrap();
    seed_buffer(&mut app, "new a");
    app.dispatch_ex(&format!("e {}", b.display()));
    seed_buffer(&mut app, "new b");

    app.dispatch_ex("%wall");

    assert_eq!(
        std::fs::read_to_string(&b).unwrap(),
        "new b\n",
        "the fallthrough saves the active buffer"
    );
    assert_eq!(
        std::fs::read_to_string(&a).unwrap(),
        "a\n",
        "the app's write_all did not run"
    );
    assert!(app.is_dirty(0));
}

/// Pins the pre-table fall-through past the app's host-token interception:
/// `:set` declares no range, so `%set mouse` goes to `hjkl-ex`, which does not
/// apply the app's `mouse` token (the bare `:set mouse` does).
#[test]
fn percent_range_on_set_falls_through_past_host_tokens() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("set nomouse");
    assert!(!app.mouse_flags.normal);

    app.dispatch_ex("%set mouse");

    assert!(
        !app.mouse_flags.normal,
        "the app set handler must not claim a ranged :set"
    );
}

/// Pins the pre-table fall-through: a leading range on a host command with
/// `RangeRule::None` does not reach the host entry, so `%split` falls to
/// `hjkl-ex`, which does not know `split` and reports E492 without splitting.
#[test]
fn percent_range_on_a_host_command_falls_through() {
    let mut app = App::new(None, false, None, None).unwrap();
    seed_buffer(&mut app, "hello");
    let before = app.layout().leaves().len();

    app.dispatch_ex("%split");

    assert_eq!(app.layout().leaves().len(), before);
    let msg = app.bus.last_body_or_empty().to_string();
    assert!(msg.contains("E492"), "expected E492, got: {msg}");
}

/// Pins the pre-table behaviour: a malformed range is left to the `hjkl-ex`
/// tail, which reports it and runs nothing.
#[test]
fn invalid_range_is_reported_and_runs_nothing() {
    let (mut app, td) = app_with_file("a\nb\nc\n");
    let path = td.path().join("sed_compat.txt");
    seed_buffer(&mut app, "changed\nb\nc");

    app.dispatch_ex("3,2write");

    let msg = app.bus.last_body_or_empty().to_string();
    assert!(msg.contains("E493"), "expected E493, got: {msg}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "a\nb\nc\n");
    assert!(app.is_dirty(0));
}

// ── The dispatch needs gate ──────────────────────────────────────────────────
//
// These tests call `Needs::refuse` directly, so they pin each rule's message
// and order. Dispatch-level enforcement is covered for `:Anvil` today (via
// the `--nvim-api` tests); the other rules' dispatch coverage arrives as
// their handlers' duplicate guards go (C5b/C5c).

/// The modifiable need refuses with the exact E21 messages the engine and the
/// `hjkl-ex` gate use, one per reason, and passes a modifiable buffer. The app
/// table carries no `modifiable` entry yet; `:put` declares the need on its
/// `hjkl-ex` entry, and `do_put_register` keeps its guard only as defense in
/// depth (the gate refuses `:put` first, and the effect handler is its only
/// caller).
#[test]
fn modifiable_need_refuses_with_the_exact_e21_messages() {
    let (mut app, _td) = app_with_file("alpha");
    let gate = Needs {
        modifiable: true,
        ..Needs::NONE
    };
    assert!(
        !gate.refuse(&mut app),
        "a modifiable buffer passes the gate"
    );

    app.dispatch_ex("set nomodifiable");
    assert!(gate.refuse(&mut app), "nomodifiable must be refused");
    assert_eq!(
        app.bus.last_body_or_empty(),
        "E21: Cannot make changes, 'modifiable' is off"
    );

    app.dispatch_ex("set modifiable");
    app.active_editor_mut().enter_blame();
    assert!(gate.refuse(&mut app), "the blame view must be refused");
    assert_eq!(
        app.bus.last_body_or_empty(),
        "E21: Cannot make changes in the read-only blame view"
    );
}

/// The unsaved need refuses with the exact E37 `quit_all` prints. `:qall`
/// declares no need (it declines non-blank args and falls through), so plain
/// `:qall` refuses through `quit_all`.
#[test]
fn unsaved_need_refuses_with_the_exact_e37() {
    let (mut app, _td) = app_with_file("alpha");
    let gate = Needs {
        unsaved: true,
        ..Needs::NONE
    };
    assert!(!gate.refuse(&mut app), "a clean buffer passes the gate");

    edit_focused(&mut app);
    let name = app.active().filename.clone().unwrap().display().to_string();
    let expected =
        format!("E37: No write since last change for buffer \"{name}\" (add ! to override)");
    assert!(gate.refuse(&mut app), "a dirty buffer must be refused");
    assert_eq!(app.bus.last_body_or_empty(), expected);

    app.dispatch_ex("qall");
    assert!(!app.exit_requested, "a refused :qall must not exit");
    assert_eq!(app.bus.last_body_or_empty(), expected);
}

/// The special need refuses the command-line window with E11, and both `:only`
/// and the `<C-w>o` action there leave the layout open. The gate enforces it
/// for both callers; the handler has no guard of its own.
#[test]
fn special_need_refuses_the_cmdline_window_with_e11() {
    let mut app = App::new(None, false, None, None).unwrap();
    let gate = Needs {
        special: SpecialRule::NotCmdlineWindow,
        ..Needs::NONE
    };
    assert!(!gate.refuse(&mut app), "an editor window passes the gate");

    app.open_cmdline_window(crate::app::CmdLineKind::Ex, None, Origin::Typed);
    assert!(
        app.is_cmdline_win_focused(),
        "precondition: the command-line window has focus"
    );
    assert!(
        gate.refuse(&mut app),
        "the command-line window must be refused"
    );
    assert_eq!(app.bus.last_body_or_empty(), crate::app::window::E11);

    let leaves_before = app.layout().leaves().len();
    app.bus.info("before :only");
    app.dispatch_ex("only");
    assert!(
        app.cmdline_win.is_some(),
        "a refused :only must leave the command-line window open"
    );
    assert_eq!(app.layout().leaves().len(), leaves_before);
    assert_eq!(app.bus.last_body_or_empty(), crate::app::window::E11);

    app.bus.info("before <C-w>o");
    app.dispatch_action(crate::keymap_actions::AppAction::OnlyFocusedWindow, 1);
    assert!(
        app.cmdline_win.is_some(),
        "a refused <C-w>o action must leave the command-line window open"
    );
    assert_eq!(app.layout().leaves().len(), leaves_before);
    assert_eq!(app.bus.last_body_or_empty(), crate::app::window::E11);
}

/// The special need never refuses a focused dock: `:only` there stays the
/// existing no-op instead of collapsing the editor splits behind it.
#[test]
fn special_need_leaves_a_dock_alone() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("sp");
    app.dispatch_ex("sp");
    let leaves_before = app.regular_leaf_count();
    assert_eq!(leaves_before, 3, "precondition: three regular leaves");
    app.toggle_explorer();
    assert!(
        app.explorer_buf_focused(),
        "precondition: the dock has focus"
    );

    app.dispatch_ex("only");

    assert!(
        app.tabs[app.active_tab].left_dock.is_some(),
        "the dock must survive :only"
    );
    assert!(app.explorer_buf_focused(), "focus must stay in the dock");
    assert_eq!(
        app.regular_leaf_count(),
        leaves_before,
        ":only from a dock must not collapse the regular splits behind it"
    );
}

/// The window need reroutes focus to the editor window before the handler —
/// a reroute, not a refusal. `do_split` keeps its own reroute for its
/// picker/explorer/key callers.
#[test]
fn window_need_reroutes_off_a_dock() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.toggle_explorer();
    assert!(
        app.explorer_buf_focused(),
        "precondition: the dock has focus"
    );

    let gate = Needs {
        window: true,
        ..Needs::NONE
    };
    assert!(!gate.refuse(&mut app), "a reroute must not refuse");

    assert!(
        !app.explorer_buf_focused(),
        "the gate must move focus to the editor window"
    );
    assert!(
        app.tabs[app.active_tab].left_dock.is_some(),
        "the dock stays open"
    );
}

/// A command that declares no needs still runs its handler.
#[test]
fn a_command_without_needs_still_runs_its_handler() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("debug on");
    assert!(app.debug_mode, "`:debug on` must still reach its handler");
}

/// Under the confined filesystem policy `:checktime` refuses an escaping active
/// buffer name with the `resolve_read_path` message. (The message is the same
/// whether the dispatch gate or `checktime_slot` produces it; the need itself
/// is pinned by `needs_walk.rs`.)
#[test]
fn checktime_refuses_an_escaping_buffer_name_under_the_confined_policy() {
    let outside = tempfile::tempdir().unwrap();
    let path = outside.path().join("escape.txt");
    std::fs::write(&path, "one\n").unwrap();
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();

    hjkl_engine::policy::with_fs_restricted_for_test(|| app.dispatch_ex("checktime"));

    assert_eq!(
        app.bus.last_body_or_empty(),
        format!(
            "{}: path {} is outside the working directory (blocked in RPC mode)",
            path.display(),
            path.display()
        )
    );
}
