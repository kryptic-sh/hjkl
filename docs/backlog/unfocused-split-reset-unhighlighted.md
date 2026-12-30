# A visible unfocused split goes unhighlighted after an LSP reset

2026-12-30

`settle` (`app/settle.rs`) clears a reset slot's syntax spans and
`recompute_and_install` re-renders only the active buffer. A split showing the
same slot (or another slot reset by an LSP workspace edit) stays plain until it
is focused.

Fix: recompute or patch-render every reset slot that has a visible window. Check
first whether the span clear is also needed for non-focused slots, or whether
the renderer can keep the old spans until the next query.
