# Dependency advisories, and no `cargo audit` in CI

2026-11-28

- The owner wants every repo to run cargo-deny and cargo-audit in CI; this one
  runs only cargo-deny (`cron.yml`). Add `audit: 'true'` to the `rust-checks`
  step of `ci.yml`'s `linux` job.
- `git2` 0.21 has an unsoundness advisory (RUSTSEC-2026-0706), fixed in 0.22, a
  breaking release. Nothing here calls the affected function (by reading).
- No CI job audits the `xtask` (bonsai) or `fuzz` (engine) lockfiles or builds
  `xtask`.
