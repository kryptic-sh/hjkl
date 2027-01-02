# Deferred refactors and cleanups

2026-07-27

- Collapse `Settings` and the `Options` types into one (large).
- Triage the `unnecessary_wraps` in the dispatch tables family by family; the
  signatures are uniform across each table.
- The multicursor `lens` vector is rebuilt per edit, O(buffer), while extra
  selections exist.
- `hjkl-statusline`, `hjkl-prompt-tui`, `hjkl-editor-tui`, `hjkl-which-key` and
  `hjkl-buffer-tui` each truncate by adding up `UnicodeWidthChar::width`, with
  different tab handling. Not checked whether any disagrees with `paint_row`,
  nor the preview column math in `hjkl-picker`.
- `is_safe_relative_path` (`hjkl-bonsai`), `safe_join` (`hjkl-anvil`) and
  `path_escapes` (`hjkl-engine` `policy`) check the same thing with different
  contracts. Moving them onto `hjkl_fs::resolve_under`, which also catches a
  symlink in the prefix, is a behaviour change.
- Two files of `apps/hjkl/src/app` still hold a second topic after the moves:
  `buffer_ops.rs` saves cursors and undofiles (`persist_*`), and `window.rs`
  hands focus over to tmux and tmxr (`NavStep`, `nav_step`, `handoff_program`).
- A new `AppAction` variant that nobody routes is dropped silently: `_` in
  `dispatch_action_table` hands it to `dispatch_engine_action`, which ends in
  `_ => {}`. Naming the engine's variants in the table would make it a compile
  error (`dispatch_action_stays_small` limits that function's length).
- Comments in `apps/hjkl/src/app` that say something untrue (found 2027-01-02):
  `handle_disk_change_key` claims to return `true` only once the prompt is
  dismissed, but an unknown key returns `true` too; the doc links to
  `checktime_all` and `AppTheme` look unresolvable (rustdoc not run); a comment
  in `startup.rs` puts the readonly dual write in `check_recovery_on_open`, but
  it is in `check_recovery_locked`; the doc of `indent_flash_bg` in `theme.rs`
  says 150 ms, but `INDENT_FLASH_DURATION` is 75 ms; three doc links to
  `HOVER_DELAY` do not resolve, since it is private to `event_loop/mod.rs`; the
  doc of `build_slot` names `wait_for_initial_result`, which is gone, and says
  `App::new` always passes a path; `slots_mut` names `active_slot_mut` and
  `load_stdin_buffer` names `event_loop::handle_key`, which do not exist; a
  comment in `syntax.rs` lists the files that use its re-exports, incompletely.
  In the renderer: `buffer_pane`, named in the docs of `render/mod.rs`,
  `theme.rs` and `app/buffer_slot.rs`, does not exist; the doc of
  `buffer_background_style` sits on `frame_background_style`;
  `diag_severity_style` has two opening sentences; comments in
  `app/mouse/coords.rs` and `folds.rs` of `hjkl-buffer` name a `render.rs` that
  is a directory in `hjkl-buffer-tui` now. `render/popups.rs` says
  `hit_test_window` reads the window editor, but it reads only `last_rect`. In
  `app/mouse/`: the doc of `cell_to_doc` sits on `box_plan_doc_row` and
  describes a `line_fn` callback that does not exist, and `Zone::None` is
  documented as "e.g. the status line", which has `Zone::StatusLine`. In
  `nvim_api/`: `replace_termcodes` documents `<C-x>` for letters only but also
  turns digits into control bytes, and `byte_col_to_char_col` does not say that
  a negative column means the line end. In the event loop: `handle_key_event`
  and `handle_resize` name `run()`, which is `run_event_loop`; comments in
  `chord_routing.rs`, `keymap_build.rs`, `hjkl-app`'s `keymap_actions.rs` and
  the tests `lsp.rs`, `splits_windows.rs` and `misc.rs` place code in
  `event_loop.rs` that is not there. In `app/quickfix/`:
  `qf_rebuild_dock_buffer` points at an argument in the module doc that is not
  there and lists `directory` and `preview_highlighters`, which `qf_dock_spans`
  does not read; the doc of `set_loclist` says it opens the popup, but it fills
  the list and closes the dock; other docs say "popup" for what is the dock now.
  In `app/prompt/completion.rs`, the doc of `accept_command_completion` sits on
  `computed_command_accept_text`. In `app/explorer/`: the module doc of `mod.rs`
  calls the explorer a read-only buffer, but it is modifiable; the doc of
  `ID_SEP` says it is re-exported, but it is only imported; the doc of
  `FsOp::Trash` cites `crate::app::trash`, which is `hjkl_app::trash`. In
  `cli/mod.rs`: comments in `parse_argv` say that `apply_vim_tokens` checks
  `args.headless`, which it does not, and that `main` handles a bare `-r` before
  the caller, but it does so after `parse_args` returns; the doc of
  `apply_vim_tokens` says `main` prints the warnings, but `parse_args` does. The
  doc of `dispatch_git_action` in `app/picker_glue/git.rs` says every arm opens
  a picker, but `GitBlameLine` toggles the blame column; the module doc of
  `chord_routing.rs` claims `to_ttyr`, which is in `hjkl-keymap-tui`. In
  `app/syntax_glue.rs`, the doc of `recompute_and_install` says it returns
  spans, and in `app/git_refresh.rs` that of `refresh_blame` names a `force`
  parameter; neither is so.
