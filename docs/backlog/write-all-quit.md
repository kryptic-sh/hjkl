# `:wqall!` can lose changes, and `:xa` writes one buffer

2026-12-23

Read from the code, not run. All in `apps/hjkl` `ex_dispatch.rs`.

- **`:wqall!` loses whatever it did not write.** `write_quit_all` runs
  `write_all` and then `quit_all(true)`, which skips the dirty check.
  `write_all` skips unnamed buffers and leaves a readonly one unwritten (E45);
  an I/O or format-on-save error only posts a message. The editor then exits,
  `cleanup_swaps_on_exit` deletes every swap file, and the message goes with the
  screen. Every modified buffer that was unnamed, readonly or failed to write is
  gone, with nothing to recover from.
- **hjkl suggests it:** `:wqa` with such a buffer refuses with "E37: No write
  since last change ... (add ! to override)". `:wqa` itself is safe.
- **`:wa`, `:wq`, `:x`, `:wqa` and `:xa` overwrite a file another program
  changed**, without a word: the E13 check is only in the `:write` arm, and
  `save_slot` does not look at `disk_state`.
- **`:xall` / `:xa`, with or without `!`, have no arm**, so they take the
  single-buffer `Quit` effect: the focused buffer is written, then its window
  closed, the buffer deleted, or the editor left. Other modified buffers stay
  unwritten with no message, and `:xa!` refuses a readonly buffer.
- `:wa!` is not registered.

Vim (`:h :wqa`): `:wqa!` / `:xa!` write every changed buffer, readonly ones
included, and do not quit if one has no name or cannot be written for another
reason.

The fix, about ten lines: `write_all(force)` passes `force` to `save_slot`,
`write_quit_all` calls `quit_all(false)` so an unwritten buffer blocks, and the
arms become `"wqall" | "xall"` and `"wqall!" | "xall!"`, with app tests (failed
write, unnamed, readonly, `:xa` with two buffers) and a changelog entry. The
safety half alone is one word: `quit_all(false)` in `write_quit_all`. The
overwrite needs the E13 check moved where every save path meets it.
