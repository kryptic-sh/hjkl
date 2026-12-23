# Columns and rendering work per char, not per grapheme

2026-08-04

- `l` moves one char: on `"e\u{301}abc"` hjkl lands on the combining mark, nvim
  on `a`; the same with `U+FE0F` (nvim 0.12.4). Not in the corpus, as it would
  pin a known divergence.
- An emoji presentation sequence (`U+2764 U+FE0F`) measures one cell where vim
  and most terminals use two, so later text appears a cell right of where hjkl
  thinks. Needs grapheme segmentation in `paint_row` (no `unicode-segmentation`
  dependency in `hjkl-buffer-tui` yet), then in `geom::cell_width`.
- A combining mark is written without advancing, so the next char overwrites it;
  NFD text never draws as one glyph (read, not run).
