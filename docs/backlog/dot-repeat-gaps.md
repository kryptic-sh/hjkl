# `.` differs from nvim in a few shapes

2026-10-18

- An insert is replayed key by key only when it used `<C-w>`, `<C-u>` or `<Del>`
  (or `<BS>` in a change) and every key is one `InsertKey` names; with `<C-r>`,
  `<C-a>`, `<C-t>`, completion or a paste it replays the net text.
- A mouse click in Insert restarts the insert, but no test drives one and nvim
  was not measured.
- `!{motion}` and `gc{motion}` are not recorded (`op_is_change`). Neither was
  measured: the oracle's nvim has no `'commentstring'`, and the corpus driver
  cannot type the `!` command line.
- A change refused on a read-only register records nothing. In nvim, `.` then
  repeats the refused `c` and ends in Insert mode, and a block `c` still inserts
  on every row, where hjkl inserts on the first. Recording a `VisualOp` is not
  enough: the following insert overwrites `last_change`.
