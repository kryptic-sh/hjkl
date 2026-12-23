# Rendering conventions

Read this before changing how syntax spans are built or painted.

## A span that fills the row

A span whose `end_byte` is exactly one byte past its row's content means "a
multi-row span covering this row's end: paint its background across the whole
row". `row_local_end` produces it (one copy in `hjkl-syntax`, one in
`hjkl-picker`, which has no dependency on it: keep them alike),
`Editor::translate_row_spans` preserves it, and `BufferView::paint_row` and
`resolve_span_style` consume it. Nothing in the types says so; a `Span` flag or
newtype would, but `Span` is public in a published crate and `hjkl-picker` has
no dependency on `hjkl-syntax`.

What follows from it ([open](backlog/indented-fence-tint.md)):

- Any multi-row span with a background fills, not only Markdown code blocks.
- On the cursor row the block background is dropped, not blended with the cursor
  line: blending would read as a third colour on every code line the cursor
  visits.
- That suppression matches the colour, not the span, which covers a fence line
  where Markdown emits the block capture twice. A theme giving an unrelated
  capture the same background sees it yield there too.
