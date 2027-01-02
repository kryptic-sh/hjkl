# Clicks in the top bar and the picker miss what is drawn

2027-01-02

Read from the code, not run. The hit test (`app/mouse/hit.rs`) works the layout
out again instead of using what was drawn:

- It takes the width of the widest window, where the top bar spans the terminal.
  With a split or the explorer open, a click on a buffer can hit a tab or its
  close button.
- It ignores the filetype icon
  ([tab-bar-click-ranges](tab-bar-click-ranges.md)), and tabs hidden behind `<`
  and `>`.
- When the list of buffers ends in `…`, the tabs are drawn one column to the
  right, and the last cell is cut off.
- The picker is drawn over the whole buffer area, but its clicks are measured
  from the focused window.

Parked on branch `mouse-zones`, on top of `ac22-render-mouse`: one calculation
for both. `hjkl_tabs_tui::build_line_with` reports the columns of each tab, and
`top_bar_line` and `picker_rows` are shared with the hit test. Never compiled or
reviewed. Left to do: check that the tests cover a split, the explorer, a cut
list and wide characters; a patch that turns them red; the changelogs; a review;
closing the item on the icon.
