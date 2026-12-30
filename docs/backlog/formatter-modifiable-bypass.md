# Formatter and save hooks bypass `modifiable`

2026-12-30

The external formatter paths now refuse a disabled shell, but still rewrite a
`nomodifiable` buffer or the blame view: `submit_external_format` and
`poll_format_results` (`apps/hjkl/src/app/mod.rs`) install the result through
`set_content_undoable_for_slot` -> `Editor::set_content_undoable`, and the
`format_on_save` / `trim_trailing_whitespace` hooks in `save_slot`
(`ex_dispatch.rs`) do the same, none of which check
`Editor::unmodifiable_reason`. `poll_format_results` can also install a result
for a buffer that became `nomodifiable` after the job started.

Fix: check `slot_unmodifiable_reason` at submit, in `poll_format_results` and in
the save hooks before installing, or have `set_content_undoable` refuse on the
engine side; C6 routes `=` through `run`, which can carry the need.
