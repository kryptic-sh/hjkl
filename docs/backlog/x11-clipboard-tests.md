# X11 clipboard tests fail on desktops and leak processes

2026-11-10

All in `hjkl-clipboard` `x11_thread.rs`:

- The tests use the real X server and clipboard, so a clipboard manager can win
  the race: nine failed locally on 2026-12-13 while CI passed the same commit.
- `ensure_xvfb` starts `Xvfb` on the fixed display `:98` into a static that is
  never dropped, so it outlives the run, and a later run silently uses it.
  `xclip -i` owners survive too. A leaked helper holds a `gatr job`'s lock.
- `xvfb_connection_and_atoms` failed once on a loaded machine.

Directions: a guard that kills `Xvfb`, `-displayfd` for a free display, reaping
the `xclip` owners, closing inherited descriptors in helpers.
