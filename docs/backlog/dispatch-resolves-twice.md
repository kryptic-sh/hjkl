# Dispatch canonicalises through `hjkl-ex` twice

2026-12-30

`with_canonical_name` builds `hjkl_ex::default_registry::<TuiHost>()` to
canonicalise the first word before `command_table::lookup`, and
`run_registry_command` builds another in the fallthrough. Completion resolves
table-first through `command_table::resolve`. The two orders agree today only
because the table mirrors the registry's spelling, aliases and `min_prefix` for
every shared name; once the table owns more entries or the registry loses the
app's names, dispatch should resolve through `resolve` (or derive the canonical
name from the table) so there is one order and one registry build per command.
