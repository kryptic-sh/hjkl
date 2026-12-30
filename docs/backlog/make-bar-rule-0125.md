# The bar rule for `:make`/`:lmake` against the pinned neovim

2026-12-30

C9a dropped `make`/`lmake` from `BarRule::InArgument` because neovim 0.13.0
splits `:make hi | set nu` (runs the make and sets `number`), even though
`:help :bar` lists `:make` as taking the rest of the line. The oracle pins
neovim `v0.12.5` (`.github/workflows/cron.yml`), which was not available on this
machine to probe.

Probe `v0.12.5` for `:make hi | set nu` when it is available; if it keeps the
bar in `:make`'s argument, decide whether hjkl follows the pinned oracle (minor
change to the rule table's rows and test, C9a) or the local 0.13 behaviour, and
record the answer here in the plan or topic doc.
