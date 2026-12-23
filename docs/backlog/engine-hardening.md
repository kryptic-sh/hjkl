# Engine and editor: fragile spots

2026-08-05

- `set_yank` rebuilds the unnamed register with defaults, dropping `blockwise`
  and `block_width`.
- `apply_collected_matches` applies a `:s///c` match whose offsets are still
  valid after the text under them changed; only broken char boundaries are
  skipped. The window is tiny.
- `FormatWorker::drop` joins its thread, so a hung formatter delays exit up to
  `FORMAT_TIMEOUT`.
- Mark columns after a charwise `Edit::Replace` across rows follow the delete
  rule (`join_row_marks`), measured only for `d` and `J`. Which other callers
  replace across rows (substitute, text objects, visual ops, insert bridges, LSP
  edits) was not checked.
- Nothing rate-limits `Editor::push_error`, so code that pushed once per
  iteration would flood the toast bar.
- Ex path expansion mis-targets a file name with a literal `\%` or `\#`, as vim
  does.
