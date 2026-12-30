# Host command entries mix unrelated families in one file

2026-12-30

`apps/hjkl/src/app/command_table/host.rs` holds the 45 host commands that used
to be `ex_host_cmds.rs` in one 934-line file: tabs, windows and splits, buffer
navigation, git hunks, LSP actions, Anvil installs, theme and syntax,
notifications. It replaced a 1,635-line file, so it is not a regression, but it
has no single responsibility and crosses 1,000 lines with one more command.

Split it by family at the seam the command names already give (git, LSP, theme,
Anvil, window/tab/buffer) when the next command lands there, keeping `ENTRIES`
assembled from the per-family slices.
