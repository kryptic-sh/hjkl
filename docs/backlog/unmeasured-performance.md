# Costs nobody has measured

2026-07-26

Profile before changing any of these:

- The first deep undo jump after loading an undofile is O(depth): no keyframes
  until then (#302).
- `resolve_span_style` filters and sorts a row's spans for every cell; a row
  with many spans (fences in markdown) pays most.
- The explorer rebuilds ignore stacks per expanded directory on each refresh.
- Tree-sitter reparse and highlight per keystroke on very large files.
- `lsp_render_fingerprint` scans every diagnostic on idle polls;
  `handle_publish_diagnostics` calls `current_dir` per slot and message.
- Conceal lookup is O(rows x conceals) with the explorer open on a large tree.
- Directory completion on a really huge directory (the listing is cached since
  `59086054`).
- Blame and gutter linear scans, and the many `.clone()` calls in public code.
