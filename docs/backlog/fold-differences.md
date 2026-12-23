# Folds behave unlike nvim, and tests pin it

2026-08-02

Measured against nvim 0.12.5; matching nvim changes what tests assert, so each
needs a yes.

- **An edit inside a closed manual fold deletes the fold**
  (`FoldOp::Invalidate`, `invalidate_folds_in_range`). nvim keeps it through
  `r`, `~`, `g~` and `<C-a>`, and opens it, not drops it, on entering Insert.
  Pinned by `editing_inside_fold_invalidates_it` and
  `edit_pipeline_emits_invalidate_fold_op`. How generated folds should react was
  not looked at.
- **Closing a fold moves the cursor to its first line**
  (`Editor::apply_fold_op`). nvim leaves it on the hidden row. Pinned by
  `close_fold_snaps_cursor_to_start_row`,
  `toggle_fold_closed_snaps_cursor_to_start_row` and
  `closing_nested_folds_snaps_past_the_inner_folds_hidden_start_row`. The gutter
  click and how the TUI draws a hidden cursor were not checked.
- **hjkl and nvim fold different node types** (see
  [folds](../neovim-parity.md#folds)), and where two folds would abut, vim ends
  the first a row early.
- **A syntax fold starts on the declaration, nvim's on its body** (Java, C# and
  partly PHP). With K&R braces and no annotation the two agree. With Allman
  braces, usual in C#, hjkl's fold starts a row earlier. An annotated Java class
  folds from the first annotation in any layout, so the header shows
  `@Deprecated` and hides `class B {`.

Options: for each, match nvim and rewrite the tests, or keep it.

Recommendation (not an answer): keep folds through edits as nvim does, since
`invalidate_folds` drops manual folds too, so one `r` loses a fold the user
made; leave the cursor where it is on `zc` as nvim does, since `apply_fold_op`
moves it to column 0 and zeroes the sticky column, so reopening the fold does
not give back the line or column you were on; capture the body nodes as nvim
does, so an annotation no longer hides the line that names the class; keep the
node sets, as the queries are hjkl's own.
