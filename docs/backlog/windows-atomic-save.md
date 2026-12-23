# Saving fails while another Windows process holds the file

2026-09-15

`write_atomic_with` (`hjkl-fs` `atomic.rs`) falls back to a plain write only on
`CrossesDevices`. Measured on Windows 11: while the target is open without
`FILE_SHARE_DELETE` (indexers, antivirus, some editors), `write_atomic` returns
`PermissionDenied` and the file keeps its old bytes.

Options: retry the rename for a bounded time (fixes scanners, not a long
holder); fall back to an in-place write (always saves, loses atomicity); or keep
failing and say why.

Recommendation (not an answer): retry for a bounded time, then fail with the
reason: the in-place fallback is documented as able to leave the file truncated.
