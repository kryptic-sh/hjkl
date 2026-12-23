# The fuzz budget is one target for ten minutes a week

2026-08-04

`handle_key` is the only fuzz target and `-max_total_time=600` its only budget.
It has found five keystroke-reachable defects, three of them in one extra
ten-minute run. An ex-command target and a `:s` target are the obvious gaps.
More time or more targets is a question of runner minutes. A crashing input's
only copy is the `Base64:` line in the job log, which expires. An earlier
session declined keeping the corpus and artifacts between runs (2026-08-04): a
red job is signal enough, and caching state was not worth the machinery.

Options: more time, more targets, both, or neither; and keeping the corpus and
artifacts, or not.

Recommendation (not an answer): add an ex-command target first, since the fuzz
crate does not depend on `hjkl-ex` and no amount of time on `handle_key` reaches
a `:` command; leave the corpus unkept, as a red run already fails the job and
prints the input.
