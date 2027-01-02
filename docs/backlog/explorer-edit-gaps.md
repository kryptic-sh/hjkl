# Explorer edits: cases that go wrong

2027-01-02

Found while fixing explorer edits that destroyed files. Read from the code and a
model of it, none run in the editor (`explorer/apply.rs` `apply_ops`).

- A temporary `.hjkl-rename-*` name stays when both the new and the old name are
  taken, or the entry's old directory was trashed (the message names the file).
- A create restores by file name alone, whatever the directory, the kind or the
  time. Restoring only for rows that carry an old id would be better;
  `explorer_paste_in_dir`, which strips ids, has to change with it.
- `dd` on an open directory and `p` bring it back without its listed children,
  which stay in the trash, and no message says so.
- A failed trash leaves an empty placeholder in the trash.
- Explorer undo and redo do not retarget open buffers, so `:w` recreates the old
  name.
- `apply_ops` orders its steps by paths as written (`explorer/order.rs`); only
  what is still to leave is also found in other letter case. A row that reaches
  a directory through a symlink is not known to be in it, and a delete or move
  of that directory takes the entry along. A row spelled in other case than the
  name a directory is renamed to can make that rename be refused.
- Undo and redo carry on after a refused step. A later step can then act in
  another directory that has the name by now: nothing is replaced, but only the
  refused step is named.
- Outside the ordering, saving a very large edit still does work that grows with
  the square of its size: each create searches the whole trash registry
  (`trashed_like`), and `move_explorer_cursor_to_result` looks every tree node
  up in the list of result paths.
