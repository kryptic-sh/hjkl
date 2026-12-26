# Decisions the kitty keyboard plan needs

2026-11-11

"Decisions needed" in [the kitty keyboard plan](../plan/kitty-keyboard.md):
deleting `hjkl-kitty`, and breaking the key types.

Options: delete the crate now or when gpur has moved; add the modifiers and keys
(a breaking change) or leave the key types as they are.

Recommendation (not an answer): keep `hjkl-kitty` until gpur moves to ttyr, as
gpur still calls it (`gpur/src/keys.rs`), and break the key types in one phase 6
release after telling tmxr, which asked to be told.
