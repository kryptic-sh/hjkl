# Search patterns do not support `\zs` and `\ze`

2026-08-05

The pattern translator has no handling for vim's match-boundary atoms `\zs` and
`\ze`, so they compile to something else or to nothing. rust-regex has no anchor
for them; the match bounds would have to be rewritten.
