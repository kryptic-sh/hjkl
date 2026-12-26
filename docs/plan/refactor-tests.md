# Refactor: test files

**Status: planned, not started (2026-12-23).** Part of
[the refactor](./refactor.md), which holds the rules, checks and silent
breakage.

These slices change no production code. Each is proven by the same list of test
names before and after, and by the same number run.

| Slice | Source                                            | Becomes                                                                                                                                                                                                                                                    |
| ----- | ------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| T1    | tests in `apps/hjkl/src/nvim_api.rs`              | `nvim_api/tests/`: window, buffer, tabpage, lists, vars and options, keys and input, hardening, run loop                                                                                                                                                   |
| T2    | tests in `crates/hjkl-buffer-tui/src/render.rs`   | `render/tests/`: text and styles, folds, signs and gutter, indent guides, wrap, blame, cursor                                                                                                                                                              |
| T3    | `crates/hjkl-vim-tui/tests/vim_fsm.rs`            | `tests/vim_fsm/`: harness, motions, operators, text objects, insert, visual and block, search, marks and jumps, folds, viewport, registers (paste, yank, macros), undo, indent, controller (`after_z`, `apply_op_*`, `enter_op_*`, `set_pending_register`) |
| T4    | `apps/hjkl/src/app/tests/keymap.rs`               | `tests/keymap/`: runtime maps, counts, pending reducers, which-key, normal dispatch, insert, cursor sync, explorer and blame                                                                                                                               |
| T5    | `apps/hjkl/src/app/tests/ex.rs`                   | `tests/ex/`: write and edit, buffers, disk changes (with `:DiffOrig`), swap and recovery, host commands, end of line, substitute, expansion (`%`, `#`), registers, quit, anvil, colorscheme                                                                |
| T6    | `crates/hjkl-engine-tui/tests/editor_behavior.rs` | `tests/editor_behavior/`: harness, mouse, motions, marks and macros, insert, normal, visual, indent and filter                                                                                                                                             |

- **T1** turns `nvim_api.rs` into `nvim_api/mod.rs`. A6 then splits the
  production code.
- **T2** turns `render.rs` into `render/mod.rs`. L7 then splits it.
- **T3 and T6** use `tests/<name>/main.rs`, so the test binary keeps its name.
  Shared helpers (`run_keys`, `editor_with` and the rest) go in `harness.rs`.
- **T4 and T5** keep the helpers in `tests/mod.rs`. `tests/which_key.rs` already
  exists; the which-key tests from `keymap.rs` join it.
- The `test_…` names are renamed later (N7), not here.
