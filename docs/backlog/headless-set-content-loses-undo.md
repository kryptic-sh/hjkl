# Headless `set_content_undoable` drops the undo step

2026-12-30

`BufferSlot::set_content_undoable_headless` pushes a snapshot with
`push_undo_headless()` and then calls `set_content`, whose body calls
`clear_undo_redo()` — wiping the entry just pushed along with the tree. It is
reachable when `set_content_undoable_for_slot` finds no window for the slot:
`:wa` trim/format-on-save on an nvim-created buffer (`nvim_create_buffer`
appends a slot with no window), or a format result arriving after the slot's
window closed.

Fix: keep the snapshot after the reset (or restore it), mirroring
`Editor::set_content_undoable` in `hjkl-engine`. The doc comment on the headless
helper already says it loses the step; the behaviour still needs the fix.
