# `\|` is not unescaped in `:set`/`:map`, and `<Bar>` has no key tag

2026-12-30

The bar splitter keeps a bar preceded by `\` in the text (`split_commands` in
`crates/hjkl-ex/src/rules.rs`), but the command's own parser does not remove the
backslash, so `:set tags=a\|b` stores `a\|b` where vim stores `a|b`, and
`:map z a\|b` keeps the backslash in the right-hand side. hjkl-keymap also has
no `<Bar>` special tag (`crates/hjkl-keymap/src/chord.rs`), so
`:map x :w<Bar>q<CR>` errors as an unknown tag.

Neovim takes `\|` as a literal bar in `:e` and `:map` and removes the backslash;
`:!` passes `\|` to the shell as typed. Its completion inserts a name's bar as
`\|`. hjkl has no such escape, so completion and Tab offer no name that holds a
bar (`hjkl_ex::fits_command_line`) until it does. The unescape belongs after the
command word only, never in the range, and leaves out `:s`, `:g`, `:normal` and
`:!`. `nvim_set_keymap` takes a bar as it is and needs no escape.

Fix: unescape `\|` once on the typed line, before the command's own parser sees
it, so that `:e`, `:set` and `:map` get it and `App::run_map_line` does not. Add
`<Bar>` to the key parser, and probe vim's `\\|` (two backslashes) case to match
the splitter's escape rule.
