# A stash message that is not UTF-8 empties the stash picker

2027-01-02

Read from the code, not run (`picker_git/stash.rs`).

`scan_git_stashes` uses `stash_foreach`, whose git2 callback unwraps the message
as a `str`, so one message that is not UTF-8 panics the scan thread and the
picker stays empty. Reading the reflog of `refs/stash` with `message_bytes`, as
`find_stash` in `picker_glue/git.rs` does, is the fix.
