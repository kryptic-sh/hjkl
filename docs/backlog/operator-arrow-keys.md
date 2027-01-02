# An operator does not take an arrow key as its motion

2027-01-02

`d<Right>` moves the cursor and leaves the operator pending, so a following `w`
runs `dw`; neovim deletes a character. Read from the code, not run.

`take_pending_state_key` has no `VimKey` for an arrow, so the key never reaches
the reducer: it returns `false`, the keymaps are skipped because a chord is
pending, and the engine moves the cursor.

To fix: give the pending chord the arrow keys (and `<Home>`, `<End>` and the
like) as motions, and check against neovim what each other pending chord does
with them.
