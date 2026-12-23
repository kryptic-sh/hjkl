# Injected folds and query edge cases

2026-08-02

- Only one level of injection is folded: bash inside a `run:` inside a markdown
  fence is not.
- The highlight path (`highlight_range_with_injections_rope`) ignores
  `#offset!`, which the fold path applies. No installed query uses it on
  `@injection.content`, so nothing is known to be wrong.
- `shift_byte` applies a row delta to a node that does not start in column 0
  differently from tree-sitter's `#offset!` (latent).
- `extract_capture_set_directives` gives a `#set!` placed after its pattern's
  closing paren the wrong pattern index; current queries place them inside.
- A cached `Query` holds a copy of its grammar's language past an unload
  (latent).
- Fold ranges were compared with nvim only on small hand-written fixtures;
  behaviour at real size is unchecked, as are languages without a bundled
  `folds.scm`.
