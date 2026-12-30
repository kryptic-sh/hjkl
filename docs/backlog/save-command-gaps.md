# Save commands: gaps against vim

2026-12-26

- `:w other` renames the buffer to `other`, so the next `:w` writes there (run);
  vim keeps the name. `save_slot` always sets the slot's file name.
- `:w other` and `:saveas other` overwrite an existing file without `!`; vim
  refuses with E13.
- `:x other` and `:wq other` ignore the argument and write the buffer's own
  file.
- `:w !cmd` and `:w >> f` are taken as file names.
- `:1,2write other` writes the whole buffer to `other` and `:%write` ignores the
  range: the range reaches the `write`/`write!` handlers but is discarded
  (hjkl-ex's `write_handler` ignores it too).
- `:exit` is missing, and `:wal!`, `:wqal!` and `:xal!` answer E492.
- `--embed` writes with no readonly (E45) or changed-on-disk (E13) check, and
  `:x` always writes there. Settled by slice C7 of
  [the command plan](../plan/command-seam.md); `--headless` is done.
- `:wa` leaves the `%` register on the last buffer it wrote.
- The changed-on-disk check runs before format-on-save, so a change made while
  the formatter runs is overwritten.
- `[New File]` stays after an ex command edits a new buffer.
- A move in the explorer to a file system with coarser times than the source can
  cause a false E13 (not run).
- `hjkl -c q` and `-s` scripts that quit leave the swap file behind (run): they
  call `shutdown` but not `cleanup_swaps_on_exit`.

Read from the code unless marked as run.
