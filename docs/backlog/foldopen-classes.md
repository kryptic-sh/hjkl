# `foldopen` lacks `quickfix` and `tag`

2026-10-18

The `quickfix` and `tag` classes are not implemented. The `undo` class also
opens folds for a `u` replayed by `@q`, where vim gates it on typed keys:
`settle_after_history_jump` lives in the engine, which does not know a macro is
running (by reading, not measured).
