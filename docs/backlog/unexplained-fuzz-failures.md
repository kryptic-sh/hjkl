# Four fuzz failures with no known cause

2026-12-23

The weekly `handle_key` runs of 2026-08-10, 08-24, 08-31 and 09-07 failed after
the two known crashes were fixed; their logs have expired. The runs from 09-14
to 12-21 passed, with no engine change between the last red and the first green,
so a rare crash is possible. Run `handle_key` for some hours, and replay what is
in the ignored `crates/hjkl-engine/fuzz/artifacts/handle_key/`.
