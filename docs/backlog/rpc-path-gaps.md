# Paths in the RPC modes: small gaps

2026-12-26

Read from the code, not run.

- `--nvim-api`: `:e %` after `:e ok.txt` is refused, since `%` expands to the
  buffer's absolute path; `:w %` likewise ([documented](../embed-rpc.md)).
- `--embed`: a bare `:w` refuses a file named by an absolute path on the command
  line, even inside the working directory.
- `do_split`, `do_vsplit`, `do_tabnew` and `do_edit` report a failed open as
  information, not as an error.
- With a dock focused, `diff_split` whose open fails still moves the focus and
  pairs the two windows; the TUI has this too.
