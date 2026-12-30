# Dependency majors waiting for a decision

2026-12-31

The v0.50.1 cut found every compatible dependency already up to date
(`cargo update --dry-run --verbose`: 0 packages) and skipped these new majors:

- `git2` 0.22.0 (Dependabot branch/PR open)
- `notify` 9.0.1 (Dependabot PR open)
- `windows-sys` 0.101.0 (Dependabot PR open)
- `mimalloc` / `libmimalloc-sys` 3.7.3
- `vt1k` 0.2.2

A major is its own change, not part of a cut: review each PR's changelog and
migrate one at a time, starting with whichever surfaces faults early (CI).
`generic-array` sits at 0.14.7 in the lockfiles as an orphan entry (nothing in
the graph depends on it), so cargo will not bump it to 0.14.9.
