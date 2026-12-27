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
  `github-release` a `concurrency` with the group `release-${{ github.ref }}`
  and `queue: max`, so that none waiting is dropped.
- `ci-result` uses `if: always()`, so a cancelled run still waits for a runner
  and holds back the newer one. Use `${{ !cancelled() }}`. No test in the
  repository names the old condition.
- A re-run keeps its event and ref, so the next push to `main` cancels it: add
  `github.run_attempt == 1` to the branch-push condition of both `group` and
  `cancel-in-progress`, as `kryptic-sh/hrdr` does since 26c7646.
- Check that `pr-closed.yml` still repeats the pull request group.

The `ci.yml` on `kryptic-sh/buffr`'s main has all of this and keeps the pull
request group, so copy from there. Its `nix.yml` and `pr-closed.yml` were not
read.
