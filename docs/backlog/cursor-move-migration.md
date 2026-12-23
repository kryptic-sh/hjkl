# Migrate cursor writes to `Editor::move_cursor`

2026-07-30

`Move` (`hjkl-engine` `cursor_move.rs`) makes each cursor move say what it does
to curswant, and the debug check in `hjkl-vim` `curswant.rs` catches plain
motions that break it. The engine's motions and `hjkl-vim`'s motion dispatch use
it. Left:

1. `hjkl-vim`'s insert, command, bridge, visual and operator paths, about a
   hundred `buf_set_cursor_rc` writes. Start with insert, then visual yank, then
   operators and edits, widening the check after each class is clean: it does
   not look at those classes, so nothing else tells a right `Move` from a
   mechanical `Raw`.
2. `apps/hjkl`'s cursor writes.
3. Make the raw primitives crate-private, remove the public `set_sticky_col`,
   reduce `apply_sticky_col` to the vertical clamp.
4. Report counts per `Move` variant and justify every `Raw`; corpus and PTY
   tests unchanged.
