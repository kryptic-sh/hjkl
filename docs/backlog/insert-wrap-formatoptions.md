# Auto-wrap and comment continuation are partial

2026-10-18

`auto_wrap_before` (`hjkl-vim` `insert_bridges.rs`) covers `'formatoptions'`
`t`, and comment leaders under `c` follow `comments`. Not ported: `'formatexpr'`
and the `l`, `b`, `1`, `2`, `w` flags (none in nvim's default `tcqj`). `r` / `o`
continuation still uses the per-filetype prefix list
(`comment_prefixes_for_lang`), not `comments`. The doc of `auto_wrap_before`
still says comment leaders are not ported.
