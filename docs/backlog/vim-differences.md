# Differences from vim the owner has not confirmed

2026-08-02

Each is what hjkl does today. Options for each: keep it, or match vim.

- A typed `\b` in a search is a word boundary; vim's is Backspace.
- Control characters paint and measure as one cell (`sanitize_control`), where
  vim shows the two-cell `^A`.
- `softtabstop` defaults to 4, where nvim's is 0 with `smarttab`, so after text
  `<BS>` deletes back to a stop. The corpus does not pin it.
- `%:p` resolves symlinks on Unix, which vim does not (`full_path` in `hjkl-ex`
  `expand.rs`).
- `:make` runs `makeprg` without a shell, so a pipe or redirect in it does not
  work.

Recommendation (not an answer): keep `\b`, the control glyphs, `softtabstop` and
the shell-less `:make`, and match vim for `%:p`. The first four have something
in the code behind them (`*` and `#` build `\b` patterns that pass the same
translator, the width math counts one cell, hjkl has no `smarttab`, so at 0
`<BS>` would delete one space even inside an indent, and the argv form keeps
`:make` arguments out of a shell); the last does not, though its callers need
checking first.
