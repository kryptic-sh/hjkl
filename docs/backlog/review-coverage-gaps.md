# Code no review or audit has read closely

2026-08-02

From the 2026-08-28 reviews:

- `apps/hjkl`: `embed.rs`, `headless.rs`, parts of `render.rs` and
  `ex_dispatch.rs`.
- `hjkl-vim`: the `tests/` directories; `visual_ops`, `insert_*`, `dot_repeat`,
  `pending`, `comment` only grepped.
- `hjkl-engine`: `viewport_math`, `keymap_motion`, `discipline`, `registers`,
  `abbrev`, `policy`, `options_registry`.
- Most `:` command handlers in `hjkl-ex` `builtins.rs`; `hjkl-app` `git.rs`;
  anvil's store, registry and manifest; `hjkl-css` ast and error; most `tests/`
  directories.
- Security: clipboard backends, OSC 52 and kitty escape parsing, the msgpack
  encoder, wasm policy, integer casts in RPC `param_*`.
- Windows and macOS code was never compiled during a review.
- `hjkl-lang`'s registry internals, and the small TUI crates, which were checked
  only for `unsafe` and process spawns.
