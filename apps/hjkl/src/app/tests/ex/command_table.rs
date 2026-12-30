//! The app's command table: its names, its lookup, and the commands it
//! carries where the old dispatch chain matched them by hand.

use crate::app::command_table::{
    self as table,
    BarRule,
    ExpandRule,
    RangeRule,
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
        "b",
        "setx",
        "substitute",
        "global",
    ] {
        assert!(
            table::lookup(word).is_none(),
            "`:{}` must not resolve in the app table",
            word
        );
    }
}

#[test]
fn table_rule_fields_are_declared() {
    let reg = hjkl_ex::default_registry::<crate::host::TuiHost>();
    for spec in table::entries() {
        assert_eq!(spec.range, RangeRule::None, "`{}`", spec.name);
        assert_eq!(spec.bar, BarRule::Splits, "`{}`", spec.name);
        assert_eq!(spec.expand, ExpandRule::Args, "`{}`", spec.name);
        assert!(
            !spec.needs.shell && !spec.needs.file && !spec.needs.modifiable && !spec.needs.window,
            "`{}` needs nothing yet",
            spec.name
        );
        assert!(
            spec.min_prefix > 0 && spec.min_prefix <= spec.name.len(),
            "`{}` has min_prefix {} for a {} letter name",
            spec.name,
            spec.min_prefix,
            spec.name.len()
        );
        if reg.resolve(spec.name).is_none() {
            assert_eq!(
                spec.min_prefix,
                spec.name.len(),
                "app-only `{}` must not prefix-match in the shared lookup",
                spec.name
            );
        }
    }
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
        assert_eq!(
            spec.arg, ex.arg_kind,
            "`{}` must take the registry entry's argument kind",
            spec.name
        );
        for alias in spec.aliases {
            let resolved = reg
                .resolve(alias)
                .unwrap_or_else(|| panic!("alias `{alias}` of `{}` left the registry", spec.name));
            assert_eq!(resolved.name, spec.name, "alias `{alias}` moved");
        }
    }
    assert!(
        shared >= 13,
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

/// Every name completion still sources from `extra_ex_command_names` has an
/// entry in the table, so C4c can read the table instead of the list.
#[test]
fn the_table_covers_the_completion_only_names() {
    for name in crate::app::ex_dispatch::extra_ex_command_names() {
        let spec = table::lookup(&name)
            .unwrap_or_else(|| panic!("`{name}` is offered by completion but not in the table"));
        assert_eq!(spec.name, name, "completion name `{name}` must be exact");
    }
}
