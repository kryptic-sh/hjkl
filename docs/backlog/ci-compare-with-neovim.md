# CI compares the corpus with neovim only weekly

2026-09-16

`ci.yml` runs `hjkl-compat-oracle` against the recorded `expected_*` values;
only `cron.yml`'s `vim_compat` compares with neovim. A case with a wrong
expectation lands green: `visual_block_star_searches_selection_forward` was
committed on 2026-08-22 and failed in every weekly run until it was fixed.
Running the comparison in `ci.yml` costs a pinned neovim download and about 90 s
per run.

Options: compare on every run, or keep it weekly.

Recommendation (not an answer): compare in `ci.yml`, reusing `vim_compat`'s
pinned neovim: without it a wrong `expected_*` value passes until the weekly
run.
