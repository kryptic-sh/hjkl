# Colour depth for the editor, on `capr`

2026-12-12

Asked by the owner. A `color` key (`auto|always|256|16|never`), with an env var
and a flag, through `capr`'s colour half (`ColorMode`, `map_colors` as a second
pass after `sanitize_glyphs` at the end of `render::frame`). What `never` does
to backgrounds and `REVERSED` is the app's call (`map_colors` docs).
