# Window-side options are lost when a buffer leaves its window

2026-12-26

`:set` changes the settings of the window's editor and not the slot's.
`reconcile_window_editors` drops that editor on a buffer switch, and
`make_view_editor` builds the next one from `slot.settings()`. So after
`:set readonly` and `:bn`, `:wa` writes the buffer, and after
`:set nofixeol noeol` and `:bn`, `:wqa` writes the old line ending (both run).

Decide per option whether it belongs to the buffer or the window, as vim does
(`:h local-options`), and keep buffer options in the slot, in one place that
`:set`, saving and drawing all read. [The command plan](../plan/command-seam.md)
does not cover this.
