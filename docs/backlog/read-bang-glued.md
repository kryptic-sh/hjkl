# Glued `:r!cmd` and `:read!cmd` are rejected

2026-12-31

Vim accepts `:r!echo hi` and `:read!cmd` (read command output below the cursor);
hjkl only accepts `:r !cmd` with a space. `hjkl_ex::bar_rule` already keeps the
bar in `read!`/`r!` (`crates/hjkl-ex/src/rules.rs`), but the `hjkl-ex` registry
has no `read!`/`r!` entry, so the glued spelling reports E492 (C9b's expanded
word for it is `:r! ls`).

Fix: add the `read!`/`r!` names to the registry as shell-read aliases of
`read !`, with tests next to the existing `:r !cmd` ones, against an nvim probe.
