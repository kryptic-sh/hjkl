# Replay exit guards have no test

2026-12-30

Mapping replay (`app/engine_actions.rs` `AppAction::Replay`) and the `@:` repeat
loop (`chord_routing.rs`) stop feeding keys once a key asks the app to exit, but
neither stop has a test. Macro replay's stop is tested
(`macro_replay_stops_when_a_key_requests_exit` in
`app/tests/marks_registers.rs`); a mapping now runs `:` commands (`:w | q<CR>`
asserts `exit_requested` in `app/tests/keymap/runtime_maps.rs`), so the mapping
guard can be tested: a mapping whose rhs is `:q<CR>x` must not run the `x` after
the quit. For `@:`, a two-iteration `2@:` run whose command requests exit (e.g.
`q`) should not run the second iteration.
