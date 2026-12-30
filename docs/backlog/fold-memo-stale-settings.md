# Fold memo goes stale for `foldmarker` and `foldlevelstart`

2026-12-30

The auto-fold pass memo (`app/syntax_glue.rs`, `last_fold_applied`) is keyed on
`(dirty_gen, FoldMethod)`, so switching `'foldmethod'` re-runs the pass at the
same text generation. Changing `'foldmarker'`, `'foldlevelstart'` or
`'foldenable'` at the same generation does not invalidate the memo, so the pass
does not re-run (and toggling `'foldenable'` back on can hit a matching key).

Fix: key the memo on every setting the pass reads, or invalidate it from the
`:set` path for those options. Add a test per option that shows the pass runs.
