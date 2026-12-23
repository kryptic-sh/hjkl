# `bufnr('pattern')` over RPC matches substrings

2026-08-29

`nvim_buffer_id_for_name` matches a name by `contains`, where nvim treats the
argument as a pattern. Matching vim needs pattern semantics there.
