# Ex commands that scroll may pull the cursor back

2026-12-30

Every `dispatch_ex` now ends with `settle`, whose first step calls
`ensure_cursor_in_scrolloff()` on the focused editor. Commands that scroll the
view without moving the cursor (`:normal <C-e>`, and engine handlers that move
the cursor away from scrolloff on purpose) may now be pulled back to the edge.

Check the engine's scroll commands against vim and add a test; if they are
pulled back, scroll-off enforcement belongs to the motion path, not every
settle.
