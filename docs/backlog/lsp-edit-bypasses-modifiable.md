# LSP workspace edit and format bypass `modifiable`

2026-12-30

`apply_workspace_edit` and `handle_format_response` (`app/lsp_glue.rs`) edit the
slot with `BufferEdit::replace_range` and push undo unconditionally, with no
`modifiable`/Blame refusal like `Editor::refuse_edit` gives key and `:` edits. A
`nomodifiable` buffer is modified by an LSP edit or format, and the undo entry
is pushed even when nothing may change.

The `Needs` slice of [the command seam plan](../plan/command-seam.md) (C5) moves
the modifiable check into the command table; this path should use the same check
once it exists, or share the refusal helper now.
