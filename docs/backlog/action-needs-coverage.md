# Action and menu needs: unwalked spawns and guards

2026-12-31

`action_needs` and `menu_needs` (`apps/hjkl/src/app/run.rs`) classify every
`AppAction` and `MenuActionKind` exhaustively — a new variant does not compile
until classified — so the `_` fall-through and the `GitFileHistory`,
`SwapWithSibling` and `MoveWindowToNewTab` handler guards are gone. Left open:

- `TmuxNavigate` spawns `tmux`/`tmuxr` and the explorer git actions
  (`ExplorerGitStageToggle`, `ExplorerGitDiscard`, `ExplorerGitCommit`) spawn
  `git`, yet both declare `Needs::NONE`, and `CloseFocusedWindow`/`QuitOrClose`
  run `git commit` for a `gc` COMMIT_EDITMSG split, ungated. Declaring
  `ShellRule::ShellOut` would refuse them in shell-disabled RPC/embed modes — a
  behaviour change that needs its own slice and tests.
- There is no behavioural walk over `AppAction`/`MenuActionKind` like
  `needs_walk.rs` (drive each with a stub `PATH` and the confined fs policy):
  the exhaustive match proves classification, not that a `Needs::NONE` is right.
- The gutter click `git_show_hunk_diff_at_row` reads the buffer file through a
  silent `slot_read_path` no-op and stays ungated.
- The six menu-only kinds (clipboard, tab-close, picker-open, `LspFormat`,
  `LspRestart`, git hunks) have no `AppAction` counterpart; adding one is a
  public `hjkl-app` change.
- Left-click `BufferLineClose` and the scroll/drag/resize/gutter/quickfix-dock
  mouse arms stay direct; they have no seam entry yet.
