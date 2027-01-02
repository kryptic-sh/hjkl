//! What the mouse does: clicks, drags, the wheel and hovering.

use hjkl_engine::VimMode;
use hjkl_vim::VimEditorExt;

use crate::app::run::Command;
use crate::app::{
    App,
    Origin,
};
use crate::keymap_actions::AppAction;

/// Outcome returned by [`App::handle_mouse`].
pub enum MouseOutcome {
    /// Continue the event loop.
    Continue,
    /// Fall through (no explicit `continue` needed but loop iterates).
    FallThrough,
}

impl App {
    /// Handle a single mouse event. Returns a [`MouseOutcome`] indicating
    /// whether the loop should `continue` or fall through.
    pub(crate) fn handle_mouse(&mut self, me: ttyr::event::MouseEvent) -> MouseOutcome {
        use ttyr::event::{
            MouseButton,
            MouseEventKind,
        };
        // A pending prompt waits for a key answer, so the mouse is ignored: a
        // click must not switch buffers or tabs underneath it (a click during
        // `:s///c` once applied the session to another buffer) or act as its
        // answer. The info popup has no mouse handling, so a click is ignored
        // while it is up too. The picker (below) and the context menu keep
        // their own mouse handling, since a click is how they are used.
        if self.prompt_is_open()
            || self.confirming_substitute.is_some()
            || self.pending_disk_change.is_some()
            || self.pending_recovery.is_some()
            || self.explorer_git_discard_confirm.is_some()
            || self.info_popup.is_some()
        {
            return MouseOutcome::Continue;
        }
        // Picker is exclusive: mirrors `mouse::hit_test_zone`'s "Picker
        // exclusive" resolution order (see its doc comment) — nothing else
        // (border-drag, explorer clicks, context menu, text drag/scroll)
        // should fire underneath the modal overlay. Previously the picker
        // was lumped into the blanket return above with a "Phase 8 will
        // handle mouse in overlays" comment, but Phase 8 WAS built (the
        // `Zone::PickerRow` right-click menu below, plus `hit_test_zone` /
        // `hit_test_picker_row` / `picker_overlay_rect` in mouse/hit.rs) — the
        // blanket return just made all of it unreachable.
        if self.picker.is_some() {
            return self.handle_picker_mouse(me);
        }
        // P11.3 — gate events by per-mode mouse flags.
        // Command-field overlay already handled above; here we gate
        // on the editor's vim mode for the remaining events.
        {
            let mode = self.active_editor().vim_mode();
            if !crate::app::mouse_enabled_for(mode, &self.mouse_flags) {
                return MouseOutcome::Continue;
            }
        }
        use ttyr::event::KeyModifiers;
        match me.kind {
            MouseEventKind::ScrollDown
            | MouseEventKind::ScrollUp
            | MouseEventKind::ScrollLeft
            | MouseEventKind::ScrollRight => self.wheel_scroll(me),
            MouseEventKind::Down(MouseButton::Left) => {
                use crate::app::mouse;

                self.dismiss_hover_popup_on_click();

                // ── Explorer mouse handling ───────────────────────
                // Click a tree row: focus the explorer, move the cursor there,
                // and activate it (toggle a dir / open-or-focus a file).
                // The search box is gone — the explorer is now a plain buffer
                // where `/` opens the normal incremental search.
                if let Some(win_id) = self.tabs[self.active_tab]
                    .explorer
                    .as_ref()
                    .map(|ep| ep.win_id)
                {
                    let rect = self
                        .windows
                        .get(win_id)
                        .and_then(|w| w.as_ref())
                        .and_then(|w| w.last_rect);
                    if let Some(rect) = rect {
                        let in_pane = me.column >= rect.x
                            && me.column < rect.x + rect.w
                            && me.row >= rect.y
                            && me.row < rect.y + rect.h;

                        // Tree-row click → move cursor there + activate. Resolve
                        // the doc row with the FOLD-AWARE `cell_to_doc` (a naive
                        // `top_row + screen_offset` ignores collapsed dirs, so a
                        // click below a closed fold lands on the wrong node). It
                        // also uses the window's own scroll origin, correct for
                        // the (usually unfocused) explorer pane.
                        if in_pane {
                            if let Some((doc_row, _)) =
                                mouse::cell_to_doc(self, win_id, me.column, me.row)
                            {
                                // Move the explorer window editor cursor to the
                                // clicked row (#151 Phase D), then activate: toggle
                                // a dir's fold or open/focus a file. Activation
                                // lands on the run seam, which settles for it.
                                self.set_explorer_window_cursor(doc_row, 0, None);
                                let _ = self.run_action(
                                    AppAction::ExplorerActivate,
                                    1,
                                    Origin::Internal,
                                );
                            }
                            return MouseOutcome::Continue;
                        }
                        // else: click outside the explorer pane → fall through.
                    }
                }

                // ── Phase 9: border-drag hit-test ─────────────────
                // Check BEFORE context-menu and window-click logic so
                // a border click never accidentally focuses a window.
                if let Some(hit) = mouse::hit_test_border(self, me.column, me.row) {
                    // Encode border position as a synthetic id for the
                    // double-click tracker. We use a large offset beyond
                    // real WindowIds to avoid collisions.
                    let synthetic_id: usize = usize::MAX
                        .wrapping_sub(hit.border_cell.0 as usize)
                        .wrapping_sub((hit.border_cell.1 as usize) << 16);
                    let count = self.mouse_click_tracker.register(synthetic_id, 0, 0);
                    if count == 2 && !hit.dock {
                        // Double-click → equalize all splits. Not meaningful
                        // for the dock border (no ratio to reset); a dock
                        // double-click is just a no-op single click below.
                        let _ = self.run_action(AppAction::EqualizeLayout, 1, Origin::Internal);
                    } else {
                        // Single click → begin drag.
                        let last_pos = match hit.orientation {
                            mouse::SplitOrientation::Vertical => me.column,
                            mouse::SplitOrientation::Horizontal => me.row,
                        };
                        self.border_drag = Some(crate::app::BorderDrag {
                            orientation: hit.orientation,
                            split_origin: hit.split_origin,
                            split_total: hit.split_total,
                            last_pos,
                            dock: hit.dock,
                        });
                    }
                    return MouseOutcome::Continue;
                }

                // ── Context-menu: click-inside → invoke / click-outside → dismiss
                if let Some(ref menu) = self.context_menu {
                    let screen_size = self.screen_rect();
                    let rect = crate::menu::bounding_rect(menu, screen_size);
                    let inside = me.column >= rect.x
                        && me.column < rect.x + rect.width
                        && me.row >= rect.y
                        && me.row < rect.y + rect.height;

                    if inside {
                        // Check whether click landed on a selectable row.
                        if me.row > rect.y && me.row < rect.y + rect.height - 1 {
                            let item_idx = (me.row - rect.y - 1) as usize;
                            let action = menu
                                .items
                                .get(item_idx)
                                .filter(|it| {
                                    it.enabled && it.action != crate::menu::MenuAction::Separator
                                })
                                .map(|it| it.action.clone());
                            self.context_menu = None;
                            if let Some(act) = action {
                                self.invoke_menu_action(act);
                            }
                        }
                        return MouseOutcome::Continue; // Don't fall through to editor click.
                    } else {
                        self.context_menu = None;
                        // Fall through to normal editor click.
                    }
                }

                // ── P4.1: Ctrl+Left-click → goto-definition ──────
                if me.modifiers.contains(KeyModifiers::CONTROL) {
                    if let mouse::Zone::Code {
                        win_id,
                        doc_row,
                        doc_col,
                    } = mouse::hit_test_zone(self, me.column, me.row)
                    {
                        // Focus window if needed.
                        let current_focus = self.focused_window();
                        if win_id != current_focus {
                            self.switch_focus(win_id);
                        }
                        self.active_editor_mut().mouse_click_doc(doc_row, doc_col);
                        // The action settles the cursor move deferred and sends
                        // the goto-definition request in one seam envelope.
                        let _ = self.run_action(AppAction::LspGotoDef, 1, Origin::Internal);
                    }
                    // Ctrl+click outside Code zone is a no-op.
                    return MouseOutcome::Continue;
                }

                // ── P4.2: Shift+Left-click → extend visual selection
                if me.modifiers.contains(KeyModifiers::SHIFT) {
                    if let mouse::Zone::Code {
                        win_id,
                        doc_row,
                        doc_col,
                    } = mouse::hit_test_zone(self, me.column, me.row)
                    {
                        // Focus window if needed.
                        let current_focus = self.focused_window();
                        if win_id != current_focus {
                            self.switch_focus(win_id);
                        }
                        // Anchor at current cursor if not already visual.
                        if self.active_editor().vim_mode() != VimMode::Visual {
                            self.active_editor_mut().mouse_begin_drag();
                        }
                        self.active_editor_mut()
                            .mouse_extend_drag_doc(doc_row, doc_col);
                        self.sync_after_engine_mutation_deferred();
                    }
                    // Shift+click outside Code zone is a no-op.
                    return MouseOutcome::Continue;
                }

                // Left-click on the tab bar / buffer line switches
                // to that tab or buffer. Clicking the close glyph closes it.
                match mouse::hit_test_zone(self, me.column, me.row) {
                    mouse::Zone::TabBarClose { tab_idx } => {
                        if tab_idx != self.active_tab {
                            self.switch_tab(tab_idx);
                        }
                        // Internal origin: the close enters no history, and the
                        // seam settles the tab teardown.
                        let _ = self.run(Command::Ex("tabclose"), Origin::Internal);
                        return MouseOutcome::Continue;
                    }
                    mouse::Zone::TabBar { tab_idx } => {
                        if tab_idx != self.active_tab {
                            self.switch_tab(tab_idx);
                        }
                        return MouseOutcome::Continue;
                    }
                    mouse::Zone::BufferLineClose { slot_idx } => {
                        self.close_buffer_slot(slot_idx);
                        return MouseOutcome::Continue;
                    }
                    mouse::Zone::BufferLine { slot_idx } => {
                        if slot_idx != self.focused_slot_idx() {
                            self.switch_to(slot_idx);
                        }
                        return MouseOutcome::Continue;
                    }
                    // ── P10: left-click a fold marker in the gutter → toggle fold.
                    mouse::Zone::Gutter { win_id, doc_row } => {
                        // Focus the clicked window first (matches inactive-window
                        // click-to-focus behaviour); only toggle when a fold
                        // actually starts/contains this row so plain line-number
                        // clicks stay no-ops (see `gutter_click_no_cursor_move`).
                        let current_focus = self.focused_window();
                        if win_id != current_focus {
                            self.switch_focus(win_id);
                        }
                        if self.active_editor().buffer().fold_at_row(doc_row).is_some() {
                            self.active_editor_mut()
                                .apply_fold_op(hjkl_engine::FoldOp::ToggleAt(doc_row));
                            self.sync_after_engine_mutation_deferred();
                        } else if self.active().git_signs.iter().any(|s| s.row == doc_row) {
                            // P10: no fold here, but a git sign is — preview the
                            // hunk covering this row in a read-only popup.
                            self.git_show_hunk_diff_at_row(doc_row);
                        }
                        return MouseOutcome::Continue;
                    }
                    _ => {}
                }

                if let Some(win_id) = mouse::hit_test_window(self, me.column, me.row) {
                    // Resolve the clicked doc position AGAINST THE RENDERED FRAME,
                    // i.e. BEFORE focusing. `switch_focus` installs the window's
                    // saved cursor and applies scrolloff, which can scroll the
                    // editor viewport; mapping the click after that would read the
                    // post-scroll `top_row` and land on the wrong line (every
                    // click into a not-yet-focused pane came out offset).
                    let hit = mouse::cell_to_doc(self, win_id, me.column, me.row);
                    // Focus the clicked window if it differs.
                    let current_focus = self.focused_window();
                    if win_id != current_focus {
                        self.switch_focus(win_id);
                    }
                    if let Some((doc_row, doc_col)) = hit {
                        let count = self.mouse_click_tracker.register(win_id, doc_row, doc_col);
                        // ── #63 Phase C: quickfix/location-list dock double-click ──
                        // Double-click jumps to the entry under the cursor, mirroring
                        // vim's real quickfix window (`:h quickfix-window`:
                        // "double-clicking on an entry has the same effect as typing
                        // <CR>") and this app's own `<CR>` binding
                        // (`qf_dock_jump_at_cursor`). This intentionally overrides the
                        // double-click-selects-word convention used for ordinary text
                        // windows below — the dock is a read-only entry list, not
                        // prose, so word-select has no use there and vim's own
                        // quickfix window makes the identical trade-off.
                        if count == 2 && self.is_bottom_dock(win_id) {
                            self.active_editor_mut().mouse_click_doc(doc_row, doc_col);
                            self.qf_dock_jump_at_cursor();
                            return MouseOutcome::Continue;
                        }
                        match count {
                            1 => {
                                self.active_editor_mut().mouse_click_doc(doc_row, doc_col);
                            }
                            2 => {
                                // Double-click: select word.
                                self.active_editor_mut().mouse_click_doc(doc_row, doc_col);
                                let line = {
                                    let rope = self.active_editor().buffer().rope();
                                    if doc_row < rope.len_lines() {
                                        hjkl_buffer::rope_line_str(&rope, doc_row)
                                    } else {
                                        String::new()
                                    }
                                };
                                let (ws, we) = mouse::word_bounds(&line, doc_col);
                                // Anchor at word start, cursor at word end - 1.
                                self.active_editor_mut().enter_visual_char();
                                self.active_editor_mut().set_cursor_doc(doc_row, ws);
                                self.active_editor_mut().mouse_begin_drag();
                                self.active_editor_mut()
                                    .set_cursor_doc(doc_row, we.saturating_sub(1).max(ws));
                            }
                            _ => {
                                // Triple-click (and count≥4 wraps to 1 in tracker,
                                // so this branch only fires at count==3).
                                self.active_editor_mut().mouse_click_doc(doc_row, doc_col);
                                self.active_editor_mut().enter_visual_line();
                            }
                        }
                        self.sync_after_engine_mutation_deferred();
                    }
                }
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                use crate::app::mouse;

                // ── Phase 9: border drag ──────────────────────────
                if let Some(drag) = self.border_drag {
                    let new_pos = match drag.orientation {
                        mouse::SplitOrientation::Vertical => me.column,
                        mouse::SplitOrientation::Horizontal => me.row,
                    };
                    if drag.dock {
                        // Dock resize (#63 Phase A/B) is delta-based against
                        // the live config width/height, not a ratio
                        // recompute — there's no split origin/total to work
                        // from. Persistence happens once on release, not per
                        // drag frame (see the `Up` arm below).
                        let delta = new_pos as i32 - drag.last_pos as i32;
                        match drag.orientation {
                            mouse::SplitOrientation::Vertical => self.resize_dock_width_by(delta),
                            // The bottom dock sits BELOW its top border, so
                            // dragging the border down (positive row delta)
                            // shrinks it — the inverse sign of the width
                            // case, where dragging right (positive col
                            // delta) grows the (left-anchored) dock.
                            mouse::SplitOrientation::Horizontal => {
                                self.resize_dock_height_by(-delta)
                            }
                        }
                    } else {
                        let split_pos = new_pos.saturating_sub(drag.split_origin);
                        self.resize_split_to(
                            drag.orientation,
                            drag.split_origin,
                            drag.split_total,
                            split_pos,
                        );
                    }
                    if let Some(d) = self.border_drag.as_mut() {
                        d.last_pos = new_pos;
                    }
                    return MouseOutcome::Continue;
                }

                let win_id = self.focused_window();
                if let Some((doc_row, doc_col)) =
                    mouse::cell_to_doc(self, win_id, me.column, me.row)
                {
                    // Begin drag on first drag event if not already in
                    // visual mode.
                    if self.active_editor().vim_mode() != VimMode::Visual {
                        self.active_editor_mut().mouse_begin_drag();
                    }
                    self.active_editor_mut()
                        .mouse_extend_drag_doc(doc_row, doc_col);
                    self.sync_after_engine_mutation_deferred();
                }
            }
            // Up: clear any active border drag; vim stays in
            // Visual after a text drag-release — no-op otherwise.
            MouseEventKind::Up(MouseButton::Left) if self.border_drag.is_some() => {
                use crate::app::mouse;
                // Dock drags persist once here on release, rather than per
                // drag-frame (`<C-w><`/`<C-w>>`/`<C-w>+`/`<C-w>-` persist per
                // press instead — see `App::persist_dock_width`'s doc
                // comment).
                if let Some(drag) = self.border_drag
                    && drag.dock
                {
                    match drag.orientation {
                        mouse::SplitOrientation::Vertical => self.persist_dock_width(),
                        mouse::SplitOrientation::Horizontal => self.persist_dock_height(),
                    }
                }
                self.border_drag = None;
            }

            // ── P4.3: Middle-click → primary-selection paste ──────
            //
            // X11 / Wayland convention: middle-click pastes the
            // primary selection (whatever is currently highlighted
            // anywhere on screen, independent of the system
            // clipboard).  macOS / Windows have no primary
            // selection; we silently no-op when the clipboard
            // backend does not report `Capabilities::PRIMARY`.
            MouseEventKind::Down(MouseButton::Middle) => {
                self.dismiss_hover_popup_on_click();
                self.middle_click(me.column, me.row);
            }

            // ── Right-click: open context menu (Phase 2 + 7 + 8) ─
            MouseEventKind::Down(MouseButton::Right) => {
                use crate::app::mouse;
                use crate::menu::{
                    ContextMenu,
                    build_code_menu,
                    build_split_border_menu,
                    build_status_line_menu,
                    build_tab_menu,
                };

                // Dismiss hover popup — same rationale as left-click.
                self.hover_popup = None;
                self.hover_timer = None;
                let zone = mouse::hit_test_zone(self, me.column, me.row);
                let items = match zone {
                    mouse::Zone::Code { .. } => {
                        self.move_cursor_for_right_click(me.column, me.row);
                        let has_sel = matches!(
                            self.active_editor().vim_mode(),
                            VimMode::Visual | VimMode::VisualLine | VimMode::VisualBlock
                        );
                        build_code_menu(has_sel, self.active_has_lsp())
                    }
                    // ── Phase 6/10: gutter / sign-column menu ──────
                    // A diagnostic on the clicked line leads with Show
                    // Diagnostic + Code Actions (#116); a git change on
                    // the line adds Stage / Revert / Show Hunk (#115);
                    // otherwise this falls through to the Code menu.
                    mouse::Zone::Gutter { doc_row, .. } => {
                        self.move_cursor_for_right_click(me.column, me.row);
                        let has_sel = matches!(
                            self.active_editor().vim_mode(),
                            VimMode::Visual | VimMode::VisualLine | VimMode::VisualBlock
                        );
                        let has_diag = self.diagnostic_on_row(doc_row);
                        let git_kind = self.git_hunk_kind_at_row(doc_row);
                        crate::menu::build_gutter_menu(
                            has_diag,
                            git_kind,
                            self.active_has_lsp(),
                            has_sel,
                        )
                    }
                    mouse::Zone::TabBar { tab_idx } | mouse::Zone::TabBarClose { tab_idx } => {
                        // Switch to the clicked tab first so that
                        // Close-Tab / Close-Right / Close-Left operate on it.
                        if tab_idx != self.active_tab {
                            self.switch_tab(tab_idx);
                        }
                        build_tab_menu(self.tabs.len() > 1)
                    }
                    mouse::Zone::BufferLine { slot_idx }
                    | mouse::Zone::BufferLineClose { slot_idx } => {
                        // Switch to the clicked buffer first so the
                        // tab menu's actions operate on it. View
                        // line shares the tab menu for v1 — close /
                        // close-others / close-{left,right} have
                        // intuitive buffer-line semantics too.
                        if slot_idx != self.focused_slot_idx() {
                            self.switch_to(slot_idx);
                        }
                        build_tab_menu(self.tabs.len() > 1)
                    }
                    // ── Phase 7: status-line menu ─────────────────
                    mouse::Zone::StatusLine => {
                        let ft = self.active_filetype_label();
                        let lsp_name = self.active_lsp_server_name();
                        build_status_line_menu(&ft, lsp_name.as_deref())
                    }
                    // ── Phase 7: split-border menu ─────────────────
                    mouse::Zone::SplitBorder { .. } => build_split_border_menu(),
                    // `Zone::PickerRow` is handled by `handle_picker_mouse`,
                    // which returns before this match is ever reached while
                    // a picker is open (see the picker-exclusive check at
                    // the top of `handle_mouse`); kept here only so the
                    // match stays exhaustive.
                    mouse::Zone::PickerRow { .. } | mouse::Zone::None => {
                        return MouseOutcome::Continue;
                    }
                };
                self.context_menu = Some(ContextMenu::new(items, (me.column, me.row)));
            }

            // ── Mouse hover: update selected item ────────────────
            MouseEventKind::Moved => {
                // Read viewport dims BEFORE borrowing menu mutably
                // (split-borrow workaround). The previous "anchor +
                // slack" approximation broke hover→item mapping for
                // menus anchored near the screen edges: when
                // `bounding_rect` flipped the popup upward to fit on
                // screen, this handler still used the original
                // anchor as the rect origin and mapped hovers to the
                // wrong items. Use the real terminal area instead.
                let screen_size = self.screen_rect();
                if let Some(menu) = &mut self.context_menu {
                    let rect = crate::menu::bounding_rect(menu, screen_size);
                    // Inner area (strip border row/col).
                    if me.row > rect.y
                        && me.row < rect.y + rect.height - 1
                        && me.column > rect.x
                        && me.column < rect.x + rect.width - 1
                    {
                        // Row inside inner content; map to item index.
                        let item_idx = (me.row - rect.y - 1) as usize;
                        if item_idx < menu.items.len() {
                            let enabled = menu.items[item_idx].enabled
                                && menu.items[item_idx].action
                                    != crate::menu::MenuAction::Separator;
                            if enabled {
                                menu.selected = item_idx;
                            }
                        }
                    }
                }

                // ── Phase 5: hover-popup timer ────────────────────
                let cell = (me.column, me.row);

                // Any mouse move dismisses an open hover popup and
                // resets the timer to track the new cell.
                if self.hover_popup.is_some() {
                    self.hover_popup = None;
                    self.hover_timer = None;
                }

                // Skip arming entirely while an overlay is up —
                // a hover for the doc cell behind the menu/picker
                // would render through the overlay.
                if !self.overlay_active() {
                    let same_cell = self.hover_timer.as_ref().is_some_and(|h| h.cell == cell);
                    if !same_cell {
                        self.hover_timer = Some(crate::app::HoverTimer {
                            cell,
                            started_at: std::time::Instant::now(),
                            request_sent: false,
                        });
                    }
                    // Fire check (also handled in the poll-timeout
                    // tick) so we react immediately on the Moved
                    // event that coincides with the 500ms threshold.
                    self.tick_hover_timer();
                }
            }

            _ => {}
        }
        MouseOutcome::FallThrough
    }

    /// Route a mouse event while the picker overlay is open. Only called
    /// from `handle_mouse`'s picker-exclusive check, so `self.picker` is
    /// always `Some` on entry.
    ///
    /// - Left click on a list row selects it — mirrors what the right-click
    ///   arm already did before selecting the clicked row and opening the
    ///   menu (below); there's no existing single/double-click *confirm*
    ///   behavior anywhere else in the codebase to make reachable, so this
    ///   intentionally stops at selecting (confirm is still `<CR>` via
    ///   `handle_picker_key`).
    /// - Right click on a list row moves the selection there and opens the
    ///   existing `build_picker_menu` context menu (this used to be the
    ///   `Zone::PickerRow` arm of the right-click match in `handle_mouse`,
    ///   which was unreachable dead code for the same reason as the rest of
    ///   picker mouse support).
    /// - Wheel scroll moves the selection via `Picker::select_prev` /
    ///   `select_next`. There's no dedicated scroll `Zone` (the overlay is
    ///   modal, so any scroll while it's open targets the picker, not
    ///   whatever pane happens to be under the pointer) — gated on
    ///   `self.picker.is_some()` rather than a cell hit-test.
    /// - Everything else (drag, middle-click, hover) is swallowed: no
    ///   behavior exists for it, and letting it fall through would reach
    ///   the window/editor behind the overlay.
    pub(crate) fn handle_picker_mouse(&mut self, me: ttyr::event::MouseEvent) -> MouseOutcome {
        use crate::app::mouse;
        use ttyr::event::{
            MouseButton,
            MouseEventKind,
        };

        match me.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                let zone = mouse::hit_test_zone(self, me.column, me.row);
                if let (mouse::Zone::PickerRow { row_idx }, Some(p)) = (zone, self.picker.as_mut())
                {
                    p.selected = row_idx;
                }
            }
            MouseEventKind::Down(MouseButton::Right) => {
                use crate::menu::{
                    ContextMenu,
                    build_picker_menu,
                };
                if let mouse::Zone::PickerRow { row_idx } =
                    mouse::hit_test_zone(self, me.column, me.row)
                {
                    if let Some(ref mut p) = self.picker {
                        p.selected = row_idx;
                    }
                    let has_path = self
                        .picker
                        .as_ref()
                        .and_then(|p| p.path_for_visible_row(p.selected))
                        .is_some();
                    let items = build_picker_menu(has_path);
                    self.context_menu = Some(ContextMenu::new(items, (me.column, me.row)));
                }
            }
            MouseEventKind::ScrollUp => {
                if let Some(ref mut p) = self.picker {
                    p.select_prev();
                }
            }
            MouseEventKind::ScrollDown => {
                if let Some(ref mut p) = self.picker {
                    p.select_next();
                }
            }
            _ => {}
        }
        MouseOutcome::Continue
    }

    /// Scroll the window under the pointer.
    fn wheel_scroll(&mut self, me: ttyr::event::MouseEvent) {
        use ttyr::event::MouseEventKind;
        // 3 lines/cols per wheel notch — vim's `mousescroll` default.
        const WHEEL_TICKS: i16 = 3;
        use ttyr::event::KeyModifiers;
        /// Route scroll to the window under the cursor, focusing it
        /// if needed. Returns `false` when the pointer is outside
        /// every window (e.g. over the status bar) — caller should
        /// skip the scroll in that case.
        fn focus_window_under_cursor(app: &mut crate::app::App, col: u16, row: u16) -> bool {
            use crate::app::mouse;
            if let Some(win_id) = mouse::hit_test_window(app, col, row) {
                let current_focus = app.focused_window();
                if win_id != current_focus {
                    app.switch_focus(win_id);
                }
                true
            } else {
                false
            }
        }
        // Scroll arms set `pending_recompute` instead of calling
        // `recompute_and_install` synchronously. The main event loop
        // drains all currently-ready events before firing one recompute,
        // so a burst of mouse-wheel scroll events runs the sync query +
        // install pipeline ONCE per drain instead of N times per burst.
        // Without this the per-event ~2-5ms sync query stacked into
        // visible scroll lag.
        match me.kind {
            MouseEventKind::ScrollDown => {
                if me.modifiers.contains(KeyModifiers::SHIFT) {
                    if focus_window_under_cursor(self, me.column, me.row) {
                        self.active_editor_mut().scroll_right(WHEEL_TICKS);
                        self.sync_viewport_from_editor();
                        self.pending_recompute = true;
                    }
                } else if focus_window_under_cursor(self, me.column, me.row) {
                    self.active_editor_mut().scroll_down(WHEEL_TICKS);
                    self.sync_viewport_from_editor();
                    self.pending_recompute = true;
                }
            }
            MouseEventKind::ScrollUp => {
                if me.modifiers.contains(KeyModifiers::SHIFT) {
                    if focus_window_under_cursor(self, me.column, me.row) {
                        self.active_editor_mut().scroll_left(WHEEL_TICKS);
                        self.sync_viewport_from_editor();
                        self.pending_recompute = true;
                    }
                } else if focus_window_under_cursor(self, me.column, me.row) {
                    self.active_editor_mut().scroll_up(WHEEL_TICKS);
                    self.sync_viewport_from_editor();
                    self.pending_recompute = true;
                }
            }
            MouseEventKind::ScrollLeft if focus_window_under_cursor(self, me.column, me.row) => {
                self.active_editor_mut().scroll_left(WHEEL_TICKS);
                self.sync_viewport_from_editor();
                self.pending_recompute = true;
            }
            MouseEventKind::ScrollRight if focus_window_under_cursor(self, me.column, me.row) => {
                self.active_editor_mut().scroll_right(WHEEL_TICKS);
                self.sync_viewport_from_editor();
                self.pending_recompute = true;
            }
            _ => {}
        }
    }
}
