# Status line: diagnostic colours, and names that are not UTF-8

2027-01-02

Read from the code, not run.

- The diagnostic count ignores the theme: `app_status_theme` sets no `diag_*`
  colour of `StatusTheme`, so its fixed RGB defaults apply. They differ from
  `diag_severity_fg` in `render/annotations.rs`, which colours the text: an info
  is blue in one and green in the other. The app's theme has no keys for them.
  Comments in `hjkl-statusline` say that the defaults adapt to the palette of
  the terminal, which they do not.
- A file whose name is not UTF-8 shows as `[No Name]` in the status line and in
  the prompt for a swap file (`to_str()`). The same fallback is in
  `render/top_bar.rs`, `app/mouse/hit.rs`, `app/picker_glue/mod.rs` and
  `app/ex_dispatch/tabs.rs`: check each. The mouse areas have to measure what
  the bar draws.
- `name_width` counts the blocks beside the name in characters, where
  `Bar::layout` counts columns. A wide character in one of them, such as a
  language name, makes the bar too long.
