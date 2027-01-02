# `nvim_set_keymap` builds a line that is split at blanks

2027-01-02

`nvim_set_keymap` and `nvim_del_keymap` put their arguments into one `:map` line
(`App::run_map_line`), which the `:map` parser splits at blanks. Read from the
code, not run:

- A blank inside `lhs` ends it there, and blanks around `rhs` are dropped.
- With an empty `lhs`, the first word of `rhs` becomes the key. With nothing
  left, the list of mappings opens and the call reports success.

To fix: give the mapping code a function that takes the mode, `lhs` and `rhs`
apart, used by both the RPC methods and the `:map` parser, and refuse an empty
`lhs` as neovim does.
