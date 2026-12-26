# The save, quit and config batch still owes a CI verdict

2026-12-27

At `7281ff39` `nix.yml` was green on every platform, and `ci.yml` on Linux and
Windows; its macOS job failed because a long typed command was wrapped and cut.
`fix(app): never wrap a typed command or file name` repairs that. It passed its
review and the local gate, with only the eight known oracle failures of neovim
0.13 ([item](neovim-013-corpus.md)).

Before a new batch, a tag or a release: see `ci.yml` and `nix.yml` green on
every job of a commit that contains it, re-running jobs GitHub cancelled.
