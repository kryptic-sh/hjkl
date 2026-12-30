//! The app's command table: its names, its lookup, and the commands it
//! carries where the old dispatch chain matched them by hand.

use super::super::*;
use super::app_with_file;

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

/// With an alternate file, `#` in `:b#` expands before dispatch (pre-expansion
/// runs on the whole line), so the table's `b#` entry is not reached and the
/// expanded line goes to the host `:b` command. Pre-existing behaviour, pinned
/// here; C9 gates expansion per entry (`b#` expands nothing).
#[test]
fn b_hash_with_an_alternate_file_still_expands_the_hash_first() {
    let td = tempfile::tempdir().unwrap();
    let a = td.path().join("a.txt");
    let b = td.path().join("b.txt");
    std::fs::write(&a, "a\n").unwrap();
    std::fs::write(&b, "b\n").unwrap();
    let mut app = App::new(Some(a), false, None, None).unwrap();
    app.dispatch_ex(&format!("e {}", b.display()));
    assert_eq!(app.active_index(), 1);

    app.dispatch_ex("b#");

    assert_eq!(
        app.active_index(),
        1,
        "the expanded `:b /path/to/a.txt` does not match the alternate buffer"
    );
    let msg = app.bus.last_body_or_empty().to_string();
    assert!(msg.contains("E94"), "expected E94, got: {msg}");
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

/// `:set background=light nu` is rejected whole because the `background=`
/// branch parses the whole rest of the line as one value. Pre-existing
/// behaviour, pinned here (not introduced by the command table); the plan's
/// C9 list records the vim gap.
#[test]
fn set_background_with_trailing_tokens_is_rejected() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.dispatch_ex("set background=light nu");
    let msg = app.bus.last_body_or_empty().to_string();
    assert_eq!(msg, "E: unknown background value: light nu");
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
