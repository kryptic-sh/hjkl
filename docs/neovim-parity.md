# Matching neovim

Read this before changing vim behaviour, the compat oracle
(`crates/hjkl-compat-oracle`) or a fold query: how hjkl is compared with neovim,
and where it differs.

## Comparing

The oracle's corpus runs through one of two drivers: in-process key replay
through the engine, and a `hjkl --nvim-api` subprocess for the cases that need
full dispatch, such as `:` commands. Without `nvim` on `PATH` the in-process
tiers check hjkl against the recorded `expected_*` values.

`examples/difffuzz.rs` is a randomised differential fuzzer: it generates an
ASCII buffer and Normal-mode keys, runs both editors, compares buffer, cursor,
mode and the default register, and shrinks each divergence into a corpus case.
`examples/dfcase.rs` replays one case, and `examples/exfuzz.rs` fuzzes ex
commands. The app and window layer and LSP are not fuzzed.

```sh
cargo build -p hjkl-compat-oracle --release --examples
cargo run -p hjkl-compat-oracle --release --example difffuzz -- 400 777
cargo run -p hjkl-compat-oracle --release --example dfcase -- '<buf>' <row> <col> '<keys>'
```

- Build with `--examples`, not one `--example`: a stale `difffuzz` silently
  reports the previous commit's divergences.
- Compare the sorted divergence lists before and after a change, not the counts:
  the shrinker can list one divergence under another minimal case. On 2026-10-29
  `difffuzz 2000 424242` reported 36 distinct divergences.
- `dfcase` pins `shiftwidth` and `expandtab`, and the nvim driver sets
  `startofline` only when a case pins them. A case copied from `dfcase` output
  needs both, or the cursor after `dd` disagrees.
- `:normal!` stops at a failed motion, so a probe with one `normal!` per case
  reads a failed first motion as "nvim changed nothing".
- A headless nvim parses injections lazily. Before reading `foldclosed`, call
  `vim.treesitter.get_parser(0):parse(true)`, or only the host language's folds
  are reported.
- `dd` on the fuzzer's empty buffer is a harness artifact: the fuzzer's buffer
  has one real empty line, where nvim's emptied or new buffer has no lines and a
  linewise delete there stores nothing. hjkl has one state and matches the
  second; matching the first broke the `register_survives_noop_*` cases.

Not comparable through the oracle: scrolling alone (`zz`, `zl`), the system
clipboard (a headless nvim has no display), `U` (seeding the buffer is itself
undoable in nvim), exit commands, and `gc` (the oracle's nvim has no
`'commentstring'`).

## Where hjkl differs

`s` / `S` are vim-sneak motions by default (`motion_sneak`);
`:set nomotion_sneak` restores vim's. The other known differences are open:
[differences nobody has confirmed](backlog/vim-differences.md), and the rest of
the [backlog](backlog/README.md).

## Folds

Fold ranges are compared with neovim's `vim.treesitter.foldexpr`, enumerated
with `foldclosed` / `foldclosedend` (fold levels merge adjacent siblings). The
bundled queries are hjkl's own, and differ in these ways
([open](backlog/fold-differences.md)):

- hjkl folds nodes nvim does not: C, C++ and PHP `compound_statement`, Java
  `array_initializer`, Ruby `block` and `begin`, JS and TS `statement_block`,
  bare Rust blocks and TOML tables.
- nvim folds nodes hjkl does not, among them C preprocessor conditionals and
  comments, `case` arms, argument lists, and runs of consecutive imports, which
  a one-node-per-capture extractor cannot express.
- Where two folds would abut, vim ends the first one row early; hjkl does not.
- Folds are keyed by start row, so of two folds starting on one row (a host fold
  and an injected one) only the widest survives.

A bundled fold query is keyed by the grammar name the file extension resolves
to, and a query that never runs looks like a language with nothing to fold
(`every_bundled_fold_query_is_reachable_by_extension` guards it). The
`*_fold_ranges_match_neovim` tests in `hjkl-syntax` are `#[ignore]`d, as they
need grammars: `cargo test -p hjkl-syntax --lib -- --ignored`.

Injected folds cost a discovery query over the whole tree on every extraction,
which cannot be memoised because region ranges move with each edit. On a
7,334-line Rust file (release, 2026-08-03) extraction took 9.0 ms for the host
alone, 19.7 ms with injections and no cache, and 10.0 ms with
`InjectedFoldCache` warm. If it shows in a keystroke profile, skip regions of
the host's own language or add a setting to turn injected folds off.
