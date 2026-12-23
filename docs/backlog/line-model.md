# The line model cannot hold some of vim's lines

2026-10-20

- **A linewise delete that keeps an empty last line lands a row high.** `Vipp`
  with an empty register at (2,7) of `"baz\n\n\t{foo}, {a}"`: nvim keeps the
  line `""` and puts the cursor on it. hjkl reads an empty row after a final
  `\n` as the terminator, so the rope cannot say whether it is real. The buffer
  would have to record that, like vim's `'eol'`.
- **Visual `r<CR>` does nothing.** vim puts a literal carriage return in each
  cell; the rope reads `\r` as a line break (`step_normal`'s `r` chord maps
  Enter only in Normal mode).
