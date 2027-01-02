# RPC: writes ignore `modifiable`, and positions in Visual mode

2027-01-02

Neovim's side was run (0.13.0), ours read from the code.

- `nvim_buf_set_lines`, `nvim_buf_set_text`, `nvim_set_current_line` and
  `hjkl_set_buffer` write to a buffer with `nomodifiable` set. Neovim refuses
  with "Buffer is not 'modifiable'"; `readonly` stops neither. They also reset
  the undo history ([documented](../embed-rpc.md)), which neovim keeps.
- `line("v")`, `col("v")` and `getpos("v")` give the anchor in charwise Visual
  only, and the cursor in linewise and blockwise. Neovim gives the anchor in all
  three. `visual_anchor` is set for linewise too, and blockwise has
  `block_anchor`.
- `getpos("'<")` and `getpos("'>")` give the cursor. The marks exist by now
  (`visual_marks_range` in `hjkl-vim`), and without a selection neovim returns
  `[0, 0, 0, 0]`. The doc of `getpos` in `nvim_api/functions.rs` says they are
  not tracked.
- The `None` arm of `expand_expr` can be reduced to an empty string.
