# `:lopen` on an empty location list prints an info, not E776

2026-12-30

Since `:lopen` routes to the `hjkl-ex` location-list handler, an empty location
list reports the info `location list is empty` (`app/quickfix/mod.rs`) where vim
raises `E776: No location list`. The message comes from the published `hjkl-ex`
handler, so changing it touches that crate's behaviour too.

Decide whether hjkl-ex should return `ExEffect::Error("E776: No location list")`
for an empty list (and check headless/embed/oracle), or the app should map it.
