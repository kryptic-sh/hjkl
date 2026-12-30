# Dead reference links in the changelogs

2026-12-30

The root `CHANGELOG.md` has bottom reference links `[0.26.0]` and `[0.21.22]`
with no matching `## [0.26.0]` / `## [0.21.22]` heading, and
`crates/hjkl-engine/CHANGELOG.md` has the same for `[0.11.3]` and `[0.11.2]`. A
link with no heading is dead (and a heading with no link renders unlinked),
which is the drift the release rule checks for.

Fix: find the matching headings in `git log` (or delete the stray links if the
headings never existed) in a docs-only commit.
