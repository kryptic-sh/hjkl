# `:q` with more than one slot closes the buffer instead of quitting

2026-12-30

With the script/RPC sessions on `App`, `:q` when the session has more than one
buffer (e.g. after `:e second.txt` in `--embed` or `--nvim-api`) closes the
active buffer instead of refusing or quitting, so a client that edited a second
file and sends `:q` keeps running on the first buffer. Vim quits on the last
window's `:q` and refuses a dirty quit.

Decide the App-wide rule for `:q` with several slots (per the plan's C7/C8 work,
and for the interactive editor too) and pin it in
`apps/hjkl/src/app/tests/quit.rs` and the `--embed`/`--nvim-api` tests.
