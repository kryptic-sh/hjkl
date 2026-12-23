# `:Anvil uninstall` keeps the checksum and can report a false success

2026-08-01

`anvil_uninstall` has both.

- It ignores the results of `remove_dir_all` and `remove_file` and prints
  "removed". This needs no decision.
- It leaves the trust-on-first-use checksum. Keeping it is safer (a changed
  artifact still fails with a mismatch), but a user who uninstalls to recover
  from a bad install cannot clear it.

Options for the checksum: keep it as is, delete it on uninstall, or add
`:Anvil forget`.

Recommendation (not an answer): keep it on uninstall and add `:Anvil forget`:
the recorded hash (`ExpectedSha::Cached`) is what rejects a changed artifact,
and reinstalling is when that matters.
