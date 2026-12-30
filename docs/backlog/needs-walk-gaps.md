# The needs walk has gaps

2026-12-30

`apps/hjkl/src/app/tests/ex/needs_walk.rs` drives every app-table entry and the
`hjkl-ex` shell builtins to catch a spawn or file read without a declared need.
What it does not cover:

- The spawn walk is Unix-only (PATH stubs of `sh`, `rg`, `grep`, `findstr`,
  `git`, `cargo`, `make`). Windows runs only the classification and `file`
  walks; a Windows spawn path (`%COMSPEC%` by absolute path) is untested there.
- Only bare-name spawns are caught: an absolute-path spawn would run for real
  and leave no marker (none walked today spawns by absolute path).
- `:Anvil` is refusal-only (an allowed install writes the XDG store and spawns
  on the job pool thread), so its spawn path is not observed.
- The external formatter, the tmux hand-off, and the picker/explorer/menu action
  paths are not walked: `action_needs`/`menu_needs` declare nothing for them
  (they fall through to `Needs::NONE`; the formatter is not an `AppAction`) —
  see [action and menu needs](action-needs-coverage.md).
- The walk covers `shell` and `file` needs only; `modifiable`, `unsaved`,
  `special` and `window` are pinned declaratively in `tests/ex/command_table.rs`
  and partly by dispatch tests in `tests/ex/needs.rs`.
- A refusal from the dispatch gate and a handler's own refusal print the same
  message, so the `file` walk cannot tell which produced it; a silent
  `slot_read_path` consumer that treats refusal as "no file" is not detected.
- The spawn walk relies on per-test process isolation (`cargo nextest`) or
  `--test-threads=1`, because `PATH` and the cwd are process-global.
