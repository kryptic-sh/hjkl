# Start `docs/known-issues.md`

2026-12-27

The shared rules now give faults we cannot fix ourselves a file of their own.
Three we record elsewhere fit; none was moved yet:

- `Xvfb -displayfd` can take over a live display's socket and remove it on exit
  ([testing](../testing.md)).
- Stable rustfmt ignores `imports_layout` in `rustfmt.toml`
  ([`.cargo/config.toml`](../../.cargo/config.toml), `rust-lang/rustfmt#3361`).
  Another repository may hold the entry.
- ConPTY cursor reads return 0,0, so the PTY suite cannot run on Windows
  ([item](real-machine-checks.md)); the cause was not verified.

Write the sections, leave a link where each is now, and link the file from
`docs/README.md` and this project's part of `AGENTS.md`.
