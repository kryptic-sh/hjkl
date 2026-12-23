# Testing traps

Read this before trusting a local run, a benchmark or a fuzz replay.

## Local and CI

- Local checks cover one OS, so platform-gated code passes locally and fails in
  CI. macOS rejects some file names Linux accepts, and symlinks need privileges
  on Windows: gate a test on the capability (probe and skip), not on
  `cfg(unix)`, which includes macOS.
- On Windows, Git Bash is not the user's environment: it puts `sh`, `awk` and
  `cat` on `PATH` and sets `HOME`. Check a shell-out, `~` or tool lookup from
  PowerShell.
- `gh run list --commit <sha>` returns nothing for a short SHA, which reads as
  "no run yet". Pass the full one.
- `typing_subms::small_edit_parse_and_walk_under_some_budget` is a wall-clock
  assert that fails on a loaded machine, so CI's grammar-test step excludes it
  by name. A real performance gate belongs in the bench job against a baseline.
- On one Windows machine (rustfmt 1.10.0, `newline_style = "Auto"`) the app's
  formatter run got CRLF back for an LF file, while Windows CI got LF. The cause
  is unknown; hjkl installs formatter output as it arrives.

## Platform lint coverage

A Linux lint does not cover platform-gated code. `hjkl-fs`, `hjkl-clipboard` and
`hjkl-lsp` can be cross-linted for macOS and Windows; crates that pull in
tree-sitter, mimalloc or aws-lc-sys need CI's runners.

## Assertions

- A `content()` helper that appends a missing final newline hides a buffer that
  lost its terminator. An assertion about termination reads the rope, as
  `block_paste_past_eof_preserves_the_trailing_newline` does.
- Rope math has three units, char, byte and grapheme. Keep them apart, and read
  an `Edit`'s semantics before applying its inverse through `apply_edit`.
- A workspace grep cannot prove a published item unused: `sqeel` reads
  `Editor::styled_spans`, which nothing here reads. Grep the sibling checkouts.

## Performance

- A performance change needs measured before and after figures.
- Criterion's `iter_batched` hands the routine its input by value and times the
  drop, so a bench over an `UndoTree` measures the teardown. Use
  `iter_batched_ref`. `single_deep_jump` keeps the old shape so its history
  stays comparable; `single_deep_jump_no_drop` measures the jump.
- Name the cost before optimising it. In a cold undo jump the arena scan was
  blamed first and mattered least; a whole-document comparison on each history
  step dwarfed it.

## Fuzzing

- `cargo fuzz run <target> <dir>` does not replay a directory: it seeds a new
  campaign from it. Pass a single file, or add `-- -runs=0`.
- A crash artifact replayed against the wrong commit proves nothing. Pick the
  commit before the fix, not before the commit that mentions it, and check that
  `arbitrary`'s version has not changed, or the same bytes decode to another
  input.
