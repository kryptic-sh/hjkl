# Overlays place columns without the scroll or cell widths

2027-01-02

All read from the code, not run.

- `paint_substitute_match` (the `:s///c` highlight), `map_doc_to_screen`
  (bracket and tag partners, hop labels) and the changed ranges in
  `paint_diff_bands`, all in `apps/hjkl/src/render/overlays.rs`, add a char
  column to the start of the text. They never subtract `top_col`, so in a window
  scrolled sideways they paint too far right, or not at all. They also ignore
  the width of tabs and wide characters. The underline pass of `BufferView` in
  `hjkl-buffer-tui` converts columns with `char_col_to_visual_col`, `top_col`
  included.
- The explorer's `paint_name_colors` (`render/explorer_overlay.rs`) counts
  columns from the screen's left edge, `area.x` included, but limits a name to
  `top_col + area.width`. The last `area.x` columns of the pane are never
  coloured, and a pane whose `area.x` exceeds its width gets no name colours.
- `TreeRow::screen_x`, and the `top_col` bound in `paint_name_colors`, only
  reject columns left of the screen, not of the pane: scrolled sideways, the
  explorer can paint glyphs and colours up to `area.x` columns left of itself.

Related: [columns per grapheme](grapheme-columns.md).
