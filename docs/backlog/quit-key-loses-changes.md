# `<C-w>q` in the last window quits with unsaved changes

2026-12-26

`AppAction::QuitOrClose` (`apps/hjkl` `dispatch.rs`) sets `exit_requested`
whenever `close_focused_window_checked` refuses, with no check for modified
buffers. Edit a file, press `<C-w>q` in the last window: hjkl exits with status
0, the file is unchanged, and no message is shown (run). The refusal is per tab,
so it also quits with other tabs open (read, not run). Vim's `<C-w>q` is `:quit`
(`:h CTRL-W_q`): route it there, with tests, and look for other key, mouse and
menu actions that set `exit_requested` or delete a buffer themselves.
