# RPC key input misses some key-notation tags

2026-12-31

`nvim_input`, `nvim_feedkeys` and `hjkl_input` decode their string with
`hjkl_engine::decode_macro`, which has a small tag table:
`nvim_input(":w<Enter>")` types `<Enter>` literally, though
`nvim_replace_termcodes` maps `<Enter>` and `<Return>` to `\r`. `decode_macro`
also yields `Char('\r')`/`Char('\n')`, which `feed_rpc_keys` normalises to
Enter.

Fix by adding the missing tags to `decode_macro` (or decoding RPC input through
the same table `replace_termcodes` uses), probing nvim for the tag list; tests
belong with `apps/hjkl/src/nvim_api/tests/keys_input.rs`.
