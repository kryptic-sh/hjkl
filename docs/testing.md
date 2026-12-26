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

## Display servers in tests

- `hjkl-clipboard`'s unit tests reach no display of the user's: in test builds
  X11 goes to an `Xvfb` of the test process's own (`x11_test_server`), Wayland
  to a mock, whatever `DISPLAY` and `WAYLAND_DISPLAY` say, and OSC 52 to a sink.
- The terminal is a route to the clipboard too: libtest does not capture a
  direct write to stdout, so an OSC 52 escape sent there sets the user's
  clipboard.
- `hjkl-clipboard`'s integration tests link the library as shipped, so they set
  or remove the display variables themselves and must not write through the OSC
  52 backend.
- `apps/hjkl`'s unit tests get an in-memory clipboard from every `TuiHost`, so a
  new test takes its clipboard from the host and never calls `Clipboard::new`.
  Each window has a host of its own, so unlike the desktop's clipboard this one
  does not carry text from one window to another.
- An integration test of `apps/hjkl` starts the binary through `common::hjkl`
  (`apps/hjkl/tests/common`), and captures or discards its stdout. The oracle
  starts it with `--nvim-api`, which has no clipboard.
- `Xvfb -displayfd` does not find a safe free display: it turns off the lock
  file and takes over the socket of a live display that has no abstract socket
  (a compositor's Xwayland), then removes it on exit. New X clients of that
  display cannot connect afterwards. Pass an explicit display number.
- Pass `-noreset` too. Without it the server resets when its last client leaves,
  and drops a connection that is being made meanwhile. A server on a fixed
  display shared by every test process did this, the likely (unproven) cause of
  a one-off failure in `xvfb_connection_and_atoms`.
- A static is never dropped, so a helper process held in one outlives the run,
  along with every descriptor it inherited (a `gatr job`'s lock among them).
  Spawn helpers through `tie_to_this_thread`, from a thread that lasts as long
  as they are wanted.
- The kernel drops that tie across the exec of a program with file capabilities,
  which `sway` often has, so `wayland_sway` runs a copy. That does not help
  where `sway` on `PATH` is a wrapper script, as on NixOS.
- A SIGKILLed `wayland_sway` leaves its `hjkl-sway-<pid>` directories in the
  temp directory and in cargo's `target/tmp`.
- `cargo test` shares the backend singletons between tests: a test that probes
  for a backend binds the Wayland mock first.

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
