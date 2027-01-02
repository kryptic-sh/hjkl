# Drained keys do not postpone the idle swap write

2027-01-02

Found by reading. In `run_event_loop` (`apps/hjkl/src/app/event_loop/mod.rs`)
only the primary key arm sets `last_input_at`; the key arm of the drain loop
does not, and neither does a paste in either loop. After a burst the idle swap
write (`tick_idle_swap_write`) can therefore come up to `updatetime` too early,
which costs a write while the user types, not data. Fix: set it in
`handle_key_event` and `handle_paste`, once for both loops.
