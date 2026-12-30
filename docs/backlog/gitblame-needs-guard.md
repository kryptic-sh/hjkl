# `:GitBlame`'s unreadable-name guard is not a table need

2026-12-30

`:GitBlame`'s `refuse_unreadable_name` check only fires when the command is
turning blame on (`command_table/host.rs`, `git_hunks.rs`); on the disable path
it must not refuse. `Needs.file` in C5a is unconditional, so `:GitBlame` stays
`Needs::NONE` and keeps its guard in the handler.

Decide in C5b whether a conditional need (or moving the name check into the
handler's toggle branch with a declared file need) fits the table.
