# Edges of mapping replay through the key route

2026-12-31

C8a feeds a mapping's right-hand side key by key through `App::feed_key` with
`Origin::Mapping`. Small divergences left:

- A count-prefixed chord in the rhs (`nnoremap x 2gt`) skips the typed
  count-prefix buffering (`key_route.rs` runs it only for `Typed`), so app-level
  count-aware bindings do not receive the count.
- A mapping that leaves the command line open (`nmap x :s/a/b` with no `<CR>`)
  keeps `command_prompt_origin = Mapping`; the typed `<CR>` that finishes the
  line is then not remembered in history or `@:`.
- A mapping can open a picker or overlay mid-rhs; non-typed keys skip the picker
  block, so the remaining rhs keys act on the buffer behind it.
- Recording inside a replay: an rhs that stops the recording (`q`) means the
  typed trigger key is never recorded; an rhs that stops and restarts one can
  have the new recording truncated to the entry length; an rhs that starts a
  recording (`qa`) records the remaining rhs keys.
- A mapping triggered by an RPC key (`nvim_input("Q")` for
  `nnoremap Q :s/a/b/c<CR>`) expands its rhs as `Origin::Mapping`, so it can
  open a prompt and answer it with the rest of the rhs; a direct `Origin::Rpc`
  command is refused. Decide whether an Rpc-triggered mapping should inherit
  non-prompting.

Fix each against an nvim probe when the area is next touched; tests belong with
`apps/hjkl/src/app/tests/keymap/runtime_maps.rs` and
`apps/hjkl/src/app/key_route.rs`.
