# One seam for every command

**Status: done (2026-12-31): C1–C5, C6a–C6c, C7, C8 and C9 done; ready to
retire.** Asked by the owner after a review found bugs that had one cause: each
place that runs a command does its own checks before it and its own cleanup
after it, and some forget a step.

## Where it stands

Read on 2026-12-26; line-by-line facts go stale, so check before each slice.

- **Many ways in.** The `:` line, `-c`, `-s`, key actions, mappings, macros,
  mouse, menu, pickers, the explorer, timers, `:cdo`, `--headless`, `--embed`
  and `--nvim-api` each call a different function next.
- **Many tables.** `App::dispatch_ex` tries `:map` verbs, `set` tokens, a string
  match (`wall`, `qall`, `wqall`, `debug`), a `write` arm, the host registry and
  the `hjkl-ex` registry in turn. `syntax`, `lopen`, `lnext`, `lfirst`, `llast`,
  `write`, `wall`, `qall` and `wqall` are in more than one of them, so which one
  runs depends on the order.
- **Three handlers for the result.** `handle_ex_effect`, `headless::run` and
  `embed::dispatch` each match on `ExEffect` and differ: the last two have no
  readonly, changed-on-disk or unsaved-changes check, and answer `:put` with a
  success that did nothing.
- **Four cleanups after an edit.** `sync_after_engine_mutation`,
  `dispatch_fallthrough_key`, the insert copies in `handle_keypress` and
  `sync_after_direct_content_mutation` do different subsets of: syntax, LSP,
  span shifts, folds, sibling windows, the diff pair, engine errors, redraw. An
  ex command runs none of them until the next key.

## The seam

`App::run(command, origin) -> Outcome` is the only way to run anything.

- **`Command`** is an ex line or a key action with its count. Both end in one
  table entry.
- **`Origin`** says who asked: typed, script, mapping, macro, internal, RPC. It
  alone decides history and `@:`, whether a command's own prompt can be shown
  (`can_prompt`: typed, mapping, macro), whether a key-driven prompt opens
  (`drives_key_prompts`: everything except script and internal), and the policy.
- **One table.** An entry has the name, abbreviation, argument kind, range and
  bar rules, whether `%` expands in its argument, and what the command _needs_:
  a shell, file access, a modifiable buffer, an editor window. The lookup is one
  function, also used by completion.
- **`run` has five steps, each one function:** resolve, check what the entry
  needs, execute, settle, report. A handler does only its own work.
- **Settle** is the one cleanup after an edit. It asks each buffer what changed
  since it last settled, so it can run after anything, twice without harm, and
  cannot be skipped by a handler that forgot to say it edited.
- **`Outcome`** carries the messages, the error and whether to exit. Callers
  that run several commands stop on it, and RPC returns it.
- **What bypasses it does not compile.** The functions a handler needs (save,
  quit, close, spawn, open) are private to the seam's module or take a token
  only `run` can make.

`--headless` and `--embed` become an `App` without a terminal, as `--nvim-api`
is now, and lose their own copies.

## Slices

Each is one coder and reviewer round, lands green, and leaves no second way
beside the one it introduces.

- **C1. Settle.** One function replaces the four cleanups and the partial copies
  in `Substituted`, `finish_confirm_substitute`, `do_put_register`, the LSP edit
  and format paths and `nvim_set_current_line`. It runs after ex commands too.
  Done 2026-12-30.
- **C2. Outcome.** `dispatch_ex` returns it. `-c`, `:cdo`, mapping and macro
  replay and `nvim_exec2` stop on exit; `nvim_command` reports an error. Done
  2026-12-30.
- **C3. Origin.** Only typed commands enter history and `@:`. Internal callers
  (pickers, explorer, menu, `gt`) stop building command lines and call the
  action. Done 2026-12-30; the prompt policy (whether an origin may show one)
  stays for C6.
- **C4. One table.** The arms and both registries become one; host commands get
  a range; duplicates go. Decide per name what the location-list commands mean,
  as vim has them. Split in three:
  - **C4a.** The table and lookup, the app-side string arms, duplicates unique.
    Done 2026-12-30.
  - **C4b.** Host commands onto the table with a range; the `:l*` location-list
    fix. Decided 2026-12-30: `:lopen`/`:lnext`/`:lprev`/`:lfirst`/`:llast` are
    vim's location-list commands, and the diagnostics picker moves to a
    hjkl-only `:LspDiagnostics` (app-table only until C7). Done 2026-12-30;
    `:%x` on a clean buffer quits without writing, as `:x` does.
  - **C4c.** Completion reads the table (including `:debug`'s `on`/`off`
    choices, which have no field yet). Done 2026-12-30.
- **C5. Needs.** Shell, file, modifiable, special-buffer and unsaved-changes
  checks move from the handlers into the table. A test walks the table and fails
  on a command that spawns or opens a file without declaring it. Split in three:
  - **C5a.** `Needs` on the table and one dispatch gate for the app table (app
    and host entries). Done 2026-12-30.
  - **C5b.** Needs metadata on the `hjkl-ex` builtins, checked before
    fallthrough and inside `hjkl-ex::try_dispatch`; drop the duplicated shell
    guards; close the modifiable bypasses (`restore`, `apply_substitute`, the
    LSP edit and format paths) and gate `submit_external_format` on the shell
    policy. Done 2026-12-30: the gate lives in `hjkl_ex::try_dispatch` (not a
    second app check before fallthrough); `undo`/`redo` refuse too, as vim does.
  - **C5c.** The behavioural table-walk test (a command that spawns or opens a
    file without declaring it fails), beyond the declarative per-entry table.
    Done 2026-12-30: drives every app-table entry and the `hjkl-ex` shell
    builtins with stub `PATH` tools (Unix) and a confined-policy buffer-name
    check (all OSes); covers `shell` and `file` needs only — see
    `app/tests/ex/needs_walk.rs` for the limits, and the Windows spawn-walk skip
    in `docs/backlog/needs-walk-gaps.md`.
- **C6. Actions.** Key actions, mouse, menu, pickers and timers go through
  `run`; the repeated count, visual-exit and external-format blocks go with it.
  Split in three:
  - **C6a.** `App::run`/`run_action` and `Origin::Mapping` (mapping replay
    supplies it; typed keymap actions stay `Internal`), the shared count,
    visual-exit and external-format helpers, the formatter's `modifiable`
    refusal, and the chord-timeout repaint. Done 2026-12-30.
  - **C6b.** Mouse, menu, picker, explorer and timer paths through `run`; the
    remaining duplicated guards for those callers (`open_grep_picker`,
    `qf_run_grep`/`qf_run_make`, `git_hunks`) drop once they do; tmux hand-off
    stays ungated (not an editor shell-out). Split in three:
    - **C6b1.** `Command::Picker` and `run_picker_action`; `picker_accept` and
      the picker Select key settle through `run`; the explorer click goes
      through `run_action(ExplorerActivate)`. Done 2026-12-30.
    - **C6b2.** Menu actions through `run` (the trailing `self.settle()` goes);
      decide whether actions get a needs check so the shell/file guards in
      `open_grep_picker` and `git_hunks` can drop, or keep them and say so. Done
      2026-12-30: `Command::Menu` and `run_menu_action`, `action_needs` /
      `menu_needs` reuse the table's `Needs`, and the menu-path guards dropped;
      see `docs/backlog/action-needs-coverage.md` for what is still unwalked.
    - **C6b3.** The remaining mouse action arms (tab close, middle-click tab and
      buffer, border double-click, Ctrl+click goto-def) and the `:make` test
      rewrite so the `quickfix.rs` shell guards can drop. Timers dispatch
      nothing new today except the chord timeout (already through `run`); hover,
      format and fs-watch results stay direct. Done 2026-12-30:
      `OnlyFocusedWindow`'s E11 refusal moved to `action_needs` too, and the
      scroll/drag/gutter/dock/buffer-line mouse arms stay direct (no seam entry
      exists for them).
  - **C6c.** Prompt policy: `Origin` decides whether a prompt can be shown,
    mouse gated during prompts, `:cdo` reports on a prompt. Decided by the owner
    2026-12-30: a command that needs a prompt its origin cannot show (`Script`,
    `Internal`, `Rpc`, each at the time of the decision; `Mapping` prompts since
    C8a and `Macro` since C8c1, and `Rpc` keys drive key-driven prompts since
    C8c2) reports an error and leaves the buffer unchanged;
    `pending_disk_change` in a non-interactive session stays pending with a
    warning. Done 2026-12-30: `Origin::can_prompt`, the substitute-confirm
    refusal, the mouse gate, and the non-interactive disk-change warning (with
    the sibling `W:` disk warnings unified on Warn).
- **C7. Headless and embed on `App`.** Split in two:
  - **C7a.** `--headless` on a non-interactive script `App`:
    `App::new_script`/`AppSession`, `new_non_interactive_no_swap`, bank sharing
    across files (`app/banks.rs`), the shared viewport seed (`non_tty.rs`),
    `dispatch_ex_from(..., Origin::Script)` + `Outcome` in `headless::run`,
    headless's own editor/writer/`ExEffect` match removed. Done 2026-12-30;
    headless reads and writes no swap, cursor or undo state, and saves/quits now
    enforce E45/E13/E37. Non-interactive `:set mouse` and `explorer.open` tokens
    are no-ops for `--nvim-api` too.
  - **C7b.** `--embed` on the same non-interactive `App` (its own `ExEffect`
    matcher and writer go); share `non_tty` with `--nvim-api`'s
    `build_app`/teardown where it stays a move. Done 2026-12-30: `hjkl_command`
    runs through `dispatch_ex_from(..., Origin::Rpc)`; a failed open now reports
    an error in all three non-interactive modes; embed's stored-name rule
    matches `--nvim-api`; `save::write_editor_to_file` and
    `set_tokens::NonTuiSetHost` are gone; a script-mode save no longer creates
    the XDG swap directory.
- **C8. Keys.** A mapping with `:` in it, `nvim_input` and `nvim_feedkeys` take
  the same route as typed keys, prompts included. Split in three:
  - **C8a.** One key route, `feed_key(key, Origin)` in `app/key_route.rs`: every
    origin answers an open prompt, only `Typed` enters the UI/overlay paths and
    recorder hooks. Mapping replay (`:map` and `:noremap`) feeds its keys as
    `Origin::Mapping`; the command prompt keeps the origin that opened it and
    hands it to `dispatch_ex_from`; `Mapping` can prompt. Built-in and user
    bindings are separate tries in `hjkl-keymap` (`add_user_chord`,
    `feed_builtin`, additive) so `:noremap` suppresses user mappings only. Done
    2026-12-31.
  - **C8b.** `nvim_input`, `nvim_feedkeys` and `hjkl_input` feed the same route
    as `Origin::Rpc` (which cannot show a command's own prompt, but drives
    key-driven prompts like typed keys): `App::feed_rpc_keys` decodes vim
    notation, normalises a raw CR/LF to Enter, falls through to the editor on
    unbound keys and stops on exit. Done 2026-12-31; `:w\r` and `:w\n` run,
    mappings expand, a direct prompt-needing command is refused while a
    mapping's rhs may prompt (see `docs/backlog/mapping-replay-edges.md`).
  - **C8c.** Macro replay takes the route with its own origin and answers
    prompts; filter/search prompt policy; cmdline-window commit origin. Split in
    two:
    - **C8c1.** `Origin::Macro` (`records_history` false, `can_prompt` true);
      `run_macro_replay` feeds each key through `feed_key` and falls through to
      `dispatch_fallthrough_key`; a typed confirm answer (`y` at `:s///c`) is
      recorded too. Done 2026-12-31.
    - **C8c2.** `Origin::drives_key_prompts` for the key-driven prompts; a
      filter or search prompt opened by an origin that cannot drive one
      (`Script`, `Internal`) reports the refusal and changes nothing;
      `key_prompt_origin` reads the feed origin inside `feed_key` (typed key
      actions run as `Internal`) and the action origin outside it; a timed-out
      chord keeps the origin of the keys that left it pending
      (`keymap_chord_origin`); the command-line window stores the origin that
      opened it (`<C-f>` keeps the command prompt's origin) and commits its line
      as that origin. Done 2026-12-31.
- **C9. Parsing.** `|` splits commands as vim does, and `%` expands only where
  the table says so. Split in two:
  - **C9a.** `|` splitting: `hjkl_ex::BarRule` (`Splits`, `InArgument`,
    `AfterDelimitedArg`), `bar_rule` and `split_commands` (additive public API),
    the app re-exports `BarRule`, `run_ex` loops the segments in one `Outcome`
    envelope and stops on an error or exit. Done 2026-12-30; headless and embed
    gain splitting with C7. `:make`/`:lmake` split per neovim 0.13 — see
    `docs/backlog/make-bar-rule-0125.md`.
  - **C9b.** Expansion behind per-command rules (`ExpandRule::None` for `set`,
    the map verbs and `b#`; `Args` on file/shell entries; `hjkl-ex` metadata),
    and the `:set background=` token parse. Done 2026-12-30; ragged edges in
    `docs/backlog/expand-rule-edges.md`.

## Order and overlap

After the test files (done 2026-12-29), before [the editor](./refactor-app.md):
moving code that this plan deletes would be wasted. It takes over AC8, AC11,
AC19, I4h and I5 there, and the command part of AC1f. A2, AC3 to AC5, AC16 and
AC18 are planned again on what is left. Loss of unsaved text found meanwhile is
fixed at once, not kept for a slice.

## Known bugs it settles

Read from the code unless marked; each gets a test in the slice named.

- `:w | q` writes a file named `| q` and renames the buffer (run; C9).
- `:set errorformat=%f:%l:%m` and `:nnoremap x 5%` get the file name for `%`
  (C9).
- `:b#` expands `#` to the alternate path before the `b#` arm runs, and
  `:set background=` parses the whole rest of the line as the value, so
  `:set background=light nu` errors (C9). Both pre-exist the command table and
  are pinned in `app/tests/ex/command_table.rs`.
- `nnoremap <leader>w :w<CR>` types `w` in Normal mode (C8a).
- After `:lgrep`, `:lnext` moves through diagnostics and `:lprev` through the
  location list (C4).
- `@:` after `gt` or an explorer open repeats that, not the last typed command
  (C3).
- `nvim_command` answers success when the command failed, and `nvim_exec2` runs
  the lines after `q` (C2).
- `:s///c` and an LSP format do not tell the language server; the format and
  `:put` make no undo step (C1).
- A click during `:s///c` can apply it to another buffer; `:cdo s/a/b/c` keeps
  only the last prompt; over RPC nothing can answer it (C6).
- A chord that times out does not redraw (C6).
