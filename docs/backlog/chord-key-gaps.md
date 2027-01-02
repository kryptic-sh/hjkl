# Keys a pending chord cancels or mishandles where neovim acts

2027-01-02

Probed on neovim 0.13.0. A pending chord cancels on these, dropping the count
and register:

- `<C-v>` and `<C-q>` (a literal, `r<C-v>065`) and `<C-k>` (a digraph) after
  `r`, `f` and `t`. Insert mode has neither, so they need building first.
- `r<C-e>` and `r<C-y>`, which copy from the line below and above.
- A forced motion type: `dv`, `dV`, `d<C-v>`.
- `z<CR>`, `d<C-End>`, `g<C-g>` (position info) and `g<C-h>` (Select mode).
- `r<C-Tab>`, which writes a tab.
- `d<C-S-Left>` (`db` there), `d<C-S-Right>` (`dw`) and `d<C-S-Home>` (`dgg`).
- Alt where a command is expected (`d<M-w>`): neovim cancels and then runs the
  letter as a new command, hjkl drops the key.

These act, but not as in neovim:

- `d<S-Space>` is `dw` there and `d<Space>` here.
- `d<S-BS>` is `db` there and `d<BS>` here. `d<C-BS>` is `dB` there and cancels.
- A legacy terminal sends `<C-\>` to `<C-_>` as Ctrl with `4` to `7`, and the
  kitty protocol sends `<C-4>` the same way, so `r<C-]>` on a legacy terminal
  writes `5`. `6` alone gives `<C-^>`, as neovim's does. Telling the two apart
  needs the key's encoding.
- `smarttab`: in an indent `r<Tab>` there takes `shiftwidth`, even with
  `noexpandtab`.

Nearby, read from the code and not run:

- A typed `<BS>` pops a level of the pending chord and `<C-c>` quits, where vim
  cancels. A recording keeps the popped `r` of `r<BS>` but not the `<BS>`, so a
  replay gives `r` the next key.
- A recording drops a key `hjkl_engine::Key` cannot hold (a function key), so a
  cancel made with one replays as a chord still pending.
- On Windows, left Ctrl with left Alt used as AltGr keeps both modifiers, so a
  character typed that way cancels a chord. Taking Ctrl with Alt as the bare
  character would make `<C-A-1>` a plain `1` everywhere.
