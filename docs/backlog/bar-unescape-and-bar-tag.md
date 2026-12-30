# `\|` is not unescaped in `:set`/`:map`, and `<Bar>` has no key tag

2026-12-30

The bar splitter keeps a bar preceded by `\` in the text (`split_commands` in
`crates/hjkl-ex/src/rules.rs`), but the command's own parser does not remove the
backslash, so `:set tags=a\|b` stores `a\|b` where vim stores `a|b`, and
`:map z a\|b` keeps the backslash in the right-hand side. hjkl-keymap also has
no `<Bar>` special tag (`crates/hjkl-keymap/src/chord.rs`), so
`:map x :w<Bar>q<CR>` errors as an unknown tag.

Fix: unescape `\|` in the `:set` token parser and the `:map` rhs parser, add
`<Bar>` to the key parser, and probe vim's `\\|` (two backslashes) case to match
the splitter's escape rule.
