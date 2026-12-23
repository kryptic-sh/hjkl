# Text objects and sentence motions: gaps against vim

2026-10-20

- The sentence code treats an empty line or a form feed as a paragraph start,
  not the nroff `'paragraphs'` / `'sections'` macros.
- Operators apply vim's column-0 exclusive adjustment (`:h exclusive-linewise`)
  fully only to inner bracket objects; for others a charwise `d` / `c` / `y`
  still runs to the column-0 end. The register type of such a delete was not
  compared.
- Visual-line bracket objects take hjkl's own path; the one-cell case
  (`bracket_text_object`) ignores nesting when searching forward; vim's
  `in_html_tag` adjustment is not ported; an uncounted `vit` on one cell still
  takes `tag_text_object`.
- `gU0` over an empty range changes the whole line on any line but the first.
  The rule is copied from measurements (`apply_op_with_motion`), so multibyte,
  folds or a count past the line may differ.
- Reverse blockwise sentence: `<C-v>k4is` on `"aaa. bbb.\n   \nccc.\nddd.\n"` at
  (3,3) gave (0,0) where nvim gives (0,3). The ladder it came from has since
  been removed, and no corpus case pins the shape: check it.
