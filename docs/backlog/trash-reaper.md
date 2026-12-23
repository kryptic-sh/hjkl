# The trash directory grows without bound

2026-08-01

Nothing reaps `$XDG_CACHE_HOME/hjkl/trash/`, and after `MAX_RETRIES` deletions
of one file name the next delete fails. `hjkl-app` `trash.rs` documents both as
deliberate: the editor does not decide when the data is gone.

Options: keep it; add an explicit command that empties the trash; or cap it by
count or size with a stated policy. A naming scheme that cannot collide fixes
the slot exhaustion alone, without deleting anything.

Recommendation (not an answer): add the explicit command: `trash.rs` says the
editor does not decide when data is gone, and only a command the user runs keeps
that.
