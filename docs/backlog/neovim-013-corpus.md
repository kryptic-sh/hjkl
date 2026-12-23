# Neovim 0.13 fails eight corpus tiers

2026-12-12

With nvim 0.13.0, `tier2_undo_redo`, `tier2_undo_tree`,
`tier2_round3_g1_undo_travel`, `tier2_round3_b1_visual_dot`, `tier2_dot_repeat`,
`tier2_fold_delete`, `tier2_visual` and `tier2_visual_block` fail locally, seen
as cursor-after-undo differences where hjkl matches the recorded value.
`cron.yml` pins 0.12.5, so CI does not see it. Only `tier2_undo_redo` was read
case by case.

Options: follow 0.13 (decide per case, update hjkl and raise the pin), or name
0.12.5 as the version the corpus targets.

Recommendation (not an answer): name 0.12.5, which `cron.yml` already pins,
until the other seven failure lists are read; then follow 0.13 as its own
change.
