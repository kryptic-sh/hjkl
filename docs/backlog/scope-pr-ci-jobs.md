# Run only the CI jobs a pull request needs

2026-11-28

Asked by the owner. `ci.yml` and `nix.yml` run in full on every pull request; no
workflow filters by path. A first job can list the changed files against the
base and map them to jobs, which the others read in `if:`; changes to
`.github/`, the lockfile or the toolchain select everything, and a changed crate
selects its reverse dependencies. A path-filter action would be a new dependency
(the owner's call). Pushes to the default branch, tags and schedules still run
everything. A skipped job says why, and required checks and release `needs` must
accept "skipped".
