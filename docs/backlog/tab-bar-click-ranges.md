# Tab-bar clicks ignore the filetype icon

2026-12-12

With `tabline_icons` on, `hjkl-tabs-tui` draws an icon before each label, but
`tab_x_ranges` and `tabs_total_width` in `apps/hjkl/src/app/mouse.rs` rebuild
labels without it, so click targets are off by its width (read, not run). Plan
07's A-slices touch this code only to remove a duplicate.
