# Completion resolves every name even for an empty prefix

2026-12-30

`refresh_command_completion` (`apps/hjkl/src/app/prompt/completion.rs`) calls
`complete_command_meta_with_lookup` whenever the command field changes, even
when the typed command prefix is empty and its result is discarded on the next
line. That resolves every command name against the table, host registry and
`hjkl-ex` registry for nothing (~250 names per keystroke). Skip the meta call
for an empty prefix.
