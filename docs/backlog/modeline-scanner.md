# Two modeline scanners that differ

2026-08-22

`hjkl-lang` and `hjkl-app` each scan modelines, and they diverge from each other
and from nvim 0.12.4 (`Vim:`, abbreviated `se`, Space/Tab marker boundaries,
colon termination, `nomodeline` stopping later overlays). One dependency-free
scanner in `hjkl-lang` needs the new workspace edge `hjkl-app` -> `hjkl-lang`,
which needs approval.

Options: one scanner behind the new edge, or two that are each fixed.

Recommendation (not an answer): add the edge: `hjkl-app` already builds
`hjkl-lang` through `hjkl-engine`, so nothing new is compiled.
