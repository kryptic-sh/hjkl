# An automatic reload that fails says nothing

2027-01-02

Read from the code, not run. When a file changed on disk and the clean buffer
cannot be read again (no longer UTF-8, or over the limit in the RPC modes),
`checktime_slot` drops the error and tries again at each check. The user keeps
seeing old text without a hint. `:w` still refuses with E13.

To fix: set `ChangedOnDisk` and warn once. If the user then edits the buffer,
the question whether to keep or reload no longer comes up for that change, since
it is asked at the first look only: decide that too.
