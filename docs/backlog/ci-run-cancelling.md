# Which CI runs may be cancelled

2026-12-27

A newer push should cancel an older run of the same branch or pull request, and
a tag, manual or scheduled run should never be cancelled. Open in `ci.yml` and
`nix.yml`:

- Tag and manual runs share a group per ref and sha. GitHub keeps one waiting
  run per group, so a third one cancels the second. Use `github.run_id` in place
  of `format('{0}-{1}', github.ref, github.sha)`, and correct the comment above.
  `cron.yml` has one group per ref with the same limit.
- With a group per run, two manual runs on one tag can release at once: give
  `github-release` `concurrency: release-${{ github.ref }}`.
- `ci-result` uses `if: always()`, so a cancelled run still waits for a runner
  and holds back the newer one. Use `${{ !cancelled() }}`. No test in the
  repository names the old condition.
- Check that `pr-closed.yml` still repeats the pull request group.

`kryptic-sh/buffr` main is said to have the finished form; it was not read.
