# Host `:set` options are not in the registry

2026-08-04

`mouse`, `endofline` and `explorer.open` are handled by string match before the
engine (`set_tokens`), so `:set all` and completion do not know them, and
`explorer.open` accepts only `=true`, `=false` and `?`.
