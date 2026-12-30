# Replay exit guards have no test

2026-12-30

C2 added exit stops to the mapping replay loop (`app/engine_actions.rs`
`AppAction::Replay`) and the `@:` repeat loop (`chord_routing.rs`), but neither
has a test. A mapping cannot execute `:` commands until C8 of
[the command seam plan](../plan/command-seam.md) routes prompt keys through
replay, so the mapping guard can only be tested after C8. The `@:` stop can be
covered now with a two-iteration `2@:` run whose command requests exit (e.g.
`q`) and a check the second iteration did not run.
