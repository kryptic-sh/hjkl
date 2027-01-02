# Explorer edits: cases that go wrong

2027-01-02

Found while fixing explorer edits that destroyed files. Read from the code and a
model of it, none run in the editor (`explorer/reconcile.rs` `apply_ops`).

- Deleting a row under a directory that the same edit renames or swaps trashes
  another file of that name, without a message. Undo brings it back.
- A file moved into a directory that the same edit deletes or moves goes with
  it, and renames through each other can land under the wrong name.
- Undo of a symlink renamed into a path through itself fails.
- A temporary `.hjkl-rename-*` name stays when both the new and the old name are
  taken (the message names the file).
- A create restores by file name alone, whatever the directory, the kind or the
  time. Restoring only for rows that carry an old id would be better;
  `explorer_paste_in_dir`, which strips ids, has to change with it.
- `dd` on an open directory and `p` bring it back without its listed children,
  which stay in the trash, and no message says so.
- A failed trash leaves an empty placeholder in the trash.
- Explorer undo and redo do not retarget open buffers, so `:w` recreates the old
  name.
