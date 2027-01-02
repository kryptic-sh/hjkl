//! File, buffer, quit/write, and directory built-in ex commands.

use crate::{
    effect::ExEffect,
    range::LineRange,
};
use hjkl_engine::Host;

// ---- quit ------------------------------------------------------------------

pub(super) fn quit_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    _args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(ExEffect::Quit {
        force: false,
        save: false,
    })
}

pub(super) fn quit_force_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    _args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(ExEffect::Quit {
        force: true,
        save: false,
    })
}

// ---- write -----------------------------------------------------------------

/// `:w` / `:write` — save current buffer, or save to `<path>` when given.
pub(super) fn write_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(write_effect(args, false))
}

/// `:w!` / `:write!`.
pub(super) fn write_force_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(write_effect(args, true))
}

fn write_effect(args: &str, force: bool) -> ExEffect {
    let path = args.trim();
    if path.is_empty() {
        ExEffect::Save { force }
    } else {
        ExEffect::SaveAs {
            path: path.to_string(),
            force,
        }
    }
}

// ---- edit ------------------------------------------------------------------

/// `:e [path]` / `:edit [path]` — open or reload a file.
/// Returns `None` (defer to legacy) when no path given — legacy handles
/// the reload-current-buffer case via app-side logic.
pub(super) fn edit_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(ExEffect::EditFile {
        path: args.trim().to_string(),
        force: false,
    })
}

/// `:e! [path]` / `:edit! [path]` — open or force-reload a file.
pub(super) fn edit_force_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(ExEffect::EditFile {
        path: args.trim().to_string(),
        force: true,
    })
}

// ---- bdelete / bwipeout ----------------------------------------------------

/// `:bd` / `:bdelete` — close current buffer (no force).
pub(super) fn bdelete_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    _args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(ExEffect::BufferDelete {
        force: false,
        wipe: false,
    })
}

/// `:bd!` / `:bdelete!` — close current buffer (force).
pub(super) fn bdelete_force_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    _args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(ExEffect::BufferDelete {
        force: true,
        wipe: false,
    })
}

/// `:bw` / `:bwipeout` — wipe current buffer (no force).
pub(super) fn bwipeout_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    _args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(ExEffect::BufferDelete {
        force: false,
        wipe: true,
    })
}

/// `:bw!` / `:bwipeout!` — wipe current buffer (force).
pub(super) fn bwipeout_force_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    _args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(ExEffect::BufferDelete {
        force: true,
        wipe: true,
    })
}

/// `:wa` / `:wall` — write all modified buffers.
/// hjkl owns one buffer per Editor; behaviour parity with legacy: same as `:w`.
pub(super) fn wall_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    _args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(ExEffect::Save { force: false })
}

/// `:wa!` / `:wall!`.
pub(super) fn wall_force_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    _args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(ExEffect::Save { force: true })
}

// ---- wq / x ----------------------------------------------------------------

pub(super) fn wq_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    _args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(ExEffect::Quit {
        force: false,
        save: true,
    })
}

pub(super) fn wq_force_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    _args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(ExEffect::Quit {
        force: true,
        save: true,
    })
}

// ---- wqall -----------------------------------------------------------------

pub(super) fn wqall_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    _args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(ExEffect::Quit {
        force: false,
        save: true,
    })
}

// ---- qall ------------------------------------------------------------------

pub(super) fn qall_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    _args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(ExEffect::Quit {
        force: false,
        save: false,
    })
}

pub(super) fn qall_force_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    _args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(ExEffect::Quit {
        force: true,
        save: false,
    })
}

// ---- saveas / file ---------------------------------------------------------

/// `:saveas {path}` / `:sav {path}` — write buffer to `path` AND rename the
/// buffer identity so future `:w` writes there.
pub(super) fn saveas_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(saveas_effect(args, false))
}

/// `:saveas! {path}` / `:sav! {path}`.
pub(super) fn saveas_force_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    Some(saveas_effect(args, true))
}

fn saveas_effect(args: &str, force: bool) -> ExEffect {
    let path = args.trim();
    if path.is_empty() {
        return ExEffect::Error("E471: Argument required".into());
    }
    ExEffect::SaveAndRename {
        path: path.to_string(),
        force,
    }
}

/// `:file [{name}]` — no-arg: print filename + status; with-arg: rename
/// buffer in-memory without writing.
pub(super) fn file_handler<H: Host>(
    editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    let name = args.trim();
    if name.is_empty() {
        // No arg: surface filename + readonly info. Dirty state lives in the
        // app's slot (not the engine) so only readonly is checked here.
        let filename = editor
            .with_registers(|r| r.read('%').map(|s| s.text.clone()))
            .unwrap_or_else(|| "[No Name]".into());
        let ro_flag = if editor.is_readonly() { " [RO]" } else { "" };
        Some(ExEffect::Info(format!("\"{filename}\"{ro_flag}")))
    } else {
        Some(ExEffect::RenameBuffer {
            name: name.to_string(),
        })
    }
}

// ---- cd / pwd --------------------------------------------------------------

/// `:cd [{path}]` — change working directory. No arg → `$HOME`.
pub(super) fn cd_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    // `:cd` rewrites the process working directory, which is the confinement
    // root the RPC filesystem policy resolves against — a client could
    // otherwise `:cd /` and make every later `:w`/`:e` escape the original
    // subtree. Refuse outright while the policy is active. No-op in the TUI,
    // where the policy is off.
    if hjkl_engine::policy::fs_restricted() {
        return Some(ExEffect::Error(
            ":cd is disabled in RPC mode (filesystem policy is active)".to_string(),
        ));
    }
    let raw = args.trim();
    let target = if raw.is_empty() {
        crate::complete::home_dir().unwrap_or_else(|| ".".to_string())
    } else {
        raw.to_string()
    };
    match std::env::set_current_dir(&target) {
        Ok(()) => {
            let new_cwd = std::env::current_dir()
                .map_or_else(|_| target.clone(), |p| p.display().to_string());
            Some(ExEffect::Cwd(new_cwd))
        }
        Err(e) => Some(ExEffect::Error(format!("{target}: {e}"))),
    }
}

/// `:pwd` — print working directory.
pub(super) fn pwd_handler<H: Host>(
    _editor: &mut hjkl_engine::Editor<hjkl_buffer::View, H>,
    _args: &str,
    _range: Option<LineRange>,
) -> Option<ExEffect> {
    let cwd = std::env::current_dir().map_or_else(|_| "?".to_string(), |p| p.display().to_string());
    Some(ExEffect::Info(cwd))
}

#[cfg(test)]
mod tests {
    use super::super::register_builtins;
    use super::*;
    use crate::test_util::make_editor;
    // ── quit_handler ─────────────────────────────────────────────────────────

    #[test]
    fn quit_handler_returns_quit_no_force_no_save() {
        let mut ed = make_editor();
        let result = quit_handler(&mut ed, "", None);
        assert_eq!(
            result,
            Some(ExEffect::Quit {
                force: false,
                save: false
            })
        );
    }

    // ── quit_force_handler ───────────────────────────────────────────────────

    #[test]
    fn quit_force_handler_returns_quit_force_no_save() {
        let mut ed = make_editor();
        let result = quit_force_handler(&mut ed, "", None);
        assert_eq!(
            result,
            Some(ExEffect::Quit {
                force: true,
                save: false
            })
        );
    }

    // ── write_handler ────────────────────────────────────────────────────────

    #[test]
    fn write_handler_no_args_returns_save() {
        let mut ed = make_editor();
        let result = write_handler(&mut ed, "", None);
        assert_eq!(result, Some(ExEffect::Save { force: false }));
    }

    #[test]
    fn write_handler_with_path_returns_save_as() {
        let mut ed = make_editor();
        let result = write_handler(&mut ed, "  /tmp/test.txt  ", None);
        assert_eq!(
            result,
            Some(ExEffect::SaveAs {
                path: "/tmp/test.txt".to_string(),
                force: false
            })
        );
    }

    #[test]
    fn write_handler_whitespace_only_returns_save() {
        let mut ed = make_editor();
        let result = write_handler(&mut ed, "   ", None);
        // trim() → empty → Save
        assert_eq!(result, Some(ExEffect::Save { force: false }));
    }

    #[test]
    fn write_force_handler_marks_both_effects_forced() {
        let mut ed = make_editor();
        assert_eq!(
            write_force_handler(&mut ed, "", None),
            Some(ExEffect::Save { force: true })
        );
        assert_eq!(
            write_force_handler(&mut ed, "out.txt", None),
            Some(ExEffect::SaveAs {
                path: "out.txt".to_string(),
                force: true
            })
        );
    }

    // ── wall_handler ─────────────────────────────────────────────────────────

    #[test]
    fn wall_handler_returns_save() {
        let mut ed = make_editor();
        let result = wall_handler(&mut ed, "", None);
        assert_eq!(result, Some(ExEffect::Save { force: false }));
    }

    // ── edit_handler ─────────────────────────────────────────────────────────

    #[test]
    fn edit_handler_with_path_returns_edit_file_no_force() {
        let mut ed = make_editor();
        let result = edit_handler(&mut ed, "  foo.txt  ", None);
        assert_eq!(
            result,
            Some(ExEffect::EditFile {
                path: "foo.txt".to_string(),
                force: false,
            })
        );
    }

    #[test]
    fn edit_force_handler_sets_force_flag() {
        let mut ed = make_editor();
        let result = edit_force_handler(&mut ed, "bar.txt", None);
        assert_eq!(
            result,
            Some(ExEffect::EditFile {
                path: "bar.txt".to_string(),
                force: true,
            })
        );
    }

    // ── bdelete / bwipeout ───────────────────────────────────────────────────

    #[test]
    fn bdelete_handler_returns_buffer_delete_no_force_no_wipe() {
        let mut ed = make_editor();
        let result = bdelete_handler(&mut ed, "", None);
        assert_eq!(
            result,
            Some(ExEffect::BufferDelete {
                force: false,
                wipe: false,
            })
        );
    }

    #[test]
    fn bdelete_force_handler_returns_buffer_delete_force_no_wipe() {
        let mut ed = make_editor();
        let result = bdelete_force_handler(&mut ed, "", None);
        assert_eq!(
            result,
            Some(ExEffect::BufferDelete {
                force: true,
                wipe: false,
            })
        );
    }

    #[test]
    fn bwipeout_handler_returns_buffer_delete_no_force_wipe() {
        let mut ed = make_editor();
        let result = bwipeout_handler(&mut ed, "", None);
        assert_eq!(
            result,
            Some(ExEffect::BufferDelete {
                force: false,
                wipe: true,
            })
        );
    }

    #[test]
    fn bwipeout_force_handler_returns_buffer_delete_force_wipe() {
        let mut ed = make_editor();
        let result = bwipeout_force_handler(&mut ed, "", None);
        assert_eq!(
            result,
            Some(ExEffect::BufferDelete {
                force: true,
                wipe: true,
            })
        );
    }

    // bdelete vs bwipeout — wipe flag must differ
    #[test]
    fn bdelete_and_bwipeout_differ_only_in_wipe_flag() {
        let mut ed = make_editor();
        let bd = bdelete_handler(&mut ed, "", None);
        let bw = bwipeout_handler(&mut ed, "", None);
        match (bd, bw) {
            (
                Some(ExEffect::BufferDelete {
                    wipe: bd_wipe,
                    force: bd_force,
                }),
                Some(ExEffect::BufferDelete {
                    wipe: bw_wipe,
                    force: bw_force,
                }),
            ) => {
                assert!(!bd_wipe, "bdelete wipe must be false");
                assert!(bw_wipe, "bwipeout wipe must be true");
                assert_eq!(bd_force, bw_force, "force flag should match");
            }
            other => panic!("unexpected: {other:?}"),
        }
    }

    // ── wq_handler / wq_force_handler ────────────────────────────────────────

    #[test]
    fn wq_handler_returns_quit_save_no_force() {
        let mut ed = make_editor();
        let result = wq_handler(&mut ed, "", None);
        assert_eq!(
            result,
            Some(ExEffect::Quit {
                force: false,
                save: true,
            })
        );
    }

    #[test]
    fn wq_force_handler_returns_quit_save_force() {
        let mut ed = make_editor();
        let result = wq_force_handler(&mut ed, "", None);
        assert_eq!(
            result,
            Some(ExEffect::Quit {
                force: true,
                save: true,
            })
        );
    }

    // ── wqall / qall / qall_force ────────────────────────────────────────────

    #[test]
    fn wqall_handler_returns_quit_save_no_force() {
        let mut ed = make_editor();
        let result = wqall_handler(&mut ed, "", None);
        assert_eq!(
            result,
            Some(ExEffect::Quit {
                force: false,
                save: true,
            })
        );
    }

    // ── xa / xall dispatch ───────────────────────────────────────────────────

    #[test]
    fn dispatch_xa_returns_write_quit_all() {
        let mut reg = crate::registry::Registry::<hjkl_engine::DefaultHost>::new();
        register_builtins(&mut reg);
        let mut ed = make_editor();
        let cmd = reg.resolve("xa").expect(":xa must resolve");
        let result = (cmd.run)(&mut ed, "", None);
        assert_eq!(
            result,
            Some(ExEffect::Quit {
                force: false,
                save: true,
            })
        );
    }

    #[test]
    fn dispatch_xall_returns_write_quit_all() {
        let mut reg = crate::registry::Registry::<hjkl_engine::DefaultHost>::new();
        register_builtins(&mut reg);
        let mut ed = make_editor();
        let cmd = reg.resolve("xall").expect(":xall must resolve");
        let result = (cmd.run)(&mut ed, "", None);
        assert_eq!(
            result,
            Some(ExEffect::Quit {
                force: false,
                save: true,
            })
        );
    }

    #[test]
    fn dispatch_xa_force_returns_write_quit_all_force() {
        // :xa! mirrors :wqa! — the registry maps both to wqall_handler which
        // returns force=false (same as :wqa! by design; the ! means "force
        // write errors", not the Quit::force flag which controls unsaved-buffer
        // checking).
        let mut reg = crate::registry::Registry::<hjkl_engine::DefaultHost>::new();
        register_builtins(&mut reg);
        let mut ed = make_editor();
        let cmd = reg.resolve("xa!").expect(":xa! must resolve");
        let result = (cmd.run)(&mut ed, "", None);
        assert_eq!(
            result,
            Some(ExEffect::Quit {
                force: false,
                save: true,
            })
        );
    }

    #[test]
    fn dispatch_xa_matches_wqa_effect() {
        // Verify :xa and :wqa resolve to handlers that return identical ExEffect.
        let mut reg = crate::registry::Registry::<hjkl_engine::DefaultHost>::new();
        register_builtins(&mut reg);
        let mut ed = make_editor();
        let xa_cmd = reg.resolve("xa").expect(":xa must resolve");
        let wqa_cmd = reg.resolve("wqa").expect(":wqa must resolve");
        let xa_result = (xa_cmd.run)(&mut ed, "", None);
        let wqa_result = (wqa_cmd.run)(&mut ed, "", None);
        assert_eq!(xa_result, wqa_result);
    }

    #[test]
    fn dispatch_xa_force_matches_wqa_force_effect() {
        let mut reg = crate::registry::Registry::<hjkl_engine::DefaultHost>::new();
        register_builtins(&mut reg);
        let mut ed = make_editor();
        let xa_cmd = reg.resolve("xa!").expect(":xa! must resolve");
        let wqa_cmd = reg.resolve("wqa!").expect(":wqa! must resolve");
        let xa_result = (xa_cmd.run)(&mut ed, "", None);
        let wqa_result = (wqa_cmd.run)(&mut ed, "", None);
        assert_eq!(xa_result, wqa_result);
    }

    #[test]
    fn qall_handler_returns_quit_no_save_no_force() {
        let mut ed = make_editor();
        let result = qall_handler(&mut ed, "", None);
        assert_eq!(
            result,
            Some(ExEffect::Quit {
                force: false,
                save: false,
            })
        );
    }

    #[test]
    fn qall_force_handler_returns_quit_force_no_save() {
        let mut ed = make_editor();
        let result = qall_force_handler(&mut ed, "", None);
        assert_eq!(
            result,
            Some(ExEffect::Quit {
                force: true,
                save: false,
            })
        );
    }

    // ── cd_handler / pwd_handler ─────────────────────────────────────────────

    #[test]
    fn cd_handler_valid_dir_returns_cwd() {
        let mut ed = make_editor();
        let tmp = std::env::temp_dir();
        let result = cd_handler(&mut ed, &tmp.to_string_lossy(), None);
        match result {
            Some(ExEffect::Cwd(path)) => {
                assert!(!path.is_empty(), "Cwd path must not be empty");
            }
            other => panic!("expected Cwd, got {other:?}"),
        }
    }

    #[test]
    fn cd_handler_invalid_dir_returns_error() {
        let mut ed = make_editor();
        let bogus = std::env::temp_dir().join("nonexistent_hjkl_test_dir_xyz");
        let result = cd_handler(&mut ed, &bogus.to_string_lossy(), None);
        assert!(
            matches!(result, Some(ExEffect::Error(_))),
            "expected Error, got {result:?}"
        );
    }

    #[test]
    fn pwd_handler_returns_info() {
        let mut ed = make_editor();
        let result = pwd_handler(&mut ed, "", None);
        assert!(
            matches!(result, Some(ExEffect::Info(_))),
            "expected Info, got {result:?}"
        );
    }
}
