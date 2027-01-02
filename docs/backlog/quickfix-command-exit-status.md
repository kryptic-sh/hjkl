# `:grep` and `:make` ignore the exit status

2027-01-02

`qf_run_grep` and `qf_run_make` in `app/quickfix/sources.rs` read only the
output of the command they run. A bad pattern given to ripgrep or a `make` that
fails without a line we can parse therefore reports no matches or `no errors`,
and its message on stderr is lost (read, not run).

It would take a look at `out.status`: for ripgrep and grep, 1 means no match and
2 an error, which should show the first line of stderr; for `:make`, a failure
without entries should say that the command failed.
