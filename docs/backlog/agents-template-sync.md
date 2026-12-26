# Sync the shared rules in `AGENTS.md`

2026-12-27

The template's main (0405d97) adds "Pull requests" rules and "Known issues"
(`docs/known-issues.md`, for faults we cannot fix ourselves) to the `org-rules`
block. Its `scripts/sync-agents.py` updates the block here.

Waits on the owner's word that this repository should take the new rules. After
the sync, check whether a backlog item is really a known issue.
