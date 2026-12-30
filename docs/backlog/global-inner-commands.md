# `:global`/`:vglobal` run only five inner commands, and `:|` is dropped

2026-12-30

With C9a, `:global`/`:vglobal` are `BarRule::InArgument` (vim's rule), but
hjkl's `:g` only implements `d`, `s`, `j`, `y` and `normal` sub-commands
(`crates/hjkl-ex/src/global.rs`), and it never splits an inner `|`-separated
line, so `:g/x/d | w` does not run `w` after each `d` the way vim does. And
vim's `:|` prints the current line; hjkl's splitter drops empty segments, so
`:w |` just writes.

Implement the rest of vim's `:global` sub-command set (running the rest of the
line through the command parser per match) and decide whether `:|` should become
`:print`.
