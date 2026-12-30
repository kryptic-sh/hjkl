# Picker accept may not settle the opened buffer

2026-12-30

`AppAction::OpenPath` (and `OpenPathAtLine` with line 0) in `picker_glue.rs`
calls `do_edit` directly, and the picker key path in `handle_keypress` returns
without settling. Check whether the opened window's syntax spans are installed
before the next frame (compare the context-menu picker actions, which now settle
in `invoke_menu_action`); if not, settle after the picker action.

This is the same class as [the save path](save-settles-assumption.md) and goes
away when C6 of [the command seam plan](../plan/command-seam.md) routes picker
actions through `run`.
