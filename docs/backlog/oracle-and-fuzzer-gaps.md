# Oracle and fuzzer: open divergences and uncovered behaviour

2026-05-27

Divergences (see [matching neovim](../neovim-parity.md)):

- `difffuzz 2000 424242` reported 36 distinct ones on 2026-10-29. Some are the
  known differences and items here. The 2026-08-28 pass triaged all it had then;
  what has appeared since is untriaged.
- `exfuzz` reported 21 on 2026-08-04, with no later count.

No corpus case for:

- the `!` filter (the driver cannot type its command line), `gc` (needs a
  `'commentstring'`), backtick text objects, `@:`, `:&`, `:r`, `:sort` or
  `:set noignorecase`;
- `=` as an operator beyond `=h`, and `aW` / `iW` under operators other than the
  case ones;
- screen-line motions with tabs and double-width characters (`screen_line_span`
  counts cells, vim virtual columns), with nowrap and sideways scroll, or
  through the `--nvim-api` driver;
- `:s` leaving curswant, which only unit tests cover.
