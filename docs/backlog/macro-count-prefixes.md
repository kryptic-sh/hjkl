# Counts in macros and mapping rhs are dropped or misapplied

2026-12-31

A typed count digit is buffered by the typed path (`key_route.rs`) before the
recorder, so recording `qa3xq` stores `"x"` (the `3` is not recorded), and a
count that does reach a macro or mapping replay goes through the non-typed
route: the digit reaches the engine while a keymap-bound key (`j`, `d`, `x`)
dispatches with `count = 1` (`chord_routing.rs` / `count_prefix.rs`), leaving
the engine count pending. A mapping rhs such as `2gt` behaves the same.

Fix against an nvim probe: record a typed count prefix into a recording, and
have a replayed count prefix reach the count-aware route (`take_action_count` or
the engine's count) the way a typed one does; tests belong in
`apps/hjkl/src/app/tests/marks_registers.rs` and
`apps/hjkl/src/app/tests/keymap/runtime_maps.rs`.
