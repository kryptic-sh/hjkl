# Commands, keys and prompts: one seam

Done 2026-12-31; this is what the code does today, and the slice history is in
`git log`.

## Running a command

`App::run(command, origin) -> Outcome` (`apps/hjkl/src/app/run.rs`) is the one
way to run anything, but for the mappings that `nvim_set_keymap` and
`nvim_del_keymap` set: `App::run_map_line` runs their line as one command, since
a `|` from the client is a key.

- **`Command`** is an ex line (`Command::Ex`), a key action with its count, a
  picker action or a menu action. All resolve to one table entry.
- **One table.** `apps/hjkl/src/app/command_table/` holds every app and host
  entry (`CommandSpec`): name, aliases, `min_prefix`, argument kind,
  `RangeRule`, `hjkl_ex::BarRule`, `hjkl_ex::ExpandRule`, `Needs` (shell, file,
  modifiable, special buffer, unsaved changes, window) and the handler.
  `lookup`/`resolve` serve dispatch, completion and the `|`/`%` rules; the
  `hjkl-ex` registry holds the vim builtins and declares `hjkl_ex::Needs` the
  same way. `Needs` is unconditional (`command_table/mod.rs`, `Needs`): a need
  that applies on only one branch of a toggle stays a guard in the handler.
  `:GitBlame` is the case — its unreadable-name check fires only when blame is
  turned on, so the entry is `Needs::NONE` and the check lives in
  `toggle_blame_column` (`git_hunks.rs`; the entry is in
  `command_table/host.rs`).
- **`run` has five steps, each one function:** resolve, check what the entry
  needs, execute, settle, report. A handler does only its own work.
- **Settle** (`apps/hjkl/src/app/settle.rs`) is the one cleanup after an edit:
  it compares each buffer's `dirty_gen`, so it can run after anything, twice
  without harm, and cannot be skipped by a handler.
- **`Outcome`** (`apps/hjkl/src/app/outcome.rs`) carries messages, error and
  exit; callers that run several commands (`-c`, `:cdo`, `:cfdo`, `nvim_exec2`,
  mapping/macro replay, `@:`, `|` segments) stop on error or exit.
- **Parsing:** `hjkl_ex::split_commands` splits on unescaped `|` with a
  per-command `BarRule` (`Splits`, `InArgument`, `AfterDelimitedArg`); `%`, `#`
  and `<cword>` expand only for `ExpandRule::Args` commands, and never in the
  range or the command word. A glued argument that expansion changes (`:w%`)
  keeps a space after the word. Whether `:read` runs a shell command or reads a
  file follows from the typed argument: `hjkl_ex::expand_command_args` returns a
  file name that starts with `!` as `./!…`.
- **Prompt:** Tab expands those tokens only where dispatch would, and completion
  is for the command the caret is in, after any `|` that splits. A file, buffer
  or colorscheme name that holds `|` or a line break is not completed, and Tab
  leaves a token that expands to one as typed.

## Origin

`Origin` (`apps/hjkl/src/app/origin.rs`) says who asked: `Typed`, `Script`
(`-c`, `+cmd`, `:cdo` inner), `Internal` (key actions, menu, picker, explorer,
`@:`), `Mapping`, `Macro`, `Rpc`.

- `records_history()` — only `Typed` enters ex history, `@:`, the `":` register
  and the `:` search history.
- `can_prompt()` — `Typed | Mapping | Macro`: whether a _command's own_ prompt
  (`:s///c`, `:cdo s///c`) may be shown. `Script`, `Internal` and `Rpc` get the
  refusal (`:s///c needs a prompt, which this caller cannot show`) and the
  buffer is left unchanged; non-interactive `pending_disk_change` stays pending
  with a warning.
- `drives_key_prompts()` — `Typed | Mapping | Macro | Rpc`: whether a
  _key-driven_ prompt (the command line, `/`/`?`, the `!` filter) may open,
  because that origin's keys can answer it. `Script` and `Internal` get
  `! needs a prompt…` / `search needs a prompt…` and nothing changes.
- `key_prompt_origin(action_origin)` — inside a key feed (`in_key_feed`) the
  feed origin decides (a typed key's keymap action runs as `Internal`); outside
  a feed the action's own origin does. A chord resolved after its timeout
  (`keymap_chord_origin`) and the command-line window (`CmdLineWindow.origin`,
  including the `<C-f>` switch, which keeps the command prompt's origin) keep
  the origin that opened them.

## Keys

`App::feed_key(key, origin)` (`apps/hjkl/src/app/key_route.rs`) is the one key
route. Typed keys (`handle_keypress`), mapping replay (`:map`/`:noremap`), macro
replay (`@a`/`@@`, as `Origin::Macro`) and RPC input (`nvim_input`,
`nvim_feedkeys`, `hjkl_input`, as `Origin::Rpc`) all go through it.

- Every origin answers an open prompt (command, search, filter, `:s///c`
  confirm, recovery, disk change, explorer git-discard). Only `Typed` enters the
  UI/overlay paths, Insert completion, count-prefix buffering, which-key
  navigation and the macro recorder hooks.
- Unconsumed keys return `KeyOutcome::FallThrough` and the caller calls
  `dispatch_fallthrough_key`, which routes Insert mode to `dispatch_insert_key`
  and everything else to `hjkl_vim_tui::handle_key`, then settles the deferred
  work.
- The command prompt stores the origin of the key that opened it and runs the
  line with `dispatch_ex_from(text, origin)`; Esc, an empty Backspace, `<C-f>`,
  Ctrl-C and Enter all reset it.
- `nvim_feedkeys`'s `mode` and `escape_ks` are ignored (v1): keys expand
  mappings like typed keys, and a raw CR/LF becomes Enter.
- `hjkl-keymap::Keymap` keeps built-in and user bindings in separate tries:
  `add_user_chord` registers a user mapping that resolves ahead of a built-in,
  and `feed_builtin` lets a non-recursive (`:noremap`) replay resolve only
  built-ins.

## Prompt policy

A command that needs a prompt its origin cannot show reports an error and leaves
the buffer unchanged. Mouse input is gated while a prompt is open. Over RPC a
command run directly as `Origin::Rpc` that needs its own prompt (`:s///c`) is
refused; a mapping's right-hand side or a macro replay runs as
`Origin::Mapping`/`Origin::Macro` and may show and answer it. See
[the RPC modes](./embed-rpc.md) for the RPC side.

## Known edges

- [mapping replay edges](../backlog/mapping-replay-edges.md)
- [counts in macros and mapping rhs](../backlog/macro-count-prefixes.md)
- [a recording keeps only `@` from `@a`](../backlog/macro-recording-drops-register.md)
- [needs over-refusals](../backlog/needs-over-refusals.md) and
  [needs walk gaps](../backlog/needs-walk-gaps.md)
- [action and menu needs coverage](../backlog/action-needs-coverage.md)
- [the app search prompt offsets/`wrapscan`](../backlog/search-prompt-offsets.md)
  and [`+/pat`](../backlog/plus-search-pattern.md)
