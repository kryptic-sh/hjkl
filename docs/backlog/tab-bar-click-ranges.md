# Tab-bar clicks ignore the filetype icon

2026-12-12

With `tabline_icons` on, `hjkl-tabs-tui` draws an icon before each label, but
`tab_x_ranges` and `tabs_total_width` in `apps/hjkl/src/app/mouse/hit.rs`
rebuild labels without it, so click targets are off by its width (read, not
run). Slice I4g of [the refactor](../plan/refactor.md) joins the two label
copies; it does not add the icon.
