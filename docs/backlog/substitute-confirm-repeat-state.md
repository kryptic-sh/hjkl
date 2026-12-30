# A refused `:s///c` still updates the repeat state

2026-12-30

With C6c, `:s/a/b/c` from an origin that cannot prompt (Script, Internal, Rpc,
Mapping) refuses with an error and leaves the buffer unchanged. The `hjkl-ex`
handler sets the `:s` repeat state (`editor.set_last_substitute`) before it
returns `ExEffect::SubstituteConfirm`, so a refused confirm still replaces what
`@:`/`&`/`:&&` would repeat.

Decide whether a refusal should leave the repeat state alone (the `hjkl-ex`
handler would have to set it after the host accepts the prompt, or the host
would restore it on refusal).
