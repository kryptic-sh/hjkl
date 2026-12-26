# Backward-compatibility leftovers

2026-12-26

Before 1.0 hjkl keeps nothing for compatibility (the owner), but some code says
it exists for that. Found by searching comments; whether each is still used was
not checked:

- `hjkl-bonsai` `runtime/xdg.rs`, a re-export of `hjkl_xdg`;
- the "legacy sanitizer" in `hjkl-bonsai` `query_sanitize.rs`;
- the `Window` re-export in `apps/hjkl` `app/window.rs`;
- the all-length margin mapped to `LengthSet` in `hjkl-css` `lib.rs`;
- the default-on feature in `hjkl-editor`'s `Cargo.toml`.

For each: delete it and move its callers, or reword the comment where it has a
use today. Check the sibling repositories for callers first.
