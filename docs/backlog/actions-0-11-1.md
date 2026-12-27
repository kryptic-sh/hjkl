# Move to `kryptic-sh/actions` v0.11.1

2026-12-28

`ci.yml` pins v0.9.0 and `pr-closed.yml` v0.10.0. In v0.11.1
(f47631c2e0f019f28d65c517100402fb1df71e82) `crates-publish` waits out
crates.io's 429 for up to 90 minutes in total, in place of six attempts per
crate, so a release beside another repository's no longer fails. Take it before
the next release.

- Move every pin, and read the action's changelog from v0.9.0 on. Its one
  breaking change is in `docs-lists`, which we do not use.
- Check that the `timeout-minutes` of `publish-crates` (120 now) covers those 90
  minutes on top of a normal publish of every crate, and raise it if not.
- It also documents `!cancelled()` for `ci-verdict` and a group of its own for
  each tag, manual and repeated run: see
  [which CI runs may be cancelled](ci-run-cancelling.md), best done in the same
  change.

Before pushing a release, check that no other kryptic-sh repository is
releasing.
