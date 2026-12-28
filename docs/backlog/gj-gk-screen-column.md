# `gj` / `gk` keep the whole-line column

2026-10-27

Under wrap, vim keeps curswant relative to the screen line: a step inside one
line moves by the window width, and a step onto another line takes
`curswant % width`. hjkl keeps a whole-line column (`move_screen_vertical` in
`hjkl-engine` `motions/vertical.rs`, and the `MotionClass::Vertical` arm in
`hjkl-vim` `motion/execute.rs`). Against nvim 0.12.5 on two 100-column lines in
an 80-column window, `gjj` from (0,10) goes to (1,90) in nvim and (1,10) in
hjkl.

Adopting vim's model is small (shift the sticky column by the screen lines'
starts), but `gj_through_empty_line_preserves_want_in_wrap_mode` (`hjkl-vim-tui`
`tests/vim_fsm/`) asserts the whole-line model and would be rewritten, which is
the owner's call. Shifting only inside a row was tried and rejected: `gjgj` from
(0,10) then landed on (1,90).

Options: adopt vim's model, or keep the whole-line column and list it as a
difference.

Recommendation (not an answer): adopt vim's: the change stays in
`move_screen_vertical` and the vertical arm, and what holds the old model is a
test that asserts it.
