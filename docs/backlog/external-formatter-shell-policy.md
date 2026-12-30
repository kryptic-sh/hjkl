# The external formatter spawns without the shell policy

2026-12-30

`submit_external_format` (`apps/hjkl/src/app/mod.rs`) spawns the formatter via
`hjkl-mangler` with no `policy::shell_disabled()` check, so the
`=`/`==`/`=motion` key actions still run a subprocess in
`--embed`/`--nvim-api`/`--headless` sessions where shell-out is disabled. The
key-action path has no command table entry to carry a `Needs.shell` (C6).

Fix with C6 (route key actions through `run`) or funnel the spawn through the
same policy-checked process helper C5b adds for the ex commands.
