# A yank or delete keeps a core busy

2026-12-26

After `yy` or `dd` the editor uses a full core, about 100 CPU ticks a second,
for at least several seconds, and draws nothing. `x` does not do it. Seen in
named, unnamed and `-n` sessions, in 0.48.0 too, with `HJKL_CLIPBOARD=osc52` and
no display; not tried with a desktop clipboard, and the cause is not known.

Start with what keeps `compute_poll_timeout` at 0 after a yank, and look at
every other term in it for a state that never clears, with a test for each.
