# Action and menu needs have no walk or exhaustiveness check

2026-12-30

The command seam gave actions and menu kinds a needs check in
`run_action`/`run_menu_action` (`action_needs`, `menu_needs` in `app/run.rs`,
reusing the table's `Needs`). Both matches fall through to `Needs::NONE` on `_`,
so a future `AppAction` variant or `MenuActionKind` that spawns a shell or reads
the buffer file compiles clean and passes the tests; the `needs_walk` walk
covers only the ex command table.

Options: write a walk over `AppAction`/`MenuActionKind` like `needs_walk.rs`
(drive each with a stub `PATH` and the confined fs policy), or drop the `_` arm
so a new variant must be classified. Related leftovers from the same slice:

- `AppAction::GitFileHistory` keeps its own `refuse_unreadable_name` guard
  (`picker_glue.rs`) because two tests call `open_git_file_history_picker`
  directly; declaring `file` in `action_needs` works once they go through
  `run_action`.
- The gutter click `git_show_hunk_diff_at_row` reads the buffer file through a
  silent `slot_read_path` no-op and stays ungated.
- The six menu-only kinds (clipboard, tab-close, picker-open, `LspFormat`,
  `LspRestart`, git hunks) have no `AppAction` counterpart; adding one is a
  public `hjkl-app` change.
- `OnlyFocusedWindow`'s E11 refusal now lives only in `action_needs`; the
  sibling window actions `SwapWithSibling` and `MoveWindowToNewTab` still keep
  their own guards (`window.rs`). Fold them into `action_needs` in the same
  walk.
- Left-click `BufferLineClose` and the scroll/drag/resize/gutter/quickfix-dock
  mouse arms stay direct; they have no seam entry yet.
