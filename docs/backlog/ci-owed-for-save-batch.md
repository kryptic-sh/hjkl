# The save, quit and config batch still owes a CI verdict

2026-12-26

`ci.yml` passed clippy and tests on Linux, Windows and macOS at `151f5a37`; that
run ended red only because GitHub cancelled the `aarch64-apple-darwin` release
build. The two code commits after it, `36cbe619` (quitting, panes and recovery)
and `fix(config): save an option without losing comments`, passed their review
and the local gate, but had no finished CI run when the session ended. No macOS
job of `nix.yml` ran that day.

Before a new batch, a tag or a release: see `ci.yml` and `nix.yml` green on
every job of a commit that contains both, re-running jobs GitHub cancelled, and
fix what is red. Eight oracle tests fail locally with neovim 0.13, not in CI
([item](neovim-013-corpus.md)).
