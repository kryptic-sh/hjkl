//! Drawing the explorer's tree over its buffer text.

use super::pane::Pane;
use crate::app::App;
use hjkl_buffer::FoldIndex;
use ratatui::{
    Frame,
    buffer::Buffer,
    layout::Rect,
    style::Color,
};

// ── Explorer color constants ──────────────────────────────────────────────────

/// Git-status BACKGROUND colors for explorer filenames. The status is shown as
/// the name's background so the filetype/dir foreground color stays distinct
/// from the git state. The name text itself is repainted [`GIT_TEXT`] for
/// contrast against these mid-tone backgrounds.
const GIT_MODIFIED: Color = Color::Rgb(0xd7, 0x87, 0x5f);
const GIT_STAGED: Color = Color::Rgb(0x87, 0xaf, 0x5f);
const GIT_DELETED: Color = Color::Rgb(0xd7, 0x5f, 0x5f);
const GIT_UNTRACKED: Color = Color::Rgb(0x5f, 0xaf, 0xaf);

/// High-contrast text color painted over a git-status background so the
/// filename stays readable on any of the mid-tone status backgrounds.
const GIT_TEXT: Color = Color::Rgb(0x1c, 0x1c, 0x1c);

/// Convert an `Option<(u8,u8,u8)>` RGB triple to a ratatui `Color::Rgb`.
fn rgb(o: Option<(u8, u8, u8)>) -> Option<Color> {
    o.map(|(r, g, b)| Color::Rgb(r, g, b))
}

/// The explorer buffer's text-derived data, unless the raw text is shown.
pub(super) fn explorer_render_data(
    app: &mut App,
    slot_idx: usize,
    is_explorer_slot: bool,
) -> Option<crate::app::explorer::ExplorerRenderData> {
    // Explorer render data (whole-buffer text, per-row byte index, conceals,
    // parsed overlay tree) — shared by the conceal pass and the glyph/color
    // overlay in `paint_explorer`, and cached against the explorer buffer's
    // `dirty_gen` (P7): all four are whole-buffer passes that used to rerun on EVERY frame
    // the explorer was visible. `content_joined()` (not `as_string()`) so even
    // the rope→String copy hits the buffer's own per-`dirty_gen` cache.
    // Bound HERE — the cache lookup needs `&mut app`, so it must run before the
    // long-lived immutable `settings()` / `buffer_spans()` borrows
    // `render_window` takes. The returned handle is `Arc`-based and holds no
    // borrow of `app`.
    if is_explorer_slot && !app.debug_mode {
        let (buffer_id, dirty_gen, text) = {
            let s = &app.slots()[slot_idx];
            (
                s.buffer_id,
                s.buffer().dirty_gen(),
                s.buffer().content_joined(),
            )
        };
        let root = app.tabs[app.active_tab]
            .explorer
            .as_ref()
            .map(|ep| ep.tree.root.clone());
        Some(
            app.explorer_render_cache
                .get(buffer_id, dirty_gen, root.as_deref(), text),
        )
    } else {
        None
    }
}

/// Paint the tree's glyphs and colors over the text of the explorer window.
pub(super) fn paint_explorer(
    frame: &mut Frame,
    app: &App,
    pane: &Pane,
    explorer_render: Option<&crate::app::explorer::ExplorerRenderData>,
) {
    let Pane {
        win_id,
        slot_idx,
        is_focused,
        is_explorer: is_explorer_slot,
        area,
        ..
    } = *pane;
    let viewport_ref = &pane.viewport;
    let vp_top = viewport_ref.top_row;
    // ── Explorer devicon + git-status color overlay ───────────────────────
    //
    // Post-render cell walk applied only to the window matching the explorer
    // pane's win_id so multiple windows on the same buffer are not
    // double-painted.
    //
    // The buffer now contains only indentation spaces + bare names (no glyphs).
    // This pass does two things in one loop:
    //   1. PAINT GLYPHS — write the tree-guide, connector, and icon characters
    //      into the leading blank cells that `render_text` left empty.
    //   2. PAINT COLORS — repaint the icon cell with a devicon/dir RGB fg and
    //      every name cell with the git-status color (or devicon fg for clean).
    //
    // Column layout (depth-0 root / depth ≥ 1):
    //   depth 0 : col 0 = icon, col 1 = space, col 2.. = name
    //   depth ≥ 1:
    //     col i*2        (i in 0..branches.len()) = '│' or space  (guide)
    //     col i*2+1                                = space
    //     col (depth-1)*2   = '└' or '├'          (connector)
    //     col (depth-1)*2+1 = '╴'
    //     col depth*2       = icon
    //     col depth*2+1     = space
    //     col depth*2+2..   = name
    // `:debug` mode renders the explorer as its RAW buffer text (no glyph /
    // guide / git-color overlay) so the actual on-disk buffer contents are
    // visible for debugging.
    if is_explorer_slot
        && !app.debug_mode
        && let Some(ref pane) = app.tabs[app.active_tab].explorer
        && pane.win_id == win_id
        && let Some(ex_render) = explorer_render
    {
        let buf = frame.buffer_mut();
        let screen_top = area.y;
        let screen_height = area.height as usize;
        let top_col = viewport_ref.top_col as u16;

        // The viewport top row for this window (same variable as the BufferView uses).
        let vp_top_ex = vp_top;

        // Dim color used for tree guides and connectors.
        let guide_fg = app.theme.ui.indent_guide_fg;

        // Build the fold list + live buffer text once. The fold list MUST match
        // what `BufferView` rendered with: a FOCUSED window draws from the live
        // `buffer.folds()`, an UNFOCUSED one from its `window_folds` snapshot
        // (window-level folds). Reading the wrong source here desyncs the glyph
        // overlay from the drawn rows and garbles the tree.
        // Read from THIS window's own slot, not the first explorer-kind slot
        // anywhere: explorers are per-tab (#63 Phase 3), so a scan would
        // render one tab's tree against another tab's folds.
        let explorer_folds: Vec<hjkl_buffer::Fold> = {
            let b = app.slots()[slot_idx].buffer();
            if is_focused {
                b.folds()
            } else {
                app.window_folds
                    .get(&win_id)
                    .cloned()
                    .unwrap_or_else(|| b.folds())
            }
        };
        // Layout (icons, guides, depth) is derived from the LIVE buffer text —
        // NOT the last-reconciled `pane.tree.nodes` — so glyphs stay aligned
        // while the buffer is being edited (a mid-edit `o`/`O` shifts rows
        // before the Normal-mode reconcile rebuilds the tree). `None` slots are
        // blank lines (e.g. a fresh open-line awaiting a name). Parsed once per
        // `dirty_gen` (P7) rather than once per frame; the parse is a pure
        // function of the buffer text plus the tree root, both of which are the
        // cache key.
        let overlay_nodes = &ex_render.overlay_nodes;

        // Git status follows the PATH, not the row: resolve each row's color
        // from the reconciled tree's status map (which carries rollup + the
        // dirty-buffer overlay). New / renamed paths absent from the map render
        // clean until the next reconcile. Maintained by `ExplorerTree` at each
        // rebuild / retag — the tree's git state only changes on reconcile, so
        // the map is not re-derived from `nodes` per frame.
        let git_map = &pane.tree.git_map;

        // Walk doc rows starting at vp_top, skipping hidden rows, collecting
        // up to `screen_height` visible rows — mirroring BufferView's render
        // loop (crates/hjkl-buffer-tui/src/render/mod.rs) which skips
        // rows where any fold f.hides(row).
        // One merged-interval index for the whole walk: each per-row
        // "is this doc row hidden" query is O(log F) instead of a linear
        // scan of the fold list per row.
        let explorer_fold_index = FoldIndex::new(&explorer_folds);
        let total_nodes = overlay_nodes.len();
        let mut doc_row = vp_top_ex;
        let mut screen_row_idx: usize = 0;

        while doc_row < total_nodes && screen_row_idx < screen_height {
            // Skip rows hidden by a closed fold.
            if explorer_fold_index.hides_row(doc_row) {
                doc_row += 1;
                continue;
            }

            let buf_row = doc_row;
            let screen_row = screen_top + screen_row_idx as u16;
            if screen_row >= screen_top + area.height {
                break;
            }
            screen_row_idx += 1;
            doc_row += 1;

            let Some(node) = overlay_nodes.get(buf_row).and_then(|o| o.as_ref()) else {
                continue;
            };
            // Git status by path (overlay parse leaves `node.git` = None).
            let node_git = git_map.get(node.path.as_path()).copied();

            let row = TreeRow {
                screen_row,
                area,
                top_col,
            };

            paint_tree_glyphs(buf, app, node, guide_fg, row);
            let line = ex_render.line(buf_row);
            paint_name_colors(buf, app, node, node_git, line, row);
        }
    }
}

/// The screen cells of one row of the tree.
#[derive(Clone, Copy)]
struct TreeRow {
    screen_row: u16,
    area: Rect,
    top_col: u16,
}

impl TreeRow {
    /// The explorer buffer CAN scroll horizontally (e.g. `$` past the dock
    /// width). BufferView paints the text shifted left by `top_col`, so this
    /// glyph/icon/name overlay must shift by the same amount or it lands on
    /// cells the scrolled text no longer occupies. Virtual (unscrolled)
    /// column → on-screen column; `None` when scrolled off the left edge.
    fn screen_x(self, virtual_col: u16) -> Option<u16> {
        virtual_col.checked_sub(self.top_col)
    }
}

/// Write the guides, the connector and the icon into the row's blank cells.
fn paint_tree_glyphs(
    buf: &mut Buffer,
    app: &App,
    node: &crate::app::explorer::ExplorerNode,
    guide_fg: Color,
    row: TreeRow,
) {
    let TreeRow {
        screen_row, area, ..
    } = row;
    let screen_x = |virtual_col| row.screen_x(virtual_col);
    // Explorer is gutterless: text starts at area.x (sign_w=fold_w=num_gw=0).
    let text_x = area.x;
    let right = area.x + area.width;

    // Drive the dir open/closed icon from the tree's `expanded` set. The
    // lazy explorer has no buffer folds — a collapsed dir's children are
    // simply absent — so the icon reads expansion state directly.
    let is_expanded = app.tabs[app.active_tab]
        .explorer
        .as_ref()
        .is_some_and(|ep| ep.tree.is_expanded(node.path.as_path()));

    // Icon character for this node.
    let icon_ch = if node.is_dir {
        hjkl_icons::dir_icon_for_path(&node.path, is_expanded, app.icon_mode)
    } else {
        hjkl_icons::file_icon_for_path(&node.path, app.icon_mode)
    };

    if node.depth == 0 {
        // Root: icon at col 0, space at col 1.
        if let Some(icon_abs) = screen_x(text_x)
            && icon_abs < right
            && let Some(cell) = buf.cell_mut((icon_abs, screen_row))
        {
            cell.set_symbol(&icon_ch.to_string());
        }
        // col 1 is already space from the buffer — nothing to write.
    } else {
        // Guide columns: for each ancestor level.
        for (i, &has_sibling) in node.branches.iter().enumerate() {
            let Some(col) = screen_x(text_x + (i as u16) * 2) else {
                continue;
            };
            if col < right
                && let Some(cell) = buf.cell_mut((col, screen_row))
            {
                let sym = if has_sibling { "│" } else { " " };
                cell.set_symbol(sym);
                cell.set_fg(guide_fg);
            }
            // col+1 stays space — leave it.
        }

        // Connector: at col (depth-1)*2 and (depth-1)*2+1.
        if let Some(connector_col) = screen_x(text_x + (node.branches.len() as u16) * 2)
            && connector_col < right
            && let Some(cell) = buf.cell_mut((connector_col, screen_row))
        {
            let sym = if node.is_last { "└" } else { "├" };
            cell.set_symbol(sym);
            cell.set_fg(guide_fg);
        }
        if let Some(connector_col2) = screen_x(text_x + (node.branches.len() as u16) * 2 + 1)
            && connector_col2 < right
            && let Some(cell) = buf.cell_mut((connector_col2, screen_row))
        {
            cell.set_symbol("╴");
            cell.set_fg(guide_fg);
        }

        // Icon: at col depth*2 (= name_col - 2).
        if let Some(icon_abs) = screen_x(text_x + node.depth as u16 * 2)
            && icon_abs < right
            && let Some(cell) = buf.cell_mut((icon_abs, screen_row))
        {
            cell.set_symbol(&icon_ch.to_string());
        }
        // col depth*2+1 is the space between icon and name — leave it.
    }
}

/// Color the row's icon and name, the name's background by its git status.
fn paint_name_colors(
    buf: &mut Buffer,
    app: &App,
    node: &crate::app::explorer::ExplorerNode,
    node_git: Option<hjkl_app::git::ExplorerGit>,
    line: Option<&str>,
    row: TreeRow,
) {
    let TreeRow {
        screen_row,
        area,
        top_col,
    } = row;
    let screen_x = |virtual_col| row.screen_x(virtual_col);
    let text_x = area.x;
    let right = area.x + area.width;
    // Compute icon and name screen-column offsets.
    // Layout (same as what render_text used to emit):
    //   depth-0 (root): icon(1) + space(1) + name(...)
    //   depth>0: branches*(2) + connector(2) + icon(1) + space(1) + name(...)
    let (icon_col, name_col) = if node.depth == 0 {
        (text_x, text_x + 2)
    } else {
        let guide_cols = node.branches.len() as u16 * 2;
        let icon_off = guide_cols + 2; // +2 for the connector (e.g. `├╴`)
        (text_x + icon_off, text_x + icon_off + 2)
    };

    // Icon color: devicon per-filetype or folder blue. Falls back to the
    // theme text color so the icon ALWAYS gets a definite fg — otherwise
    // a colorless devicon (e.g. a generic file) would inherit whatever
    // the cursorline painted underneath, making the icon change color
    // depending on which row the cursor sits on.
    let icon_color = if node.is_dir {
        let name = node.path.file_name().and_then(|n| n.to_str());
        rgb(hjkl_icons::dir_color(name))
    } else {
        rgb(hjkl_icons::file_color_for_path(&node.path))
    }
    .unwrap_or(app.theme.ui.text);

    // Git status → name BACKGROUND (so the filetype/dir foreground stays
    // distinct). Clean nodes keep their devicon/dir foreground and the
    // normal background.
    let git_bg = match node_git {
        Some(hjkl_app::git::ExplorerGit::Modified) => Some(GIT_MODIFIED),
        Some(hjkl_app::git::ExplorerGit::Staged) => Some(GIT_STAGED),
        Some(hjkl_app::git::ExplorerGit::Deleted) => Some(GIT_DELETED),
        Some(hjkl_app::git::ExplorerGit::Untracked) => Some(GIT_UNTRACKED),
        None => None,
    };
    // Foreground for the name when clean: devicon (files) / folder (dirs),
    // falling back to the theme text color.
    let clean_name_fg = if node.is_dir {
        rgb(hjkl_icons::dir_color(
            node.path.file_name().and_then(|n| n.to_str()),
        ))
    } else {
        rgb(hjkl_icons::file_color_for_path(&node.path))
    }
    .unwrap_or(app.theme.ui.text);

    // Repaint the icon cell foreground (icon keeps its filetype/dir color
    // regardless of git state — the icon column never gets a git bg).
    // Always set a definite fg so the icon never inherits the
    // cursorline's foreground on the cursor row.
    if let Some(icon_col) = screen_x(icon_col)
        && icon_col < right
        && let Some(cell) = buf.cell_mut((icon_col, screen_row))
    {
        cell.set_fg(icon_color);
    }

    // Name span width = the ACTUAL displayed name on this row: the live
    // line text after the indent, up to the concealed `<US><id>` tail.
    // Deriving it from the buffer (not `path.file_name()`) keeps the
    // git-bg / clean-color highlight tight AND correct mid-edit when the
    // typed name contains a `/` (e.g. `somedir/test.txt`) — there
    // `file_name()` would be `test.txt` and only cover part of the name,
    // leaving the rest mis-colored. The trailing `/` on a dir name is
    // part of the line text, so it's counted naturally.
    let indent_chars = name_col.saturating_sub(text_x) as usize;
    let name_len = line.map_or(0, |line| {
        line.chars()
            .skip(indent_chars)
            .take_while(|&c| c != '\u{1F}')
            .count() as u16
    });
    // The name spans virtual columns [name_col, name_col + name_len);
    // the visible window (after horizontal scroll) is
    // [top_col, top_col + area.width). Color their intersection, shifted
    // left onto the screen by `top_col`.
    let name_hi = name_col
        .saturating_add(name_len)
        .min(top_col.saturating_add(area.width));
    let name_lo = name_col.max(top_col);

    // Repaint name cells.
    for virtual_col in name_lo..name_hi {
        let col = virtual_col - top_col;
        if let Some(cell) = buf.cell_mut((col, screen_row)) {
            match git_bg {
                Some(bg) => {
                    cell.set_bg(bg);
                    cell.set_fg(GIT_TEXT);
                }
                None => {
                    cell.set_fg(clean_name_fg);
                }
            }
        }
    }
}
