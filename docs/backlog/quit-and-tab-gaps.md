# Quit, tab and command-line window: gaps against vim

2026-12-26

- `:q` in a tab with one window, with other tabs open, does not close just the
  tab as nvim does: E37 on a modified buffer, quits the editor on a clean one,
  or closes the buffer when there are several.
- `:q!` with several buffers drops the current one even when another window or
  tab shows it.
- Closing the window of a git commit buffer with unsaved edits commits what is
  on disk and deletes the message file; the edits stay in a hidden buffer
  (read).
- The command-line window allows focus moves, resize and maximize, which vim
  refuses with E11, and an edited one lights the tab bar's modified dot.
- `--embed` quits without a check for modified buffers. Settled by slice C7 of
  [the command plan](../plan/command-seam.md); `--headless` is done.

Run unless marked as read.
