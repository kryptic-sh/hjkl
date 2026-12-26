# Contributing to hjkl

`hjkl` is a Cargo workspace (monorepo) of the `hjkl-*` crates under `crates/`
plus the `hjkl` app under `apps/`. Everything lives in this one repository — the
crates are no longer separate repos, though each still publishes independently
to crates.io.

Most crates are pre-1.0 and their public APIs are still in motion — please open
an issue before starting any non-trivial PR so the design can be sanity-checked
early.

Not every crate here has a caller inside the workspace. `hjkl-css` in particular
is published for external consumers and nothing in this repository depends on
it; "grep finds no call site" is not grounds for deleting a published crate. Ask
first.

## Development setup

```bash
git clone git@github.com:kryptic-sh/hjkl.git
cd hjkl
rustup toolchain install stable   # rust-toolchain.toml selects this channel
cargo test --workspace
```

To work on a single crate, scope the commands with `-p`:

```bash
cargo test -p hjkl-clipboard
cargo clippy -p hjkl-clipboard --all-targets -- -D warnings
```

`cargo nextest run` is the canonical test runner in CI (`.config/nextest.toml`
serializes the few tests that touch process-global state); plain `cargo test`
also works.

Dev builds keep line tables for our crates only; to see our crates' variables in
a debugger, build with `CARGO_PROFILE_DEV_DEBUG=full`.

## Pull requests

- Branch from `main`. One logical change per PR.
- Commits use [Conventional Commits](https://www.conventionalcommits.org/):
  `feat`, `fix`, `docs`, `refactor`, `test`, `chore`, `perf`, `ci`, `build`.
  Scope optional (e.g. `fix(hjkl-buffer): …`).
- Run before pushing:
  - `cargo fmt --all --check`
  - `cargo clippy --all-targets --all-features -- -D warnings`
  - `cargo test --workspace`
  - `prettier --write` on any Markdown you touch.
- New public API needs rustdoc and, where applicable, a `///` example.
  `#![deny(missing_docs)]` is enforced on `hjkl-engine`.

## MSRV policy

`rust-version` in each `Cargo.toml` tracks current stable Rust. It is a floor,
not a ceiling — bumps land freely when new features are useful, and each bump is
logged in the affected crate's `CHANGELOG.md`.

## Releases

Per-crate patch bumps follow the BCTP flow (Bump → Commit → Tag → Push). Crates
share the workspace version; lockstep bumps are preferred when a change touches
shared types.

Every crate's `CHANGELOG.md` is rolled at a release, as the root one is. Before
tagging a release that changes `hjkl-clipboard`, run its
[manual checks](docs/clipboard.md#manual-verification) and record the results in
the release notes.

To **yank** a broken release:

```bash
cargo yank --version X.Y.Z --package hjkl-<name>
```

Yank ≠ delete: consumers pinned to `=X.Y.Z` still resolve. Document the reason
in that crate's `CHANGELOG.md` under a `### Yanked` heading.

## Pre-1.0 stability

Pre-1.0, breaking changes may land on minor bumps per Cargo's SemVer rules for
`0.x`. Consumers can pin tighter if needed.

The growing `hjkl-vim-types` enums, `PendingState`, `VimState` and `SearchBank`
are `#[non_exhaustive]`. Still breaking, so needing a minor bump: a new field on
an existing struct-like variant (`LastChange::OpMotion`, ...), and any change to
`InsertSession`, `LastVisual` or `EngineCmd`.

## Code of Conduct

This project follows the
[Contributor Covenant](https://www.contributor-covenant.org/version/2/1/code_of_conduct/).

## Security

Do **not** file public issues for vulnerabilities. See the org-wide
[SECURITY policy](https://github.com/kryptic-sh/.github/blob/main/.github/SECURITY.md),
or email `mxaddict@kryptic.sh` directly.
