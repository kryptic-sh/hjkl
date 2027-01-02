# A chord's second key loses its modifiers

2027-01-02

`take_pending_state_key` matches on the key code alone, so `Ctrl+x` steps the
pending chord as `x`. Neovim 0.13.0 against our code as read (not run here):

| Keys        | neovim                      | hjkl                |
| ----------- | --------------------------- | ------------------- |
| `r<C-v>065` | inserts by character code   | replaces with `v`   |
| `f<C-x>`    | finds the control character | finds `x`           |
| `d<C-d>`    | does nothing                | deletes the line    |
| `"<C-r>p`   | pastes the unnamed register | pastes register `r` |
| `g<C-g>`    | shows position info         | runs `gg`           |

To fix: pass the modifiers to the reducer, or decide each chord's control keys
before the step, and probe neovim for the other pending chords.
