# `+/pat` initial search compiles the raw pattern

2026-12-31

The `+/pat` startup search (`apps/hjkl/src/app/startup.rs`, around the
`regex::Regex::new(&pat)` call) compiles the pattern with plain `regex` and no
vim translation or case logic, so `\c`/`\C`, `\v`/`\V`, `\<`/`\>` and
`ignorecase`/`smartcase` are ignored on that path, unlike `/` in the app prompt
(`App::compile_search_pattern`) and the engine's `push_search_pattern`.

Fix: reuse `compile_search_pattern` (or the shared engine compile) for the
`+/pat` path and store the raw pattern for `n`; probe nvim for `+\cpat`, `+/\v…`
with `ignorecase`.
