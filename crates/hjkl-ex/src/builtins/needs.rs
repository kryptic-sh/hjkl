//! What a built-in ex command needs before its handler runs.
//!
//! Every builtin has a [`Needs`]; one with no row in [`TABLE`] needs nothing
//! ([`Needs::NONE`]). [`crate::try_dispatch`] checks the needs once, after
//! the command is resolved and before its handler runs, and returns the
//! refusal as `ExEffect::Error`: [`Needs::modifiable`] carries the E21 text
//! the engine and the app use, [`Needs::shell`] the message `:!` and `:r !cmd`
//! printed before the gate took the check. The app, `--headless` and
//! `--embed` therefore all see the same error.

use hjkl_engine::Host;

/// The shell-policy refusal the needs gate returns while
/// [`hjkl_engine::policy::shell_disabled`]: for `:!`, `[range]!cmd`,
/// `:r !cmd`, `:grep`, `:lgrep`, `:make` and `:lmake`. The app's `:Anvil`
/// refusal carries the same text, and its bus adds the `E: ` prefix when an
/// `ExEffect::Error` reaches it.
pub const SHELL_COMMANDS_DISABLED: &str =
    "shell commands are disabled in this mode (pass --allow-shell to enable)";

/// What a built-in command needs from the editor before its handler runs.
///
/// Only the needs `hjkl-ex` can enforce itself live here: the shell policy
/// and the `modifiable`/blame refusal. File access, the unsaved-changes rule
/// and special windows are the app's own table needs; `hjkl-ex` still keeps
/// its `check_fs_path`/`resolve_under` guards inside the handlers that touch
/// the filesystem (`:r`, `:cd`).
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct Needs {
    /// Spawns a process: refused with [`SHELL_COMMANDS_DISABLED`] while
    /// [`hjkl_engine::policy::shell_disabled`].
    pub shell: bool,
    /// Changes the active buffer: refused with E21 when `'modifiable'` is off
    /// or the read-only blame view is active (`Editor::unmodifiable_reason`).
    pub modifiable: bool,
}

impl Needs {
    /// Nothing required: spawns no process and changes no buffer.
    pub const NONE: Self = Self {
        shell: false,
        modifiable: false,
    };

    /// The refusal for this command on `editor`, or `None` when it may run.
    /// Shell is checked before modifiable, matching the app's table order.
    pub fn refuse<H: Host>(
        &self,
        editor: &hjkl_engine::Editor<hjkl_buffer::View, H>,
    ) -> Option<&'static str> {
        if self.shell && hjkl_engine::policy::shell_disabled() {
            return Some(SHELL_COMMANDS_DISABLED);
        }
        if self.modifiable {
            return editor.unmodifiable_reason();
        }
        None
    }
}

/// Runs a process.
const SHELL_OUT: Needs = Needs {
    shell: true,
    modifiable: false,
};

/// Changes the active buffer.
const CHANGES: Needs = Needs {
    shell: false,
    modifiable: true,
};

/// Every built-in that declares a non-[`Needs::NONE`] need, by canonical name.
///
/// The names are the canonical word [`crate::try_dispatch`] resolves (`:read`,
/// `:sort`, …) or, for the special forms that never reach the registry, the
/// leading text that names them (`!`, `&`, `>`, `<`). A built-in absent here
/// needs [`Needs::NONE`].
const TABLE: &[(&str, Needs)] = &[
    // Spawn a process.
    ("grep", SHELL_OUT),
    ("lgrep", SHELL_OUT),
    ("make", SHELL_OUT),
    ("lmake", SHELL_OUT),
    // Change the active buffer.
    ("!", SHELL_OUT),
    ("&", CHANGES),
    ("<", CHANGES),
    (">", CHANGES),
    ("comment", CHANGES),
    ("copy", CHANGES),
    ("delete", CHANGES),
    ("global", CHANGES),
    ("global!", CHANGES),
    ("join", CHANGES),
    ("join!", CHANGES),
    ("move", CHANGES),
    ("normal", CHANGES),
    ("normal!", CHANGES),
    ("put", CHANGES),
    ("put!", CHANGES),
    ("read", CHANGES),
    ("redo", CHANGES),
    ("retab", CHANGES),
    ("retab!", CHANGES),
    ("sort", CHANGES),
    ("substitute", CHANGES),
    ("uncomment", CHANGES),
    ("undo", CHANGES),
    ("vglobal", CHANGES),
];

/// The needs of built-in `canonical_name` (`:read`, `:sort`, `:grep`, …), or
/// [`Needs::NONE`] for a command with no row in the table.
pub fn needs_of(canonical_name: &str) -> Needs {
    TABLE
        .iter()
        .find(|(name, _)| *name == canonical_name)
        .map_or(Needs::NONE, |(_, needs)| *needs)
}

/// The needs of `:r [arg]`: [`needs_of`] for `read`, plus the shell when the
/// argument is a command (`:r !cmd`) rather than a path. A bare `:r` needs
/// nothing and still defers.
pub fn read_needs(args: &str) -> Needs {
    let args = args.trim_start();
    if args.is_empty() {
        return Needs::NONE;
    }
    let mut needs = needs_of("read");
    if args.starts_with('!') {
        needs.shell = true;
    }
    needs
}

/// The needs of `:[range]!cmd`: a shell always, and `modifiable` when a range
/// is replaced by the command's output. A bare `:!cmd` changes no buffer.
pub fn shell_filter_needs(has_range: bool) -> Needs {
    let mut needs = needs_of("!");
    needs.modifiable = has_range;
    needs
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{
        buf_lines,
        make_editor_with_lines,
    };
    use crate::{
        ExEffect,
        default_registry,
        try_dispatch,
    };
    use hjkl_engine::DefaultHost;

    /// Commands that change the active buffer; every one of them must declare
    /// `modifiable` and every one needs `modifiable` to do its work.
    const CHANGING_COMMANDS: &[&str] = &[
        "s/a/X/",
        "sort",
        "2m0",
        "d",
        ">",
        "<",
        "comment",
        "uncomment",
        "retab",
        "1join",
        "1co0",
        "put",
        "normal x",
        "g/a/d",
        "&",
        "undo",
        "redo",
        "r some-file",
    ];

    fn nomodifiable_editor() -> hjkl_engine::Editor<hjkl_buffer::View, DefaultHost> {
        let mut ed = make_editor_with_lines(&["a", "b"]);
        ed.settings_mut().modifiable = false;
        ed
    }

    #[test]
    fn the_table_declares_its_needs() {
        assert_eq!(needs_of("!"), SHELL_OUT);
        assert_eq!(needs_of("&"), CHANGES);
        assert_eq!(needs_of("<"), CHANGES);
        assert_eq!(needs_of(">"), CHANGES);
        assert!(needs_of("grep").shell);
        assert_eq!(needs_of("delete"), CHANGES);
        assert_eq!(needs_of("undo"), CHANGES);
        assert_eq!(needs_of("redo"), CHANGES);
        // Commands that neither spawn nor change a buffer need nothing, and
        // `:earlier`/`:later` travel on a `nomodifiable` buffer as vim allows.
        for name in [
            "write",
            "wall",
            "qall",
            "yank",
            "earlier",
            "later",
            "edit",
            "set",
            "nohlsearch",
            "marks",
        ] {
            assert_eq!(needs_of(name), Needs::NONE, "`{name}`");
        }
    }

    #[test]
    fn argument_dependent_needs() {
        assert_eq!(read_needs("file.txt"), CHANGES);
        assert_eq!(
            read_needs("!echo hi"),
            Needs {
                shell: true,
                modifiable: true
            }
        );
        assert_eq!(
            read_needs("  !echo hi"),
            Needs {
                shell: true,
                modifiable: true
            }
        );
        assert_eq!(read_needs(""), Needs::NONE);
        assert_eq!(shell_filter_needs(false), SHELL_OUT);
        assert_eq!(
            shell_filter_needs(true),
            Needs {
                shell: true,
                modifiable: true
            }
        );
    }

    /// Every row names a real builtin or a special form, declares something,
    /// and no row is duplicated. The mutating and spawning lists pin which
    /// builtins the table covers today.
    #[test]
    fn the_table_names_only_real_commands_and_covers_them() {
        let special = ["!", "&", "<", ">"];
        let reg = default_registry::<DefaultHost>();
        let mut rows: Vec<&str> = TABLE.iter().map(|(name, _)| *name).collect();
        rows.sort_unstable();
        let listed = rows.len();
        rows.dedup();
        assert_eq!(listed, rows.len(), "duplicate rows in TABLE: {rows:?}");
        for (name, needs) in TABLE {
            assert_ne!(*needs, Needs::NONE, "`{name}` has a row but needs nothing");
            assert!(
                reg.resolve(name).is_some_and(|cmd| cmd.name == *name) || special.contains(name),
                "`{name}` is neither a registered builtin nor a special form"
            );
        }

        let mut mutating: Vec<&str> = Vec::new();
        let mut spawning: Vec<&str> = Vec::new();
        for cmd in reg.iter() {
            let needs = needs_of(cmd.name);
            if needs.modifiable {
                mutating.push(cmd.name);
            }
            if needs.shell {
                spawning.push(cmd.name);
            }
        }
        mutating.sort_unstable();
        spawning.sort_unstable();
        assert_eq!(
            mutating,
            [
                "comment",
                "copy",
                "delete",
                "global",
                "global!",
                "join",
                "join!",
                "move",
                "normal",
                "normal!",
                "put",
                "put!",
                "read",
                "redo",
                "retab",
                "retab!",
                "sort",
                "substitute",
                "uncomment",
                "undo",
                "vglobal",
            ]
        );
        assert_eq!(spawning, ["grep", "lgrep", "lmake", "make"]);
    }

    #[test]
    fn dispatch_refuses_every_changing_command_on_a_nomodifiable_buffer() {
        let reg = default_registry::<DefaultHost>();
        for cmd in CHANGING_COMMANDS {
            let mut ed = nomodifiable_editor();
            let result = try_dispatch(&reg, &mut ed, cmd);
            assert_eq!(
                result,
                Some(ExEffect::Error(
                    "E21: Cannot make changes, 'modifiable' is off".into()
                )),
                "`:{}`",
                cmd
            );
            assert_eq!(
                buf_lines(&ed),
                vec!["a", "b"],
                "`:{}` changed the buffer",
                cmd
            );
        }
    }

    #[test]
    fn dispatch_refuses_every_changing_command_in_the_blame_view() {
        let reg = default_registry::<DefaultHost>();
        for cmd in CHANGING_COMMANDS {
            let mut ed = make_editor_with_lines(&["a", "b"]);
            ed.set_view_mode(hjkl_engine::ViewMode::Blame);
            let result = try_dispatch(&reg, &mut ed, cmd);
            assert_eq!(
                result,
                Some(ExEffect::Error(
                    "E21: Cannot make changes in the read-only blame view".into()
                )),
                "`:{}`",
                cmd
            );
            assert_eq!(
                buf_lines(&ed),
                vec!["a", "b"],
                "`:{}` changed the buffer",
                cmd
            );
        }
    }

    #[test]
    fn a_modifiable_buffer_runs_the_changing_commands() {
        let reg = default_registry::<DefaultHost>();
        for cmd in CHANGING_COMMANDS {
            let mut ed = make_editor_with_lines(&["a", "b"]);
            let result = try_dispatch(&reg, &mut ed, cmd);
            assert!(
                !matches!(&result, Some(ExEffect::Error(msg)) if msg.starts_with("E21")),
                "`:{}` was refused on a modifiable buffer: {result:?}",
                cmd
            );
        }
    }

    #[test]
    fn dispatch_refuses_shell_commands_while_shell_is_disabled() {
        let reg = default_registry::<DefaultHost>();
        let mut ed = make_editor_with_lines(&["a"]);
        hjkl_engine::policy::with_shell_disabled_for_test(|| {
            for cmd in [
                "!echo hi",
                "%!cat",
                "r !echo hi",
                "0r !echo hi",
                "grep needle",
                "lgrep needle",
                "make",
                "lmake",
            ] {
                assert_eq!(
                    try_dispatch(&reg, &mut ed, cmd),
                    Some(ExEffect::Error(SHELL_COMMANDS_DISABLED.into())),
                    "`:{}`",
                    cmd
                );
            }
            assert_eq!(
                buf_lines(&ed),
                vec!["a"],
                "no refused command changed the buffer"
            );
        });
    }

    #[test]
    fn shell_disabled_leaves_commands_that_need_no_shell_alone() {
        let reg = default_registry::<DefaultHost>();
        let tmp = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(tmp.path(), "hello\n").unwrap();
        hjkl_engine::policy::with_shell_disabled_for_test(|| {
            // `:r file` reads a file, not a shell.
            let mut ed = make_editor_with_lines(&["a"]);
            let cmd = format!("r {}", tmp.path().display());
            assert_eq!(try_dispatch(&reg, &mut ed, &cmd), Some(ExEffect::Ok));
            assert!(buf_lines(&ed).contains(&"hello".to_string()));
            // A buffer change that needs no shell still runs.
            let mut ed = make_editor_with_lines(&["b", "a"]);
            assert_eq!(try_dispatch(&reg, &mut ed, "sort"), Some(ExEffect::Ok));
            assert_eq!(buf_lines(&ed), vec!["a", "b"]);
        });
        // With the policy back to permissive (the thread-local override
        // restored), `:!` runs again.
        let mut ed = make_editor_with_lines(&["a"]);
        assert_ne!(
            try_dispatch(&reg, &mut ed, "!exit 0"),
            Some(ExEffect::Error(SHELL_COMMANDS_DISABLED.into())),
            "`:!` must run once shell-out is allowed again"
        );
    }

    #[test]
    fn shell_is_refused_before_modifiable() {
        let reg = default_registry::<DefaultHost>();
        let mut ed = nomodifiable_editor();
        hjkl_engine::policy::with_shell_disabled_for_test(|| {
            assert_eq!(
                try_dispatch(&reg, &mut ed, "%!cat"),
                Some(ExEffect::Error(SHELL_COMMANDS_DISABLED.into()))
            );
        });
    }
}
