# `=` without a filetype is not vim's C-indenting

2026-10-29

With no `'indentexpr'`, nvim's `=` falls back to `cindent`; hjkl's
`auto_indent_rows` is a bracket-depth heuristic. Measured against nvim 0.12.5
with `=G`: a continuation line, a trailing comma, an unclosed `(` and a
brace-less `if` indent differently, and the fuzzer keeps reporting it.

Matching means porting `cindent.c` with its `'cinoptions'` defaults, a large
project. Whether `=` on a buffer with no filetype should copy C-indenting at all
is the owner's call.

Options: port `cindent`, or keep the heuristic.

Recommendation (not an answer): keep the heuristic: the app already hands an `=`
range to the filetype's formatter when there is one, so porting `cindent` would
serve only the rest.
