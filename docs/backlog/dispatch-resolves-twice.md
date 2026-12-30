# Dispatch canonicalises through `hjkl-ex` twice

2026-12-30

`dispatch_ex_inner` builds `hjkl_ex::default_registry::<TuiHost>()` twice per
command (once for `%` expansion, once to canonicalise the first word) before
calling `command_table::lookup`, and a third time in the fallthrough. Completion
resolves table-first through `command_table::resolve`. The two orders agree
today only because the table mirrors the registry's spelling, aliases and
`min_prefix` for every shared name; once the table owns more entries (C4b) or
the registry loses the app's names (C7), dispatch should resolve through
`resolve` (or derive the canonical name from the table) so there is one order
and one registry build per command.
