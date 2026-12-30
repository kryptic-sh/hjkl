# Ragged edges in the command expand rules

2026-12-30

The command table put `%`/`#` expansion behind per-command `ExpandRule`s. Small
divergences left:

- `:vimgrep a%b` expands `%` because the alias canonicalises to `grep` (which is
  `Args`), while neovim leaves it literal (the canonical-name table cannot tell
  aliases apart).
- `:b a%b` expands `%` inside the word; neovim expands only a bare `%`/`#` token
  for buffer names, so a buffer whose name holds a literal `%` needs `\%` in
  hjkl.
- `:e#` with no alternate opens a buffer named `#`; neovim raises
  `E194: No alternate file name to substitute for '#'`.
- `wq`/`wq!`/`x`/`x!` are `ExpandRule::None` because hjkl's handlers ignore
  their file argument (`:wq file`/`:x file` are in
  [save gaps](save-command-gaps.md)); neovim expands `%` in that argument.
- `\\%` (an even run of backslashes before `%`) may differ from vim's escape
  rule in `expand_args`.

Fix each against an nvim probe when the area is next touched; tests belong with
`apps/hjkl/src/app/tests/ex/expansion.rs` and `crates/hjkl-ex/src/rules.rs`.
