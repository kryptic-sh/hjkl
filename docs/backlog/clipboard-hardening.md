# Clipboard backends: hardening

2026-07-27

In `hjkl-clipboard`:

- A timed-out INCR transfer is ended with a zero-length chunk, the same as
  completion (`prune_expired_incr_sends`; the Wayland path likewise). Needs a
  live session to check.
- The X11 refusal arm matches requestor and target, not selection.
- `start_incr_send` replaces the requestor window's event mask and never
  restores it.
- `wayland_socket`: more than `MAX_FDS_PER_RECV` fds are dropped, and `sendmsg`
  on a blocking socket can block.
- The offer and MIME lists have no count cap.
- The self-paste short-circuit can serve the previous payload if `selection` and
  `cancelled` arrive in separate batches with a `get` between.
- `available` on X11 cannot name custom MIME types (`atom_to_mime` knows only
  fixed atoms).

In `apps/hjkl`, `write_clipboard` (`host/mod.rs`) discards the error of
`cb.set`, so a failed copy is silent.
