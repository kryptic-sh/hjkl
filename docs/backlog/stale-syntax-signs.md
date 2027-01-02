# Signs of the syntax tree stay when a render gives nothing

2027-01-02

Read from the code, not run. When `render_viewport` returns nothing,
`install_rendered` in `syntax_glue.rs` clears the spans of the slot, but not its
`diag_signs`. So a buffer that loses its grammar, for example by `:set ft=`,
could keep the signs of the old tree in the gutter.

To fix: clear both, with a test that changes the filetype of a buffer with a
syntax error.
