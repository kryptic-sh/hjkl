# A recording keeps only `@` from `@a`

2026-12-31

While recording a macro, typing `@a` to replay register `a` records only `"@"`:
the `register_name_of_play` skip in `route_chord_key`
(`apps/hjkl/src/app/chord_routing.rs`) drops the register-name key as
bookkeeping, so the recorded macro cannot replay the register (vim records
`@a`). Pinned by `macro_replay_does_not_record_into_an_active_recording` in
`apps/hjkl/src/app/tests/marks_registers.rs`.

Fix: record the register-name key of `@a`/`@@` into `recording_keys` (and check
`3@a`'s count) without recording the replayed keys themselves; probe nvim for
`qa@bq` then `"ap`.
