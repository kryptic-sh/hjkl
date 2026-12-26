# A few keys still break a prompt's line and lose the rest

2026-12-27

A single-line `TextFieldEditor` (`hjkl-form`) returns only its first line from
`text()`, and these normal-mode or insert keys still put a line break in it, so
the `:` or `/` prompt runs or shows a part. Seen with a probe:

- `o` (and `<C-o>o`), then typing: the typed text is dropped.
- `O`, then typing: the original text is dropped.
- `p` / `P` of a linewise yank: the pasted line is dropped.
- `gqq` / `gww` on text past `textwidth`: all but the first wrapped line is
  dropped.
- `r<CR>` at column 0: `text()` is empty.
- `<C-r>"` after `yy` adds a newline; what it drops mid-line was not probed.

Fix it at one place, after each input, rather than key by key. Vim's command
line shows a pasted line break as `^M` and has no `o`; decide what each key does
in a one-line field. Typed text no longer wraps (`Settings::auto_wrap`).
