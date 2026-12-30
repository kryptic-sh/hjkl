# LSP workspace edit and format bypass `modifiable`

2026-12-30

`apply_workspace_edit` and `handle_format_response` (`app/lsp_glue.rs`) edit the
slot with `BufferEdit::replace_range` and push undo unconditionally, with no
`modifiable`/Blame refusal like `Editor::refuse_edit` gives key and `:` edits. A
`nomodifiable` buffer is modified by an LSP edit or format, and the undo entry
is pushed even when nothing may change.

The `Needs` gate now exists in dispatch and shares `App::refuse_unmodifiable`;
these two paths should call it before editing (C5b of
[the command seam plan](../plan/command-seam.md)), so a `nomodifiable` buffer or
the blame view is not modified and no undo entry is pushed for a refused edit.
`restore`-based commands (`:s`, `:sort`, `:m`, `:>`) bypass
`Editor::refuse_edit` the same way and should use the same refusal.
