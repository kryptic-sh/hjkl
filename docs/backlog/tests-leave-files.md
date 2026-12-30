# Tests that depend on, or leave files in, the user's directories

2026-12-27

- App tests that open a file without `disable_swapfiles` write swap and lock
  files into the real `$XDG_CACHE_HOME/hjkl/swap`, and the explorer tests leave
  empty undo locks in the state directory. One developer's swap directory held
  23,311 entries; how many come from tests was not checked. Give the test build
  its own cache and state directory, as the clipboard has its own host. Don't
  clear an existing directory: it can hold real recovery files.
  `render::tests::status_line_returns_once_the_splash_is_gone` opens its temp
  file with `themed_app(Some(path))` and so still leaves a swap, lock and undo
  lock in the real directories.
- `copen_dock_vim_navigate_then_enter_jumps_to_correct_entry` and
  `recovery_restores_undo_tree_after_crash` fail under a long `TMPDIR`. The
  second has also failed on macOS, whose temp paths are long
  ([flaky tests](flaky-tests.md)).
- `a_test_host_keeps_its_clipboard_in_memory_and_to_itself` failed once in a
  full `cargo test` run and passed alone; the likely cause is
  `RPC_NO_CLIPBOARD`, which another test in the process sets. CI uses nextest,
  one process a test.
