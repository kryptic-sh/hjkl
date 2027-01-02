# The remote picker's fetch blocks the editor

2027-01-02

Read from the code, not run (`picker_glue/git.rs`).

`do_fetch_remote` fetches on the UI thread without credential callbacks: the
editor stands still, and a remote that asks for a login likely fails.
