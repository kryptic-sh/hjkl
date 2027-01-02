//! The bottom-dock window that shows a list.

use hjkl_engine_tui::EditorRatatuiExt;
use hjkl_quickfix::{
    QfEntry,
    QfList,
};
use ratatui::style::Style as RStyle;

use super::QfWhich;

impl crate::app::App {
    /// `true` while the bottom dock is showing the quickfix list (#63 Phase
    /// B). Derived from `bottom_dock`'s kind rather than a separately-tracked
    /// bool — the dock's presence/kind now IS the "list is shown" state, so
    /// there's nothing left to go stale against it.
    pub(crate) fn quickfix_open(&self) -> bool {
        self.bottom_dock()
            .is_some_and(|d| d.kind == crate::app::dock::DockKind::Quickfix)
    }

    /// `true` while the bottom dock is showing the location list. Twin of
    /// [`Self::quickfix_open`].
    pub(crate) fn loclist_open(&self) -> bool {
        self.bottom_dock()
            .is_some_and(|d| d.kind == crate::app::dock::DockKind::Loclist)
    }

    /// Open (or close) the bottom dock showing list `w` (#63 Phase B).
    ///
    /// `open = true`: install the dock if it doesn't exist yet, or — if it's
    /// currently showing the OTHER list — reuse the same window/slot and just
    /// retarget which list it displays (vim shows one quickfix-style window
    /// at a time in practice; this mirrors that instead of stacking two
    /// docks). Either way the buffer is rebuilt from the current list content
    /// and the dock receives focus, matching vim's `:copen`/`:lopen`.
    ///
    /// `open = false`: closes the dock, but ONLY if list `w` currently owns
    /// it — closing quickfix must not accidentally close a loclist dock a
    /// moment after `:lopen` reused it, and vice versa.
    pub(super) fn qf_set_open(&mut self, w: QfWhich, open: bool) {
        if open {
            self.open_bottom_dock_for(w);
        } else if self.qf_dock_shows(w) {
            self.close_bottom_dock();
        }
    }

    /// `true` when the bottom dock is currently showing list `w`.
    fn qf_dock_shows(&self, w: QfWhich) -> bool {
        match w {
            QfWhich::Quickfix => self.quickfix_open(),
            QfWhich::Location => self.loclist_open(),
        }
    }

    /// Install-or-reuse the bottom dock for list `w`, rebuild its buffer, and
    /// focus it. See [`Self::qf_set_open`] for the reuse contract.
    fn open_bottom_dock_for(&mut self, w: QfWhich) {
        let kind = w.dock_kind();
        self.sync_viewport_from_editor();
        // Reuse the ACTIVE TAB's dock when it already exists, retargeting
        // which list it shows; only a tab without one installs a new dock.
        let win_id = match self.bottom_dock().map(|d| (d.win_id, d.kind)) {
            Some((win_id, k)) => {
                if k != kind
                    && let Some(d) = self.tabs[self.active_tab].bottom_dock.as_mut()
                {
                    d.kind = kind;
                }
                win_id
            }
            None => self.new_qf_dock_slot(kind),
        };
        self.set_focused_window(win_id);
        self.reconcile_window_editors();
        self.sync_viewport_to_editor();
        self.qf_rebuild_dock_buffer(w);
    }

    /// Build a fresh scratch/readonly [`BufferSlot`](crate::app::BufferSlot) and
    /// install it as the bottom dock (#63 Phase B — mirrors
    /// `explorer::open_explorer`'s slot construction). Does NOT touch focus —
    /// [`Self::open_bottom_dock_for`] sequences that uniformly across the
    /// "already open" / "retarget" / "create" cases.
    fn new_qf_dock_slot(
        &mut self,
        kind: crate::app::dock::DockKind,
    ) -> crate::app::window::WindowId {
        use hjkl_buffer::View;
        use hjkl_engine::Settings;

        let buffer_id = self.next_buffer_id;
        self.next_buffer_id += 1;

        // Read-only, no filename, no line numbers/signs — matches vim's
        // quickfix-window presentation. `filetype = "qf"` mirrors vim's
        // `&filetype` for the quickfix buffer (ftplugins / statusline
        // detection can key off it later).
        //
        // BOTH `readonly` AND `modifiable = false` are set, matching vim's
        // real quickfix window exactly (`&readonly` + `&nomodifiable`):
        // `readonly` alone only gates `:w` (E45) in this engine —
        // `Editor::mutate_edit` explicitly does NOT check it (see its doc
        // comment) — so `modifiable = false` is what actually makes x/dd/i
        // no-ops here (`nomodifiable` silently refuses insert/replace entry
        // and swallows every edit funnel, per `vim::comment` /
        // `Editor::mutate_edit`). Unlike the explorer slot (intentionally
        // modifiable for oil.nvim-style renaming), the qf dock must reject
        // ALL edits — there's no fs-transaction path backing it.
        let settings = Settings {
            filetype: "qf".to_string(),
            number: false,
            relativenumber: false,
            signcolumn: hjkl_engine::types::SignColumnMode::No,
            cursorline: true,
            foldcolumn: 0,
            readonly: true,
            modifiable: false,
            ..Settings::default()
        };

        let slot = crate::app::BufferSlot {
            // Both `:copen` and `:lopen` land here; the slot is
            // `BufKind::Quickfix` either way (vim gives both windows
            // `buftype=quickfix`), so retargeting the dock between the two
            // lists never has to touch the slot. `kind` here is the ONLY
            // thing that keeps this scratch buffer out of `:ls` / `:bn` —
            // pre-Phase-4 it was inferred by scanning every tab's dock for
            // whichever slot its window pointed at.
            kind: crate::app::BufKind::Quickfix,
            features: crate::app::BufferFeatures {
                syntax: false,
                lsp: false,
                hover: false,
                end_of_buffer: false,
            },
            ..crate::app::BufferSlot::new(buffer_id, View::new(), settings)
        };
        self.slots.push(slot);
        let slot_idx = self.slots.len() - 1;
        self.install_bottom_dock(slot_idx, kind)
    }

    /// Rebuild the bottom dock's buffer text from list `w`'s current entries,
    /// one line per entry as `path:line:col message` (1-based row/col,
    /// matching what the user sees in the editor — `QfEntry::row`/`col` are
    /// stored 0-based; see [`qf_row_layouts`]). No-op
    /// when the dock isn't currently showing `w` (a stale rebuild call after
    /// the dock switched lists or closed).
    ///
    /// Called on every dock open/reuse AND on every list mutation while the
    /// dock is open (`:grep`/`:make`/`:cexpr`/.../`:colder`/`:cnewer` all
    /// route through here via `qf_set_open`/`qf_refresh_dock_if_open`) so the
    /// buffer never shows stale content. Bypasses the readonly guard directly
    /// (same pattern as `explorer::explorer_rebuild_buffer`) since this is a
    /// structural content reset, not a user edit.
    fn qf_rebuild_dock_buffer(&mut self, w: QfWhich) {
        let Some(dock) = self.bottom_dock() else {
            return;
        };
        if dock.kind != w.dock_kind() {
            return;
        }
        let win_id = dock.win_id;
        let Some(slot_idx) = self
            .windows
            .get(win_id)
            .and_then(|win| win.as_ref())
            .map(|win| win.slot)
        else {
            return;
        };

        let layouts = qf_row_layouts(self.qf_list(w));
        let text = layouts
            .iter()
            .map(|r| r.line.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        // Computed BEFORE the content mutation below: highlighting reads
        // `self.directory` / `self.preview_highlighters` / `self.theme`
        // (immutable), not the slot being rebuilt.
        let spans = self.qf_dock_spans(
            self.qf_list(w).entries(),
            &layouts,
            self.qf_list(w).search_pattern(),
        );

        self.slots[slot_idx].set_content(&text);
        self.slots[slot_idx].snapshot_saved();
        let _ = self.slots[slot_idx].take_content_edits();
        let _ = self.slots[slot_idx].take_content_reset();

        // Direct install into the dock's one window — no worker pipeline
        // can race this: `recompute_and_install` only ever touches the
        // FOCUSED slot, and every qf/loclist dock slot is created with
        // `features.syntax = false` (see `new_qf_dock_slot`), so even a
        // focused dock short-circuits there before it would install
        // anything. See the module doc for the full argument.
        if let Some(editor) = self.window_editors.get_mut(&win_id) {
            editor.install_ratatui_syntax_spans(&spans);
        }

        let cursor_row = self.qf_list(w).cursor();
        if let Some(editor) = self.window_editors.get_mut(&win_id) {
            editor.jump_cursor(cursor_row, 0);
        }
    }

    /// Build the dock's per-row ratatui-styled spans: the location column's
    /// `path` part in one theme color, its `:line:col` suffix in a dimmer
    /// one, and the whole message/code column dim too — only the search
    /// match (when any) gets a real color.
    ///
    /// When `pattern` is set (the list came from `:grep` — see
    /// `QfList::search_pattern`), each entry's message is scanned with the
    /// SAME shared scanner hlsearch uses
    /// ([`hjkl_buffer::search_match_ranges`]) and the match ranges are
    /// overlaid in the code column with the SAME
    /// [`search_match_style`](crate::theme::UiTheme::search_match_style)
    /// the in-buffer `/` highlight paints — so a `:grep` hit looks in the
    /// dock exactly like a `/` hit looks in the buffer. The overlay WINS
    /// over the dim code style on overlap (see [`overlay_search_ranges`]),
    /// mirroring the in-buffer layering where `paint_row` patches the
    /// search style AFTER the base style. Everything but the match stays
    /// dim — no tree-sitter syntax highlighting in the dock.
    pub(super) fn qf_dock_spans(
        &self,
        entries: &[QfEntry],
        layouts: &[QfRowLayout],
        pattern: Option<&str>,
    ) -> Vec<Vec<(usize, usize, RStyle)>> {
        let path_style = RStyle::default().fg(self.theme.ui.text);
        let dim_style = RStyle::default().fg(self.theme.ui.non_text);
        let search_re = pattern.and_then(compile_qf_search_regex);
        let search_style = self.theme.ui.search_match_style();

        entries
            .iter()
            .zip(layouts.iter())
            .map(|(entry, layout)| {
                let mut spans: Vec<(usize, usize, RStyle)> = Vec::with_capacity(3);
                if layout.path_end > 0 {
                    spans.push((0, layout.path_end, path_style));
                }
                if layout.loc_end > layout.path_end {
                    spans.push((layout.path_end, layout.loc_end, dim_style));
                }
                if !entry.message.is_empty() {
                    let code_end = layout.code_col_start + entry.message.len();
                    spans.push((layout.code_col_start, code_end, dim_style));
                    if let Some(re) = &search_re {
                        let matches: Vec<(usize, usize)> =
                            hjkl_buffer::search_match_ranges(re, &entry.message)
                                .into_iter()
                                .map(|(s, e)| {
                                    (layout.code_col_start + s, layout.code_col_start + e)
                                })
                                .collect();
                        spans = overlay_search_ranges(spans, &matches, search_style);
                    }
                }
                spans
            })
            .collect()
    }

    /// If the bottom dock is currently showing list `w`, rebuild its buffer
    /// from the (just-mutated) list content. No-op — cheaply — otherwise.
    /// Used by list-population commands that don't go through
    /// `qf_set_open` (`:colder`/`:cnewer`, which never change open/closed
    /// state on their own).
    pub(super) fn qf_refresh_dock_if_open(&mut self, w: QfWhich) {
        if self.qf_dock_shows(w) {
            self.qf_rebuild_dock_buffer(w);
        }
    }

    /// Move the bottom dock's cursor to list `w`'s current entry row, when
    /// the dock is open and showing `w`. Called after `:cnext`/`:cprev`/etc.
    /// move the list cursor so the dock's highlighted row (the cursor line)
    /// stays in sync with which entry the editor jumped to.
    pub(super) fn qf_sync_dock_cursor(&mut self, w: QfWhich) {
        let Some(dock) = self.bottom_dock() else {
            return;
        };
        if dock.kind != w.dock_kind() {
            return;
        }
        let win_id = dock.win_id;
        let row = self.qf_list(w).cursor();
        if let Some(editor) = self.window_editors.get_mut(&win_id) {
            editor.jump_cursor(row, 0);
        }
    }

    /// `<CR>` in the bottom dock (#63 Phase B): jump to the entry under the
    /// dock's cursor. The dock buffer is 1:1 with the list's entries (row `i`
    /// ↔ `entries()[i]`, built that way by `qf_rebuild_dock_buffer`), so the
    /// dock's own cursor row IS the target entry index — no separate
    /// row→entry mapping needed.
    ///
    /// Routes the file open through [`Self::focus_editor_window_for_open`]
    /// FIRST so the jump lands in a REGULAR window, never back into the
    /// (readonly) dock itself — matching vim: the quickfix window is never
    /// the target of the file it opens.
    pub(crate) fn qf_dock_jump_at_cursor(&mut self) {
        let Some(dock) = self.bottom_dock() else {
            return;
        };
        let w = match dock.kind {
            crate::app::dock::DockKind::Quickfix => QfWhich::Quickfix,
            crate::app::dock::DockKind::Loclist => QfWhich::Location,
            // The bottom dock never hosts the explorer.
            crate::app::dock::DockKind::Explorer => return,
        };
        let win_id = dock.win_id;
        let row = self.window_cursor(win_id).0;
        if row < self.qf_list(w).len() {
            self.qf_list_mut(w).set_cursor(row);
        }
        self.focus_editor_window_for_open();
        self.qf_jump_to_current(w);
    }
}

// ── helpers ─────────────────────────────────────────────────────────────────

/// One dock buffer row's rendered text plus the byte offsets
/// [`App::qf_dock_spans`] needs to lay styled spans over it. Computed once
/// per rebuild by [`qf_row_layouts`] and shared by both the plain-text
/// formatter and the span builder so the two can never drift out of
/// alignment with each other.
pub(super) struct QfRowLayout {
    /// The full rendered line: `{path}:{line}:{col} {message}`.
    line: String,
    /// Byte offset where the `path` part of the location column ends
    /// (`[0, path_end)` is the path).
    path_end: usize,
    /// Byte offset where the `path:line:col` location column ends —
    /// `[path_end, loc_end)` is the `:line:col` suffix.
    loc_end: usize,
    /// Byte offset where the message/code column starts, i.e. right after
    /// the single space that follows the location column.
    code_col_start: usize,
}

/// Compute one [`QfRowLayout`] per entry in `list`: render each entry as
/// `path:line:col message` — the `path:line:col` location column
/// (colon-joined, the grep/compiler convention) then a single space then
/// the message. No alignment padding, no separator glyph. Row/col are
/// rendered 1-based (`QfEntry::row`/`col` are stored 0-based, see the doc on
/// [`hjkl_quickfix::QfEntry`]).
///
/// Entries with an empty path (current-buffer entries, e.g. from `:cexpr`
/// with no `%f`) render as `[No Name]:line:col` so every line stays
/// non-ambiguous and non-empty.
pub(super) fn qf_row_layouts(list: &QfList) -> Vec<QfRowLayout> {
    list.entries()
        .iter()
        .map(|e| {
            let path = if e.path.as_os_str().is_empty() {
                "[No Name]".to_string()
            } else {
                e.path.display().to_string()
            };
            let loc = format!("{path}:{}:{}", e.row + 1, e.col + 1);
            let path_end = path.len();
            let loc_end = loc.len();
            let code_col_start = loc_end + 1; // the single separating space
            let line = format!("{loc} {}", e.message);
            QfRowLayout {
                line,
                path_end,
                loc_end,
                code_col_start,
            }
        })
        .collect()
}

/// Compile a stored quickfix search pattern (`QfList::search_pattern`) for
/// the dock's match overlay.
///
/// The pattern is used VERBATIM as Rust `regex` syntax: ripgrep's default
/// engine IS the Rust regex crate, so for the primary `:grep` backend
/// (`rg`) this compiles exactly what matched. Smart-case mirrors the
/// `--smart-case` flag `qf_run_grep` passes to rg — case-insensitive unless
/// the pattern contains an uppercase letter. Patterns the Rust engine
/// rejects (e.g. BRE-only syntax fed to the plain-`grep` fallback backend)
/// return `None` and simply disable the overlay — formatting and syntax
/// highlighting are unaffected.
pub(super) fn compile_qf_search_regex(pat: &str) -> Option<regex::Regex> {
    regex::RegexBuilder::new(pat)
        .case_insensitive(!pat.chars().any(|c| c.is_uppercase()))
        .build()
        .ok()
}

/// Merge search-match `overlay` ranges into a row's span list with the
/// overlay style WINNING wherever they overlap an existing span.
///
/// This is the span-level equivalent of the in-buffer hlsearch layering:
/// `BufferView::paint_row` resolves the syntax span style first and then
/// patches the search style over it, and since
/// [`search_match_style`](crate::theme::UiTheme::search_match_style) sets
/// both fg AND bg, the search style fully replaces the syntax colors within
/// a match. Here the dock's overlay travels through the same styled-spans
/// channel as the syntax spans, so precedence must be made structural
/// instead: every existing span is SPLIT around the overlay ranges (the
/// overlapped slices are dropped) and one span per overlay range is
/// appended, yielding a list where the overlay style is the only style
/// present inside a match. `overlay` must be sorted and non-overlapping —
/// which [`hjkl_buffer::search_match_ranges`]'s output (regex `find_iter`
/// order) always is.
pub(super) fn overlay_search_ranges(
    spans: Vec<(usize, usize, RStyle)>,
    overlay: &[(usize, usize)],
    style: RStyle,
) -> Vec<(usize, usize, RStyle)> {
    if overlay.is_empty() {
        return spans;
    }
    let mut out: Vec<(usize, usize, RStyle)> = Vec::with_capacity(spans.len() + overlay.len());
    for (start, end, st) in spans {
        // Subtract every overlay range from [start, end), keeping the
        // uncovered slices.
        let mut cur = start;
        for &(os, oe) in overlay {
            if oe <= cur {
                continue;
            }
            if os >= end {
                break;
            }
            if os > cur {
                out.push((cur, os, st));
            }
            cur = cur.max(oe);
            if cur >= end {
                break;
            }
        }
        if cur < end {
            out.push((cur, end, st));
        }
    }
    for &(os, oe) in overlay {
        if oe > os {
            out.push((os, oe, style));
        }
    }
    out.sort_by_key(|&(s, _, _)| s);
    out
}

/// Render list `list`'s entries into the bottom dock's buffer text, one line
/// per entry — see [`qf_row_layouts`] for the format. Plain-text-only
/// convenience wrapper around it (used directly by unit tests that only
/// care about the rendered text, not the span layout).
#[cfg(test)]
pub(super) fn qf_format_list(list: &QfList) -> String {
    qf_row_layouts(list)
        .into_iter()
        .map(|r| r.line)
        .collect::<Vec<_>>()
        .join("\n")
}
