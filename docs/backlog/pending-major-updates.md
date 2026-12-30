# Dependency majors waiting for a decision

2026-12-30

The v0.50.0 cut updated every compatible dependency and skipped these new majors
(`cargo update --dry-run --verbose` at the cut):

- `git2` 0.22.0 (Dependabot branch/PR open)
- `notify` 9.0.1 (Dependabot PR open)
- `windows-sys` 0.101.0 (Dependabot PR open)
- `mimalloc` / `libmimalloc-sys` 3.7.3
- `vt1k` 0.2.2

A major is its own change, not part of a cut: review each PR's changelog and
migrate one at a time, starting with whichever surfaces faults early (CI).
`generic-array` stayed at 0.14.9 (no compatible bump).
