# Refactor: file sizes, seams, names and Rust idiom

**Status: in progress (2026-12-30).** The owner asked for a plan that brings all
the code in line with the organisation rules in `AGENTS.md`, and gave the
go-ahead on 2026-12-26. Test files (T1–T6), engine and vim (E1a–E17, EC1–EC18)
and libraries (L1–L15, LC1–LC14) done.

This file holds the rules, the survey, the names, the idiom changes, the checks
and the decisions. The slices for each area are in their own files:

- test files: slices T1 to T6 — done 2026-12-29.
- engine and vim: slices E1a–E17 and cuts EC1–EC18 — done 2026-12-29.
- libraries: moves L1–L15 and cuts LC1–LC14 — done 2026-12-30.
- [the editor](./refactor-app.md): slices A1 to A17, then cuts AC1 to AC22.

The line counts in the survey were measured at `5299c8a1`, with inline
`#[cfg(test)]` modules counted as tests.

## Rules for every slice

- A move slice splits one source file. Inside it, each new module is its own
  commit where that keeps the diff readable.
- A move changes no behaviour, renames nothing and reorders nothing. Old paths
  are re-exported. Visibility widens no further than `pub(super)` or
  `pub(crate)`.
- Keep the big type in the parent module. Each child gets its own `impl` block.
- The repository uses `x/mod.rs`. New directories follow that.
- Split-out unit tests go to `<module>/tests.rs`. Inline tests move with the
  code they test.
- A move is proven by comparing old and new lines, and by listing test names
  before and after (module paths dropped, duplicates counted). The reviewer
  repeats the comparison with a script, shown first to catch a planted change.
- A cut is one function per commit. Its proof is putting the pieces back and
  comparing them with the old function.
- Order: all moves in an area, then its cuts, then renames, then idiom changes.
  An idiom change never rides in a move.

## Order

1. **Test files.** They change no production code and give the later moves
   smaller files to check.
2. **Engine and vim.** The libraries the editor sits on.
3. **Other libraries.** Independent of the engine and vim, so the two can run
   side by side.
4. **[One seam for every command](./command-seam.md)** comes before the editor
   and takes over some of its cuts. It needs only the test files first.
5. **The editor.** Last, so [the kitty keyboard plan](./kitty-keyboard.md) has
   had time to land its current phase.
6. **Renames (N)**, after every move.
7. **Idiom changes (I)**, after the renames. I5 is the one exception: it takes
   the place of a move slice in the editor plan.

## Survey

459 Rust files, 145,073 production and 131,156 test lines. 25 files are past the
limits (over 1,500 production or 3,000 test lines) and 13 more are between 1,000
and 1,500 production lines.

The 38 files past or near the limits were read in full. In a first pass the
comment lines of the source files were left out. The test files past the limit
were read by their section headers and helpers. Every other source file was read
by its module doc and item names only, not line by line.

No JavaScript, Python, shell, C, Lua or shader file is tracked. The largest
non-Rust code file is `.github/workflows/ci.yml` (831 lines), one workflow. The
large `.toml` and `.scm` files are data.

### Past the limits

| File                                                  | Prod / tests | Verdict (slice)                                                                                                                                                          |
| ----------------------------------------------------- | ------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `crates/hjkl-engine/src/editor.rs`                    | 5793 / 1954  | `editor/`: content edits, settings, marks, registers, search, jumps, changes, history, viewport, cursor, folds, content, discipline and others (E1a, E1b)                |
| `crates/hjkl-ex/src/builtins.rs`                      | 3651 / 1659  | `builtins/`: one module per command family (L1)                                                                                                                          |
| `apps/hjkl/src/app/ex_dispatch.rs`                    | 3409 / 0     | swap, recovery, disk changes, LSP info and theme to `app/` (A1); `ex_dispatch/`: effects, set, put, splits, tabs, write, edit, expand, diagnostics, anvil (A2)           |
| `apps/hjkl/src/app/mod.rs`                            | 3188 / 43    | load, focus, window editors, sync, format, menu actions, two animations; state types to their owners (A3)                                                                |
| `apps/hjkl/src/render.rs`                             | 3100 / 1533  | `render/`: status line, window view, gutter, top bar, picker, popups (A4)                                                                                                |
| `apps/hjkl/src/app/lsp_glue.rs`                       | 2855 / 501   | `lsp_glue/`: position, language, events, notify, goto, completion, hover, edits (A5)                                                                                     |
| `crates/hjkl-vim/src/editor_ext.rs`                   | 2709 / 0     | `editor_ext/`: the trait, and its `impl` in a second file; long bodies cut out after (E7)                                                                                |
| `apps/hjkl/src/nvim_api.rs`                           | 2577 / 3496  | `nvim_api/`: wire, server, params, options, input, functions (A6); one module per object family with the `dispatch` cuts (AC1a to AC1g); tests in `nvim_api/tests/` (T1) |
| `apps/hjkl/src/app/event_loop.rs`                     | 2450 / 69    | `event_loop/`: run loop, keys, insert keys, mouse events (A7)                                                                                                            |
| `crates/hjkl-app/src/picker_git.rs`                   | 2292 / 0     | `picker_git/`: commit, style, status, log, branches, stash, tags, remotes (L10)                                                                                          |
| `apps/hjkl/src/app/explorer.rs`                       | 2142 / 2844  | `explorer/`: tree, render, pane, edit, git, actions; `explorer_reconcile` becomes `explorer/reconcile.rs` (A8)                                                           |
| `crates/hjkl-bonsai/src/highlighter.rs`               | 2064 / 589   | `highlighter/`: parse, compile, spans, query, injections, errors, allocator (L3)                                                                                         |
| `crates/hjkl-buffer-tui/src/render.rs`                | 1853 / 3554  | `render/`: types, gutter, row, blame, overlays, folds; `BufferView` stays in `mod.rs`; tests in `render/tests/` (T2, L7)                                                 |
| `crates/hjkl-clipboard/src/backend/wayland_thread.rs` | 1796 / 1755  | `wayland_thread/`: protocol, init, state, events, ops, io (L5)                                                                                                           |
| `crates/hjkl-buffer/src/undo.rs`                      | 1719 / 1651  | `undo/`: delta, tree, walk, prune, serial (E17)                                                                                                                          |
| `crates/hjkl-vim/src/vim/text_object.rs`              | 1713 / 155   | `text_object/`: sentence, tag, quote, bracket, paragraph; abbreviation expansion to `vim/abbrev.rs` (E9)                                                                 |
| `crates/hjkl-vim/src/normal.rs`                       | 1678 / 0     | `normal/`: visual, pending, brackets, sneak, macros (E8)                                                                                                                 |
| `crates/hjkl-clipboard/src/backend/x11_thread.rs`     | 1676 / 1053  | `x11_thread/`: events, serve, get, set, mime (L6)                                                                                                                        |
| `apps/hjkl/src/app/ex_host_cmds.rs`                   | 1631 / 0     | one data struct and a table first (I5); split only if still over                                                                                                         |
| `crates/hjkl-engine/src/types.rs`                     | 1622 / 837   | `types/`: options, host, buffer traits, selection, style, input, snapshot, errors (E2)                                                                                   |
| `crates/hjkl-engine/src/motions.rs`                   | 1574 / 1306  | `motions/`: horizontal, vertical, word, paragraph, brackets, viewport (E3)                                                                                               |
| `crates/hjkl-vim-tui/tests/vim_fsm.rs`                | 0 / 6429     | `tests/vim_fsm/` by feature (T3)                                                                                                                                         |
| `apps/hjkl/src/app/tests/keymap.rs`                   | 0 / 5733     | `tests/keymap/` by feature (T4)                                                                                                                                          |
| `apps/hjkl/src/app/tests/ex.rs`                       | 0 / 4391     | `tests/ex/` by feature (T5)                                                                                                                                              |
| `crates/hjkl-engine-tui/tests/editor_behavior.rs`     | 0 / 3499     | `tests/editor_behavior/` by feature (T6)                                                                                                                                 |

### Between 1,000 and 1,500 production lines

| File                                         | Prod / tests | Verdict (slice)                                                            |
| -------------------------------------------- | ------------ | -------------------------------------------------------------------------- |
| `crates/hjkl-vim/src/vim/command.rs`         | 1492 / 159   | number, join and paste out to `vim/number.rs`, `join.rs`, `paste.rs` (E10) |
| `crates/hjkl-syntax/src/lib.rs`              | 1469 / 1124  | `types.rs` and `by_row.rs` out (L8)                                        |
| `crates/hjkl-vim/src/vim/motion.rs`          | 1370 / 0     | `motion/`: parse, execute, apply, screen, search, find bracket (E11)       |
| `crates/hjkl-vim/src/vim/visual_ops.rs`      | 1338 / 0     | block operators and visual replace out (E12)                               |
| `crates/hjkl-anvil/src/installer.rs`         | 1300 / 1174  | `installer/`: github, archive, package managers, finalize (L9)             |
| `apps/hjkl/src/app/mouse.rs`                 | 1247 / 1403  | `mouse/`: coordinates, hit testing, clicks (A9)                            |
| `apps/hjkl/src/app/quickfix.rs`              | 1239 / 246   | `quickfix/`: list sources and the dock view (A10)                          |
| `apps/hjkl/src/app/prompt.rs`                | 1221 / 0     | `prompt/`: command, search, filter, command-line window (A11)              |
| `crates/hjkl-vim/src/vim/insert_bridges.rs`  | 1139 / 0     | leave: one job, the insert-mode keys                                       |
| `crates/hjkl-layout/src/lib.rs`              | 1109 / 1141  | leave: one job, the layout tree                                            |
| `crates/hjkl-vim/src/vim/text_object_ops.rs` | 1098 / 362   | reflow, indent and case out (E13)                                          |
| `apps/hjkl/src/main.rs`                      | 1023 / 550   | `cli.rs` and the swap listing out (A12)                                    |
| `crates/hjkl-app/src/git.rs`                 | 1020 / 887   | `git/`: status, changes, hunks, git commands, blame (L11)                  |

### Smaller files with a second responsibility

| File                                    | Prod / tests | Verdict (slice)                                                     |
| --------------------------------------- | ------------ | ------------------------------------------------------------------- |
| `crates/hjkl-mangler/src/lib.rs`        | 978 / 648    | range, formatters, probe and worker modules (L13)                   |
| `apps/hjkl/src/app/chord_routing.rs`    | 939 / 0      | macro replay to `macro_replay.rs` (A15)                             |
| `apps/hjkl/src/app/syntax_glue.rs`      | 938 / 299    | git refresh, anvil jobs and preview highlighting out (A14)          |
| `crates/hjkl-buffer/src/buffer.rs`      | 930 / 616    | rope helpers out; `View` method groups into child modules (E16)     |
| `crates/hjkl-engine/src/substitute.rs`  | 928 / 927    | parse, replacement expansion and apply (E4)                         |
| `crates/hjkl-ex/src/complete.rs`        | 926 / 1545   | path completion and its cache out (L2)                              |
| `crates/hjkl-menu/src/lib.rs`           | 910 / 587    | the built menus to `builders.rs` (L14)                              |
| `crates/hjkl-bonsai/src/folds.rs`       | 908 / 527    | marker folds and the injection cache out (L4)                       |
| `crates/hjkl-vim/src/vim/comment.rs`    | 854 / 383    | insert session start and finish to `insert_session.rs` (E14)        |
| `apps/hjkl/src/app/window.rs`           | 830 / 0      | the `nvim_*` accessors to `app/nvim_access.rs` (A17)                |
| `apps/hjkl/src/app/picker_glue.rs`      | 760 / 0      | git actions out (A16)                                               |
| `apps/hjkl/src/app/types.rs`            | 736 / 73     | `buffer_slot.rs`; LSP types to `lsp_glue`; mouse flags (A13)        |
| `apps/hjkl/src/app/buffer_ops.rs`       | 721 / 0      | the `nvim_*` accessors to `app/nvim_access.rs` (A17)                |
| `crates/hjkl-picker/src/source/rg.rs`   | 706 / 106    | grep backend detection and parsing out (L15)                        |
| `crates/hjkl-engine/src/search.rs`      | 691 / 715    | vim pattern translation out (E5)                                    |
| `crates/hjkl-engine/src/buffer_impl.rs` | 652 / 422    | the fold providers out (E6)                                         |
| `crates/hjkl-app/src/config.rs`         | 622 / 313    | writing back to the config file out (L12)                           |
| `crates/hjkl-vim/src/vim/bridges.rs`    | 622 / 38     | a grab bag; each item moves to the module that owns its topic (E15) |

Every other file was skimmed, and there is nothing to split in it.

## Long functions

The cuts, with their steps, are in each area file. The longest are
`nvim_api::dispatch` (1677 lines), `render_window` (1338), `handle_keypress`
(752), `step_normal` (748), `handle_mouse` (600), `route_chord_key_inner` (599),
`dispatch_engine_action` (590) and `BufferView::render` (542).

Left whole: `register_builtins` and `build_app_keymap` are declarative tables,
and `named_color` is a lookup table.

## Names

Names fixed from outside stay: vim commands, options and keys, `nvim_*` RPC
methods, LSP, Wayland and X11 protocol names, and outside environment variables
(`HOME`, `XDG_*`, `NIX_LD`, `TMXR`).

| Old                                                                                                                                                                                       | New                                                                                                                                                                                      | Kind               | Users see it                                                                                                                                           |
| ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `autoclose-tag` (`act` stays)                                                                                                                                                             | `autoclose_tag`                                                                                                                                                                          | option, config key | yes, see below                                                                                                                                         |
| `[editor] chord_timeout_ms`                                                                                                                                                               | `[options] timeoutlen`                                                                                                                                                                   | config key         | yes; I14 and decision 2                                                                                                                                |
| `HJKL_RPC_READ_CAP`                                                                                                                                                                       | `HJKL_RPC_READ_MAX_BYTES`                                                                                                                                                                | environment        | yes, for `--embed` and `--nvim-api`. The old name is ignored with no message, so a lower cap someone set is lost: it fails open. The changelog says so |
| `E2E_SETTLE_MS`, `E2E_SPAWN_MS`, `E2E_WRITE_MS`                                                                                                                                           | `HJKL_E2E_SETTLE_MS`, `HJKL_E2E_SPAWN_MS`, `HJKL_E2E_WRITE_MS`                                                                                                                           | environment (test) | contributors. An old name is ignored with no message                                                                                                   |
| `RPC_READ_CAP`, `rpc_read_cap`                                                                                                                                                            | `RPC_READ_MAX_BYTES`, `rpc_read_max_bytes`                                                                                                                                               | constant, function | no                                                                                                                                                     |
| `MAX_MSG_SIZE`, `MAX_RPC_LINE`                                                                                                                                                            | `MSG_MAX_BYTES`, `RPC_LINE_MAX_BYTES`                                                                                                                                                    | constants          | no                                                                                                                                                     |
| `SEARCH_HISTORY_MAX`, `CHANGE_LIST_MAX`, `JUMPLIST_MAX`                                                                                                                                   | `*_CAPACITY`                                                                                                                                                                             | public constants   | library callers                                                                                                                                        |
| `filestate::CAP`                                                                                                                                                                          | `filestate::CAPACITY`                                                                                                                                                                    | public constant    | library callers                                                                                                                                        |
| `DEFAULT_HISTORY_CAP` (`hjkl-holler`)                                                                                                                                                     | `DEFAULT_HISTORY_CAPACITY`                                                                                                                                                               | public constant    | library callers                                                                                                                                        |
| `HISTORY_CAP`, `KEYFRAME_CAP`, `WARM_CAP`, `MATCH_CAP`, `HARD_CAP`                                                                                                                        | `*_CAPACITY`                                                                                                                                                                             | constants          | no                                                                                                                                                     |
| `RG_CAP`, `GREP_CAP`, `FINDSTR_CAP`                                                                                                                                                       | one `MATCH_CAPACITY`                                                                                                                                                                     | constants          | no                                                                                                                                                     |
| `SEED_SCAN_CAP`                                                                                                                                                                           | `SEED_SCAN_MAX_LINES`                                                                                                                                                                    | constant           | no                                                                                                                                                     |
| `OSC52_MAX`                                                                                                                                                                               | `OSC52_MAX_BYTES`                                                                                                                                                                        | constant           | no                                                                                                                                                     |
| `MAX_HEADER_LEN`, `MAX_UNDO_LEN`, `MAX_BODY_LEN` (in `swap.rs` and in `undofile.rs`), `filestate::MAX_LEN`                                                                                | `HEADER_MAX_BYTES`, `UNDO_MAX_BYTES`, `BODY_MAX_BYTES`, `STATE_FILE_MAX_BYTES`                                                                                                           | constants          | no                                                                                                                                                     |
| `MAX_FORMATTER_OUTPUT`, `MAX_DECOMPRESSED`                                                                                                                                                | `FORMATTER_OUTPUT_MAX_BYTES`, `DECOMPRESSED_MAX_BYTES`                                                                                                                                   | constants          | no                                                                                                                                                     |
| `MAX_SCAN_BYTES`, `MAX_DOWNLOAD_BYTES`, `MAX_EXTRACT_BYTES`, `MAX_READ_BYTES`, `MAX_PASTE_BYTES` (two), `MAX_INCR_TOTAL_BYTES`, `MAX_MESSAGE_BYTES`, `MAX_HEADER_BYTES`, `MAX_LINE_BYTES` | the same names as `*_MAX_BYTES`                                                                                                                                                          | constants          | only `hjkl_vim::MAX_PASTE_BYTES` is public                                                                                                             |
| `vim::MAX_COUNT` and `CountAccumulator::MAX_COUNT`                                                                                                                                        | one constant, the other removed                                                                                                                                                          | public constants   | library callers                                                                                                                                        |
| `Settings::ignore_case`                                                                                                                                                                   | `ignorecase`, as in `Options`                                                                                                                                                            | public field       | library callers                                                                                                                                        |
| `Editor::sync_buffer_from_textarea`                                                                                                                                                       | `sync_viewport_height`                                                                                                                                                                   | public method      | library callers. There is no textarea any more                                                                                                         |
| `Editor::sync_buffer_content_from_textarea`                                                                                                                                               | removed; it only calls the one above                                                                                                                                                     | public method      | library callers                                                                                                                                        |
| `is_replaying_macro_raw`, `recording_register`, `insert_pending_register`                                                                                                                 | removed; each repeats another `VimEditorExt` method                                                                                                                                      | public methods     | library callers                                                                                                                                        |
| the `*_bridge` functions in `hjkl-vim` (83)                                                                                                                                               | the name without the suffix; six already exist bare (`join_line`, `jump_back`, `jump_forward`, `indent_block`, `delete_to_eol`, `toggle_case_at_cursor`), so those six need another name | functions          | no                                                                                                                                                     |
| 94 `test_…` tests in `nvim_api.rs`, 4 in `wayland_socket.rs`                                                                                                                              | a sentence each                                                                                                                                                                          | tests              | no                                                                                                                                                     |

**`autoclose-tag` is a trap.** `[options]` keys are the `:set` names, so both
change together. The config structs deny unknown keys, so a config file with the
old key stops hjkl at startup: "unknown field", and no editor. The TUI exits
with status 2; `--embed`, `--nvim-api` and `--headless` load the same file and
exit with status 1. hjkl writes that key itself when the user runs
`:set autoclose-tag`, so users who never edited the file are hit too. A modeline
with the old name is ignored with no message. The changelog entry has to say
what to change.

Before 1.0 a rename keeps nothing of the old name: no alias, no deprecation
notice, no "renamed to" error (the owner, 2026-12-26). An old key fails like any
unknown one, and the changelog is what tells the user.

No public rename above is used by `buffr`, `inbx`, `sqeel` or `tmxr` (searched
2026-12-23). Each rename is its own commit with a changelog entry under
`### Changed (BREAKING)`.

Rename slices, after all moves: **N1** environment variables. **N2**
`autoclose_tag`. **N3** the constants, one crate per commit. **N4** `Settings`
and `Editor` items. **N5** `VimEditorExt` duplicates. **N6** the `_bridge`
suffix. **N7** test names. The timeout key is not here: it changes behaviour
(I14).

## What other projects have to follow

Their version requirements shield them until they upgrade, so each change is
made as part of that upgrade.

- **`sqeel`**: the `BufferView` literal in `sqeel-tui/src/render.rs` (I3f), the
  only one outside this repository; here `hjkl-picker-tui`, the editor's
  `render.rs`, the bench and the tests build or use it too. The `as BufferId`
  cast in `sqeel-core/src/lsp.rs` (I12). Already changed, not by a slice here:
  `ExEffect::Save { force }` and `SaveAs { path, force }`, which
  `sqeel-tui/src/lib.rs` matches.
- **`tmxr`**: `tmxr-server` does not name hjkl's `WindowId`, but it builds and
  reads `LayoutTree` leaves as plain numbers, in `layout`, `resurrect`, `model`,
  `pane_io`, `state_file`, `vars`, `cmds/window`, `server/panes` and
  `server/windows` (I12).
- **`buffr`**: `buffr-view-source/src/lib.rs` logs grammar and highlighter
  errors with `{e:#}`. That prints the whole chain for `anyhow`, but only the
  top message for a `thiserror` type. Nothing fails; the log loses the cause
  (I1). It has to walk `source`.
- **`inbx`**: nothing found.

## Rust idiom

The shared clippy lints are already in `[workspace.lints.clippy]`, and every
workspace member opts in. `hjkl-bonsai/xtask` and `hjkl-engine/fuzz` are
workspaces of their own and have no lints table (I15).

Each item below is one slice for each crate it touches. A change of behaviour,
or of a value kept on disk, is a slice of its own.

**I1. Typed errors in published libraries.** `hjkl-bonsai` (`Highlighter::new`,
`Grammar::load`, `GrammarLoader`, `Manifest`, `SourceCache` and others),
`hjkl-lang` (`LanguageDirectory::new`, `complete_load`) and `hjkl-lsp`
(`Server`, `testing::spawn_server_from_io`) return `anyhow`. They get error
types that implement `Error` and keep `source`. Callers that use `?` into
`anyhow` keep compiling; `sqeel`, `inbx` and `buffr` call these. A `{e:#}` on
one of the new types prints only the top message, so each such log, here and
downstream, has to walk `source`. `hjkl-anvil` uses `anyhow` only in its
`sync_anvil` binary, which is allowed.

**I2. `Result<_, String>`** (51 matches of
`git grep -E 'Result<.*, String>' -- '*.rs'`). The public library ones and the
one in the editor that is matched by its text:

| Slice | Crate          | Items                                                                                         |
| ----- | -------------- | --------------------------------------------------------------------------------------------- |
| I2a   | `hjkl-app`     | `git`: `stage_path`, `unstage_path`, `discard_path`, `commit_with_file`                       |
| I2b   | `hjkl-buffer`  | `ListChars::parse`, which becomes `FromStr`                                                   |
| I2c   | `hjkl-engine`  | `Editor::filter_range`, `policy::check_fs_path`, `OptionDesc::set`                            |
| I2d   | `hjkl-lsp`     | `ServerConfig::validate`                                                                      |
| I2e   | `hjkl-mangler` | `probe_tool`                                                                                  |
| I2f   | `apps/hjkl`    | `resolve_line_range`: `nvim_api` matches the text `"Index out of bounds"`; it becomes an enum |

`hjkl-form`'s `Validator` keeps `String`: the text is what the user reads.

**I3. Types instead of sentinels and flags.**

| Slice | Crate             | Change                                                                                                                                                                                     |
| ----- | ----------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| I3a   | `hjkl-engine`     | `Editor::mutate_edit` returns a made-up empty insert when the buffer cannot be changed. It returns `Option<Edit>` (public)                                                                 |
| I3b   | `hjkl-vim`        | `BlockCols::right == usize::MAX` means "to the end of each line": an enum. The `handle_*` functions in `normal.rs`, except `handle_normal_only`, always return `true`: they return nothing |
| I3c   | `hjkl-clipboard`  | `x11_thread` uses atom 0 with `Option<String>` for "no type": an enum                                                                                                                      |
| I3d   | `hjkl-app`        | `picker_git` adds a fake item to the list and flags it with an `AtomicBool`: rows become an enum                                                                                           |
| I3e   | `hjkl-bonsai`     | `Highlighter::grammar` returns `Option` and is always `Some` (public)                                                                                                                      |
| I3f   | `hjkl-buffer-tui` | `BufferView`'s indent-guide fields become one `Option<IndentGuides>` (public)                                                                                                              |
| I3g   | `apps/hjkl`       | `param_bool` returns a `Result` that is never an error                                                                                                                                     |

**I4. One copy of each fact.**

| Slice | Crate            | Copies to join                                                                                                                                                                                                             |
| ----- | ---------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| I4a   | `hjkl-engine`    | `record_jump`'s own `JUMPLIST_MAX` beside `types::JUMPLIST_MAX`; `settings_from_options` beside `Settings::apply_options`                                                                                                  |
| I4b   | `hjkl-ex`        | `uncomment_handler` repeats the marker lookup of `toggle_comment_range`                                                                                                                                                    |
| I4c   | `hjkl-app`       | `try_hunks_with_bytes` and `try_is_untracked` repeat `open_repo_for` and `head_blob`                                                                                                                                       |
| I4d   | `hjkl-app`       | the four copies of `fnv1a64` (the fourth is `fnv1a_64` in `picker_git`, which picks a colour and has the same constants). **Values kept on disk:** swap and undo paths depend on them, so pin the values with a test first |
| I4e   | `hjkl-syntax`    | `build_by_row` and `build_by_row_range`                                                                                                                                                                                    |
| I4f   | `hjkl-clipboard` | the paste MIME tables in `wayland_thread`, written three times                                                                                                                                                             |
| I4g   | `apps/hjkl`      | `do_split`, `do_vsplit`, `do_vnew`, `do_new`; the `"[No Name]"` text (`BufferSlot::display_name`); the tab label in `tabs_total_width` and `tab_x_ranges`; the value of `MAX_STEPS` repeated in a message                  |
| I4h   | `apps/hjkl`      | **Behaviour change:** `event_loop` repeats the after-insert-edit sequence four times, and three copies skip `shift_syntax_spans_for_edits`, `take_fold_ops` and `drain_engine_errors`. With a test                         |

The near copies among the `highlight_range*` methods are joined by their cut in
the libraries plan, and `BufferId` by I12.

**I5. `ex_host_cmds`** has 50 `impl HostCmd` blocks of the same shape
(`grep -c 'impl HostCmd' apps/hjkl/src/app/ex_host_cmds.rs`). One data struct
and a table. It is in the binary, so no public API changes.

**I6. `nvim_api` errors.** 109 arms
(`grep -c 'Err(e) => return err(stdout, msgid, &e)' apps/hjkl/src/nvim_api.rs`).
After AC1a to AC1g have made each method a function, it returns a `Result`, and
one place writes the reply. Separate commits from the cut.

**I7. `unreachable!` on a reply of the wrong kind** (16 in the two clipboard
threads and their backends). Each operation gets its own reply type. The three
`unreachable!("Visual zf takes its own path")` arms go away with a type for
visual operators.

**I8. Resources and `unsafe`.**

- `wayland_thread` closes raw file descriptors by hand. `OwnedFd`.
- `x11_thread` frees xcb replies with `libc::free` at each use. A wrapper with
  `Drop`.
- `CompiledArtifacts`, `CompiledFolds` and `CompiledRainbow` have
  `unsafe impl Send` and `Sync`. If every field is already `Send + Sync`, delete
  them and add a compile-time assertion, so a later field cannot slip through.
- The call of `install_mimalloc_allocator` in `main` has no `// SAFETY:`
  comment.

**I9. `expect` and `unwrap` on the OS or input.** The clipboard threads `expect`
a thread spawn. `lsp_glue` unwraps `self.lsp` after an `is_none` check, and
`explorer` unwraps its pane. `let … else` or an error. The buffer lock
`unwrap()`s stay (the policy is on `View`'s doc comment).

**I10. `#[allow]`.** `git grep -E '^\s*#!?\[(cfg_attr\(.*)?allow\(' -- '*.rs'`
finds 104. Each becomes `#[expect(…, reason = "…")]` on the smallest item, or
`allow` with a reason where the lint fires only in some builds. The crate-level
`allow(dead_code)` in `cf_hdrop`, `cf_html`, `dib_png`, `oneshot` and `reply`
narrows.

**I11. Smaller items.**

| Slice | Crate            | Change                                                                                                                                                                                                                                                                   |
| ----- | ---------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| I11a  | `apps/hjkl`      | `prompt` clones the whole history to step through it, where two fields could be borrowed at once                                                                                                                                                                         |
| I11b  | `apps/hjkl`      | **Behaviour change:** `do_edit` takes `&str`, so quickfix jumps pass `to_string_lossy()`, and `main` builds `split`, `vsplit`, `tabnew` and `cfile` commands with `display()` and no `escape_ex_path`, so a file named with `%` or `#` opens the wrong one. Pass `&Path` |
| I11c  | `hjkl-anvil`     | `run_subprocess` says it streams stderr, but it waits and then reports once per line; `atomic_symlink` reports an unsupported platform as an `Archive` error                                                                                                             |
| I11d  | `hjkl-clipboard` | **Behaviour change:** its threads print to stderr from a library, which can damage a terminal screen. Return the error to the caller                                                                                                                                     |

**I12. Newtypes for IDs** (decision 3).

- `BufferId`: `hjkl_engine::types::BufferId(pub u64)` already exists, is
  re-exported by `hjkl-editor`, and nothing builds one. `hjkl-buffer`,
  `hjkl-lsp` and `hjkl-mangler` each declare `type BufferId = u64`. The one type
  moves to `hjkl-buffer`, which `hjkl-engine` already depends on, and the engine
  re-exports it, so `types::BufferId` keeps its path. `hjkl-lsp` and
  `hjkl-mangler` do not depend on `hjkl-buffer` today and gain that dependency;
  for `hjkl-mangler`, which has only two, that is a real cost.
- `WindowId` in `hjkl-layout` is public.
- `NodeId` in `hjkl-buffer` is not exported, so it needs no decision.

**I13. Docs on public items.** Some public items have no `///`. Turn on
`#![warn(missing_docs)]` one library at a time and write what it lists.

**I14. One chord timeout** (decision 2, a change of behaviour).
`:set timeoutlen` changes only the engine's pending keys; the app's maps read
`[editor] chord_timeout_ms`. `timeoutlen` is then read by both. The cost: a
value at or below `which_key.delay_ms` keeps the which-key popup from painting,
and `:set timeoutlen` is saved to the config file, so it stays that way. The
startup warning that compares the two has to run on `:set` too. It is a
`tracing::warn!`, which the user does not see, so on `:set` it also goes to
`self.bus.warn`.

**I15. Lints** for `hjkl-bonsai/xtask` and `hjkl-engine/fuzz`: the same
`[lints.clippy]` table, written out. No CI step lints either crate, so the slice
adds one that runs
`cargo clippy --manifest-path crates/hjkl-bonsai/xtask/Cargo.toml --all-targets --locked -- -D warnings`
and the same for `crates/hjkl-engine/fuzz/Cargo.toml`.

## What breaks silently here

- **Re-exports.** A public item moved into a child module without `pub use`
  disappears from its old path, and nothing here warns. The consumers require
  older versions (`sqeel` `=0.43.4`, `inbx` `0.43`, `buffr` `0.46`, `tmxr`
  `0.47.0`), so a `[patch.crates-io]` override alone is ignored and the build
  proves nothing. Once per area, in a throwaway checkout of each consumer: raise
  its `hjkl-*` requirements to the workspace version, patch them to the tree as
  it was before the area, and port it until it builds. That is the baseline.
  Then point the patch at the new tree: it must build with no further change,
  and cargo must print no `patch ... was not used` warning. Nothing from the
  checkout is committed.
- **`include_str!` of source files.** `app/tests/formatter.rs` reads
  `editor.rs`, and `editor_behavior.rs` reads `motions.rs`. A split breaks the
  build, which is loud. The quiet part: each uses the file as a large sample, so
  pointing it at the new `mod.rs` shrinks the sample. `app/tests/misc.rs` reads
  `dispatch.rs` to bound the length of `dispatch_action`; it passes on the wrong
  text if that function moves.
- **`include_str!` of data.** `config.rs` reads `config.toml` and `folds.rs`
  reads `../queries/folds/*.scm`. Both paths change when the file becomes
  `mod.rs`. The build fails.
- **CI test filters.** `ci.yml`'s grammar step runs
  `package(hjkl) & test(/fold/)` and skips
  `test(small_edit_parse_and_walk_under_some_budget)`. `.config/nextest.toml`
  matches `test(/rust_fold/)`, `test(/all_bundled_fold/)` and `binary(e2e)`. The
  filters match the whole test path, so a module name with or without `fold`
  changes what runs. Compare the list each filter selects before and after.
- **Integration tests split into a directory** keep their binary name only as
  `tests/<name>/main.rs`.
- **Regression files.** Two `.proptest-regressions` files and the `hjkl-editor`
  snapshots are found by their test file's path. No slice moves those files.
- **Log targets.** `hjkl::profile` is written out and does not move. Default
  targets follow the module path, so a user's `RUST_LOG` filter on a module can
  stop matching.
- **Comments that name files.** For each file a slice splits, run
  `git grep -nE '\bNAME\.rs\b' -- '*.rs' '*.toml'` and fix what it lists in the
  commit that moves the code. That includes three comments in the oracle corpus
  (`tier1.toml`, `tier2_round2b.toml`, `tier2_round3_b5_counted_visual.toml`),
  which name `normal.rs` and `vim/vim/text_object.rs`; only the comments change.
  [The kitty keyboard plan](./kitty-keyboard.md) names `app/event_loop.rs` and
  `app/keymap.rs`.
- **The config writer.** `persist_option` writes option names into the user's
  file, so an option rename reaches user data.

## Checks

Per slice: `rustfmt` on the touched files, then clippy and nextest for the
touched crates with `--all-features`.

Before a slice lands: the whole command list in `AGENTS.md`, including the
`hjkl_exhaustive` check, the `--no-default-features` build of `hjkl-buffer`,
`cargo machete` and the doc tests.

For cuts in vim behaviour (engine and vim, and the editor): the oracle run
against the pinned neovim, as `AGENTS.md` describes. The corpus is never edited
to pass.

Only CI proves: the Windows and macOS code (`hjkl-fs`, `hjkl-clipboard` and
`hjkl-lsp` can be cross-linted first), the wasm build, the ignored grammar tests
and `nix flake check`.

## Other plans and branches

- **[Kitty keyboard](./kitty-keyboard.md), in progress.** Its phases 1 and 4 to
  6 touch `event_loop.rs`, `app/keymap.rs`, the two keymap crates and the
  engine's `Input`. A phase already being written lands first. Otherwise A7 goes
  before the next phase.
- **[Cursor-move migration](../backlog/cursor-move-migration.md).** It edits
  `editor.rs` and many `hjkl-vim` paths. The moves go first, and the migration
  then works in the smaller files.
- **`origin/clipboard-x11-idle`** is behind `main`. Its work landed, plus a
  later pacing fix that the branch lacks. It blocks nothing and can be deleted.
- **Open pull requests** (dependency and action bumps) touch no file split here.

## Left alone

- `insert_bridges.rs` and `hjkl-layout/src/lib.rs`: one job each.
- `register_builtins`, `build_app_keymap`, `named_color`, the option registry
  and the large enums in `hjkl-vim-types`: tables and whole enums.
- `Options` and `OptionsConfig` stay hand-written ([declined](../declined.md)).
- The width truncators, and `is_safe_relative_path` beside `safe_join`:
  behaviour changes, in [deferred refactors](../backlog/deferred-refactors.md).
- `AGENTS.md` is at the root of a virtual workspace, so no published package
  holds it.

## Decisions made

By the owner, 2026-12-26:

1. **`VimEditorExt`** (about 230 methods) stays one trait and its long bodies
   move out. Splitting it into smaller traits would break every caller.
2. **One chord timeout.** `timeoutlen` is the only key, read by both (I14).
   `chord_timeout_ms` is removed, so an old config stops at startup.
3. **ID newtypes for both** `BufferId` and `WindowId` (I12). `hjkl-lsp` and
   `hjkl-mangler` gain a dependency on `hjkl-buffer`.

Settled, with no decision needed: typed errors use `thiserror`, which the
workspace already uses, also in `hjkl-lang` and `hjkl-lsp`; `autoclose-tag` is
renamed before 1.0; the `_bridge` suffix goes (N6); and
`origin/clipboard-x11-idle` can be deleted.
