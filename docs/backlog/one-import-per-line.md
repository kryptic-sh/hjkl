# One import per line

2026-12-26

Asked by the owner for all our Rust repositories, for less diff churn. rustfmt's
`imports_layout=Vertical` is unstable (rust-lang/rustfmt#3361): stable takes it
on the command line and ignores it in `rustfmt.toml`.

In one push: an alias in a tracked `.cargo/config.toml`
(`fmtv = "fmt --all -- --config imports_layout=Vertical"`), CI's formatter
steps, and the commands in `AGENTS.md`, `CONTRIBUTING.md` and the PR template;
then the reformat as a commit of its own, with its hash in
`.git-blame-ignore-revs`. The fuzz workspace is formatted from its own
directory.

Ready to start: `kryptic-sh/actions` v0.11.0
(`b4fe760810d1fc982e8ca6da192e37d725064587`) gives `rust-checks` the input
`fmt-alias: fmtv`, used with `fmt: 'true'`; only its fmt input changed since the
pin hjkl uses. Sync the organisation rules in `AGENTS.md` with
kryptic-sh/template 1d0aff6 in the same push, and add `.cargo` and
`.git-blame-ignore-revs` to any crate's `exclude` list. Do it while no other
branch is open, before [the refactor](../plan/refactor.md) starts.
