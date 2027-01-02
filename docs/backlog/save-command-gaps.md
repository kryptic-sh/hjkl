# Save commands: gaps against vim

2026-12-26

- `:w other` renames the buffer to `other`, so the next `:w` writes there (run);
  vim keeps the name. `save_slot` always sets the slot's file name.
- `:x other` and `:wq other` ignore the argument and write the buffer's own
  file.
- `:w !cmd` and `:w >> f` are taken as file names.
- `:1,2write other` writes the whole buffer to `other` and `:%write` ignores the
  range: the range reaches the `write`/`write!` handlers but is discarded
  (hjkl-ex's `write_handler` ignores it too).
- `:exit` is missing, and `:wal!`, `:wqal!` and `:xal!` answer E492.
- `:wa` leaves the `%` register on the last buffer it wrote.
- The E13 checks (changed on disk, and another path that exists) run before
  format-on-save and the write, so a change made or a file created in between is
  overwritten.
- Our own write has a gap too: `mark_slot_written` records the file after
  `save_file_durable` returns, so a write by another program in between becomes
  the baseline and the next `:w` overwrites it. Taking the time from the open
  handle, inside the `write_atomic_with` closure, would need no change in
  `hjkl-fs` but is not sound everywhere: Windows does not fully update the last
  write time until the writing handles are closed
  ([File Times](https://learn.microsoft.com/en-us/windows/win32/sysinfo/file-times)),
  and a network file system may set it at close (inferred), so each save would
  be followed by a false E13. Options: record the length written, not the length
  found (misses a change of the same length); use the handle only where its time
  is known to be final; compare the content.
- `:w!` does not write over a read-only file; vim does (`'cpoptions'` without
  `W`).
- `:w` to another path of the buffer's file's inode that `canonicalize` keeps
  distinct (a hard link, a bind mount, another letter case on a case-insensitive
  mount; inferred) asks for `!`; vim goes by the inode and writes without
  asking. For a hard link, `:w!` then replaces that path alone and detaches the
  link.
- nvim refuses `:w other`, `:w! other` and `:saveas! other` with E139 when
  `other` is loaded in another buffer. We have no such check, so `!` overwrites
  the file and leaves two buffers with one name.
- `:w` to a dangling symlink fails (`Too many levels of symbolic links`); vim
  creates the target (run).
- `[New File]` stays after an ex command edits a new buffer.
- `:file name` and `nvim_buf_set_name` change the name alone: the filetype, the
  language server and the file watch stay those of the old name.
- A move in the explorer to a file system with coarser times than the source can
  cause a false E13 (not run).
- `hjkl -c q` and `-s` scripts that quit leave the swap file behind (run) and do
  not save the cursor position: they call `shutdown`, but neither
  `cleanup_swaps_on_exit` nor `persist_all_cursors`.

Read from the code unless marked as run.
