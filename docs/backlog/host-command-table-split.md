# Host command entries mix unrelated families in one file

2026-12-30

`apps/hjkl/src/app/command_table/host.rs` holds the 45 host commands that used
to be `ex_host_cmds.rs` in one file (about 1,000 lines after the C5a
`spec_needs` helper): tabs, windows and splits, buffer navigation, git hunks,
LSP actions, Anvil installs, theme and syntax, notifications. It replaced a
1,635-line file, so it is not a regression, but it has no single responsibility
and sits at the 1,000-line mark.

Split it by family at the seam the command names already give (git, LSP, theme,
Anvil, window/tab/buffer) when the next command lands there, keeping `ENTRIES`
assembled from the per-family slices.
