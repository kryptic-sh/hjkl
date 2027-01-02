# The trash directory grows without bound

2026-08-01

Nothing reaps `$XDG_CACHE_HOME/hjkl/trash/`: what the explorer deletes stays
there until it is restored. `hjkl-app` `trash.rs` documents this as deliberate:
the editor does not decide when the data is gone.

Options: keep it; add an explicit command that empties the trash; or cap it by
count or size with a stated policy.

Recommendation (not an answer): add the explicit command: `trash.rs` says the
editor does not decide when data is gone, and only a command the user runs keeps
that.
