# `:normal` and macros decode key notation

2026-10-19

`normal_handler` (`hjkl-ex`) and macro replay run their text through
`decode_macro`, so `:normal A!<Esc>` ends with Escape where nvim inserts the
text `<Esc>`. It follows from storing macros as notation text (`encode_macro`):
`qq/g<CR>q"qp` pastes `/g<CR>` where nvim pastes `/g` and a carriage return, and
a register yanked from a buffer and replayed is decoded too (not measured).
Changing it means deciding how a recorded macro is stored.

Options: keep storing notation, or store raw keys.

Recommendation (not an answer): keep the notation: a raw carriage return in a
register would split the line when pasted, as the rope reads `\r` as a line
break.
