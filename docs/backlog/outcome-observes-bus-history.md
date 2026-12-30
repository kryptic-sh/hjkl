# Command outcome diffs a capped bus history

2026-12-30

`Outcome::capture` (`app/outcome.rs`) reads what a command reported by diffing
the bus history since a `BusMark` (next id and tail count), because handlers
report directly through `bus.info/warn/error` and the effects. The history ring
is capped at `hjkl_holler::DEFAULT_HISTORY_CAP`, so a command that pushes more
messages than the cap loses its earliest ones from the outcome — an early error
could vanish while a later info survives.

Fix: have the outcome observe pushes (a recorder/listener on the bus, or a
temporary sink) rather than diffing a capped ring. This is documented on the
helper and `dispatch_ex` today.
