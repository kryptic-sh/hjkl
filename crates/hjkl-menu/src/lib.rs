//! Renderer-agnostic context menu model for the hjkl editor stack.
//!
//! Provides [`MenuAction`], [`MenuItem`], [`ContextMenu`] (open/close state +
//! keyboard navigation), and builder helpers for each menu zone
//! ([`build_code_menu`], [`build_status_line_menu`], [`build_split_border_menu`],
//! [`build_picker_menu`], [`build_tab_menu`]).
//!
//! No rendering dependencies — ratatui/floem adapters live in
//! `hjkl-menu-tui` / `hjkl-menu-gui`.
//!
//! # Quick start
//!
//! ```rust
//! use hjkl_menu::{build_code_menu, ContextMenu, MenuAction};
//!
//! let items = build_code_menu(true, false);
//! let mut menu = ContextMenu::new(items, (10, 5));
//! menu.move_down();
//! let action = menu.selected_action();
//! // action is Some(MenuAction::Copy) — the second selectable item.
//! assert_eq!(action, Some(MenuAction::Copy));
//! ```

#![forbid(unsafe_code)]

use unicode_width::UnicodeWidthStr;

mod builders;

pub use builders::GitHunkKind;
pub use builders::build_code_menu;
pub use builders::build_gutter_menu;
pub use builders::build_picker_menu;
pub use builders::build_split_border_menu;
pub use builders::build_status_line_menu;
pub use builders::build_tab_menu;

// ── MenuAction ────────────────────────────────────────────────────────────────

/// Each selectable item in the context menu maps to one of these variants.
///
/// `Separator` is a non-selectable divider rendered as a horizontal rule.
/// `Info` is a non-selectable informational header row (dimmed, not a rule).
///
/// `#[non_exhaustive]` — new action variants may be added in minor releases
/// without a breaking change.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum MenuAction {
    // ── Clipboard ──────────────────────────────────────────────────────────
    Copy,
    Cut,
    Paste,
    // ── Tab management ─────────────────────────────────────────────────────
    TabClose,
    TabCloseOthers,
    TabCloseRight,
    TabCloseLeft,
    // ── LSP ────────────────────────────────────────────────────────────────
    LspGotoDefinition,
    LspGotoReferences,
    LspHover,
    LspRename,
    LspCodeActions,
    LspFormat,
    // ── Gutter / diagnostic menu ───────────────────────────────────────────
    /// Show the diagnostic(s) on the line under the pointer (#114 P6).
    DiagnosticDetail,
    // ── Gutter / git-hunk menu (#114 P6/P10, #115) ──────────────────────────
    /// Stage the git hunk under the pointer into the index.
    GitStageHunk,
    /// Unstage the git hunk under the pointer from the index.
    GitUnstageHunk,
    /// Revert the git hunk under the pointer, restoring the index baseline.
    GitRevertHunk,
    /// Show the git hunk under the pointer in a popup.
    GitShowHunk,
    // ── Status-line menu ───────────────────────────────────────────────────
    /// Restart the LSP server for the current buffer.
    LspRestart,
    /// Open the file picker (`<leader><space>`).
    OpenFilePicker,
    // ── Split-border menu ──────────────────────────────────────────────────
    /// Equalize all splits to 0.5 ratio.
    WindowEqualize,
    /// Close the focused window (`:close`).
    WindowClose,
    // ── Picker overlay menu ────────────────────────────────────────────────
    /// Open the focused picker row (same as Enter).
    PickerOpen,
    /// Open the focused picker row in a horizontal split.
    PickerOpenSplit,
    /// Open the focused picker row in a vertical split.
    PickerOpenVSplit,
    /// Open the focused picker row in a new tab.
    PickerOpenTab,
    /// Copy the focused picker row's path to the system clipboard.
    PickerCopyPath,
    // ── Visual decoration ──────────────────────────────────────────────────
    /// A non-selectable horizontal separator.
    Separator,
    /// A non-selectable informational header label.
    ///
    /// Rendered as dimmed text, not as a horizontal rule. Used for headers
    /// like "Filetype: rust" and "LSP: rust-analyzer" in the status-line menu.
    Info,
}

impl MenuAction {
    /// Returns `true` when this variant represents a non-selectable row
    /// (separator or info header).
    #[inline]
    pub fn is_inert(&self) -> bool {
        matches!(self, Self::Separator | Self::Info)
    }

    /// Dispatch `self` through a caller-supplied handler using the exhaustive
    /// [`MenuActionKind`] enum.
    ///
    /// Because [`MenuAction`] is `#[non_exhaustive]`, consumers that match on
    /// it directly must include a `_ => {}` wildcard arm.  Calling this method
    /// instead lets consumers match against [`MenuActionKind`] — which is
    /// **not** `#[non_exhaustive]` — and get a compile error when a new action
    /// variant is added without a handler.
    ///
    /// Returns `true` when the action was dispatched to a known variant,
    /// `false` when it was an unknown future variant and the handler was not
    /// called (callers can treat this as a no-op).
    ///
    /// # Examples
    ///
    /// ```rust
    /// use hjkl_menu::{MenuAction, MenuActionKind};
    ///
    /// let mut copied = false;
    /// let handled = MenuAction::Copy.dispatch(|kind| match kind {
    ///     MenuActionKind::Copy => { copied = true; }
    ///     _ => {}
    /// });
    /// assert!(handled);
    /// assert!(copied);
    /// ```
    pub fn dispatch(&self, mut handler: impl FnMut(MenuActionKind)) -> bool {
        // `#[allow(unreachable_patterns)]` because from inside this crate all
        // MenuAction variants are known; the wildcard exists so this helper
        // stays future-proof for external consumers when new variants land.
        #[allow(unreachable_patterns)]
        match self {
            Self::Copy => {
                handler(MenuActionKind::Copy);
                true
            }
            Self::Cut => {
                handler(MenuActionKind::Cut);
                true
            }
            Self::Paste => {
                handler(MenuActionKind::Paste);
                true
            }
            Self::TabClose => {
                handler(MenuActionKind::TabClose);
                true
            }
            Self::TabCloseOthers => {
                handler(MenuActionKind::TabCloseOthers);
                true
            }
            Self::TabCloseRight => {
                handler(MenuActionKind::TabCloseRight);
                true
            }
            Self::TabCloseLeft => {
                handler(MenuActionKind::TabCloseLeft);
                true
            }
            Self::LspGotoDefinition => {
                handler(MenuActionKind::LspGotoDefinition);
                true
            }
            Self::LspGotoReferences => {
                handler(MenuActionKind::LspGotoReferences);
                true
            }
            Self::LspHover => {
                handler(MenuActionKind::LspHover);
                true
            }
            Self::LspRename => {
                handler(MenuActionKind::LspRename);
                true
            }
            Self::LspCodeActions => {
                handler(MenuActionKind::LspCodeActions);
                true
            }
            Self::LspFormat => {
                handler(MenuActionKind::LspFormat);
                true
            }
            Self::DiagnosticDetail => {
                handler(MenuActionKind::DiagnosticDetail);
                true
            }
            Self::GitStageHunk => {
                handler(MenuActionKind::GitStageHunk);
                true
            }
            Self::GitUnstageHunk => {
                handler(MenuActionKind::GitUnstageHunk);
                true
            }
            Self::GitRevertHunk => {
                handler(MenuActionKind::GitRevertHunk);
                true
            }
            Self::GitShowHunk => {
                handler(MenuActionKind::GitShowHunk);
                true
            }
            Self::LspRestart => {
                handler(MenuActionKind::LspRestart);
                true
            }
            Self::OpenFilePicker => {
                handler(MenuActionKind::OpenFilePicker);
                true
            }
            Self::WindowEqualize => {
                handler(MenuActionKind::WindowEqualize);
                true
            }
            Self::WindowClose => {
                handler(MenuActionKind::WindowClose);
                true
            }
            Self::PickerOpen => {
                handler(MenuActionKind::PickerOpen);
                true
            }
            Self::PickerOpenSplit => {
                handler(MenuActionKind::PickerOpenSplit);
                true
            }
            Self::PickerOpenVSplit => {
                handler(MenuActionKind::PickerOpenVSplit);
                true
            }
            Self::PickerOpenTab => {
                handler(MenuActionKind::PickerOpenTab);
                true
            }
            Self::PickerCopyPath => {
                handler(MenuActionKind::PickerCopyPath);
                true
            }
            Self::Separator => {
                handler(MenuActionKind::Separator);
                true
            }
            Self::Info => {
                handler(MenuActionKind::Info);
                true
            }
            // Unknown future variant — no-op.
            _ => false,
        }
    }
}

/// Exhaustive view of a [`MenuAction`] for use in [`MenuAction::dispatch`]
/// callbacks.
///
/// Unlike [`MenuAction`] (which is `#[non_exhaustive]`), matching on this enum
/// produces a compile error when a new action variant is added without a
/// handler, ensuring consumers stay in sync.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuActionKind {
    // ── Clipboard ──────────────────────────────────────────────────────────
    Copy,
    Cut,
    Paste,
    // ── Tab management ─────────────────────────────────────────────────────
    TabClose,
    TabCloseOthers,
    TabCloseRight,
    TabCloseLeft,
    // ── LSP ────────────────────────────────────────────────────────────────
    LspGotoDefinition,
    LspGotoReferences,
    LspHover,
    LspRename,
    LspCodeActions,
    LspFormat,
    // ── Gutter / diagnostic menu ───────────────────────────────────────────
    DiagnosticDetail,
    // ── Gutter / git-hunk menu ──────────────────────────────────────────────
    GitStageHunk,
    GitUnstageHunk,
    GitRevertHunk,
    GitShowHunk,
    // ── Status-line menu ───────────────────────────────────────────────────
    LspRestart,
    OpenFilePicker,
    // ── Split-border menu ──────────────────────────────────────────────────
    WindowEqualize,
    WindowClose,
    // ── Picker overlay menu ────────────────────────────────────────────────
    PickerOpen,
    PickerOpenSplit,
    PickerOpenVSplit,
    PickerOpenTab,
    PickerCopyPath,
    // ── Visual decoration ──────────────────────────────────────────────────
    Separator,
    Info,
}

// ── MenuItem ──────────────────────────────────────────────────────────────────

/// One row in the context menu.
///
/// `#[non_exhaustive]` — new display fields may be added without a breaking
/// change. Construct via [`MenuItem::new`] or [`MenuItem::separator`].
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct MenuItem {
    /// Display label shown to the user.
    pub label: String,
    /// The action to invoke when this item is selected.
    pub action: MenuAction,
    /// Whether the item can be selected and invoked. Disabled items are
    /// rendered in a dimmed style and skipped by keyboard navigation.
    pub enabled: bool,
    /// Optional short-cut hint shown right-aligned (e.g. `"y"`, `"Ctrl+C"`).
    pub shortcut_hint: Option<String>,
}

impl MenuItem {
    /// Convenience constructor for an enabled item.
    ///
    /// ```rust
    /// use hjkl_menu::{MenuItem, MenuAction};
    ///
    /// let item = MenuItem::new("Copy", MenuAction::Copy, Some("y".to_string()));
    /// assert!(item.enabled);
    /// assert_eq!(item.label, "Copy");
    /// ```
    pub fn new(
        label: impl Into<String>,
        action: MenuAction,
        shortcut_hint: impl Into<Option<String>>,
    ) -> Self {
        Self {
            label: label.into(),
            action,
            enabled: true,
            shortcut_hint: shortcut_hint.into(),
        }
    }

    /// Convenience constructor for a separator row.
    ///
    /// ```rust
    /// use hjkl_menu::{MenuItem, MenuAction};
    ///
    /// let sep = MenuItem::separator();
    /// assert!(!sep.enabled);
    /// assert_eq!(sep.action, MenuAction::Separator);
    /// ```
    pub fn separator() -> Self {
        Self {
            label: String::new(),
            action: MenuAction::Separator,
            enabled: false,
            shortcut_hint: None,
        }
    }

    /// Returns `true` when this item is selectable (enabled and not inert).
    #[inline]
    pub fn is_selectable(&self) -> bool {
        self.enabled && !self.action.is_inert()
    }
}

// ── ContextMenu ───────────────────────────────────────────────────────────────

/// Floating context menu state: items, highlight index, and anchor position.
///
/// `selected` always points to a row that is selectable (not a separator,
/// not disabled, not an info header). Navigation skips inert rows.
///
/// `#[non_exhaustive]` — new state fields may be added in minor releases.
#[non_exhaustive]
pub struct ContextMenu {
    /// All rows — separators and info headers included.
    pub items: Vec<MenuItem>,
    /// Index of the currently highlighted row.
    pub selected: usize,
    /// Screen position of the top-left corner `(col, row)`.
    pub anchor: (u16, u16),
}

impl Default for ContextMenu {
    fn default() -> Self {
        Self::new(vec![], (0, 0))
    }
}

impl ContextMenu {
    /// Construct a new menu anchored at `(col, row)`.
    ///
    /// The initial `selected` advances past any leading inert rows.
    ///
    /// ```rust
    /// use hjkl_menu::{ContextMenu, MenuItem, MenuAction};
    ///
    /// let items = vec![
    ///     MenuItem::separator(),
    ///     MenuItem::new("Copy", MenuAction::Copy, None),
    /// ];
    /// let m = ContextMenu::new(items, (0, 0));
    /// assert_eq!(m.selected, 1, "must skip leading separator");
    /// ```
    pub fn new(items: Vec<MenuItem>, anchor: (u16, u16)) -> Self {
        let selected = items.iter().position(|it| it.is_selectable()).unwrap_or(0);
        Self {
            items,
            selected,
            anchor,
        }
    }

    /// Move the highlight one row up, skipping inert rows.
    /// Saturates at the first selectable item (does not wrap).
    ///
    /// ```rust
    /// use hjkl_menu::{ContextMenu, MenuItem, MenuAction};
    ///
    /// let items = vec![
    ///     MenuItem::new("Cut",  MenuAction::Cut,  None),
    ///     MenuItem::new("Copy", MenuAction::Copy, None),
    /// ];
    /// let mut m = ContextMenu::new(items, (0, 0));
    /// m.selected = 1;
    /// m.move_up();
    /// assert_eq!(m.selected, 0);
    /// m.move_up(); // at top — saturate
    /// assert_eq!(m.selected, 0);
    /// ```
    pub fn move_up(&mut self) {
        let current = self.selected;
        if current == 0 {
            return;
        }
        for idx in (0..current).rev() {
            if self.items[idx].is_selectable() {
                self.selected = idx;
                return;
            }
        }
    }

    /// Move the highlight one row down, skipping inert rows.
    /// Wraps to the first selectable item when already at the last.
    ///
    /// ```rust
    /// use hjkl_menu::{ContextMenu, MenuItem, MenuAction};
    ///
    /// let items = vec![
    ///     MenuItem::new("Cut",   MenuAction::Cut,   None),
    ///     MenuItem::separator(),
    ///     MenuItem::new("Paste", MenuAction::Paste, None),
    /// ];
    /// let mut m = ContextMenu::new(items, (0, 0));
    /// // Start at index 0 (Cut), move down → should land on Paste (idx 2).
    /// m.move_down();
    /// assert_eq!(m.selected, 2);
    /// // From last item, wrap back to first.
    /// m.move_down();
    /// assert_eq!(m.selected, 0);
    /// ```
    pub fn move_down(&mut self) {
        let len = self.items.len();
        let start = self.selected + 1;
        // Try below first.
        for idx in start..len {
            if self.items[idx].is_selectable() {
                self.selected = idx;
                return;
            }
        }
        // Wrap to top.
        for idx in 0..len {
            if self.items[idx].is_selectable() {
                self.selected = idx;
                return;
            }
        }
    }

    /// Return the action for the currently selected row.
    ///
    /// Returns `None` when the selected item is disabled or inert.
    ///
    /// ```rust
    /// use hjkl_menu::{ContextMenu, MenuItem, MenuAction};
    ///
    /// let items = vec![MenuItem::new("Copy", MenuAction::Copy, None)];
    /// let m = ContextMenu::new(items, (0, 0));
    /// assert_eq!(m.selected_action(), Some(MenuAction::Copy));
    /// ```
    pub fn selected_action(&self) -> Option<MenuAction> {
        let item = self.items.get(self.selected)?;
        if !item.is_selectable() {
            return None;
        }
        Some(item.action.clone())
    }

    /// Compute `(width, height)` of the popup box including border.
    ///
    /// Used by `hjkl-menu-tui` and the bounding-rect clamp helper.
    pub fn dimensions(&self) -> (u16, u16) {
        let content_w = self
            .items
            .iter()
            .map(|it| {
                if it.action.is_inert() {
                    return 0u16;
                }
                let hint_len = it
                    .shortcut_hint
                    .as_deref()
                    .map_or(0, |h| UnicodeWidthStr::width(h) + 2);
                // Display width (CJK/emoji = 2 cols), not byte length. Clamp
                // before the u16 cast so a pathologically long label can't wrap
                // around (and overflow on the `+ 4` below).
                (UnicodeWidthStr::width(it.label.as_str()) + hint_len).min(u16::MAX as usize - 4)
                    as u16
            })
            .max()
            .unwrap_or(8);

        // +4 = left-pad + right-pad inside the border + 2 border columns.
        let popup_w = content_w + 4;
        // One row per item, +2 for top/bottom border.
        let popup_h = self.items.len().min(u16::MAX as usize - 2) as u16 + 2;
        (popup_w, popup_h)
    }

    /// Compute the bounding rectangle the menu occupies on screen.
    ///
    /// `(screen_w, screen_h)` is the full terminal size so the popup stays
    /// fully on-screen even when the anchor is near an edge.
    ///
    /// ```rust
    /// use hjkl_menu::{ContextMenu, MenuItem, MenuAction};
    ///
    /// // 6-item menu, anchor near bottom-right of a 80×24 terminal.
    /// let items: Vec<_> = (0..6)
    ///     .map(|i| MenuItem::new(format!("Item {i}"), MenuAction::Paste, None))
    ///     .collect();
    /// let m = ContextMenu::new(items, (75, 22));
    /// let (x, y, w, h) = m.bounding_rect(80, 24);
    /// assert!(x + w <= 80, "must not overflow right edge");
    /// assert!(y + h <= 24, "must not overflow bottom edge");
    /// ```
    pub fn bounding_rect(&self, screen_w: u16, screen_h: u16) -> (u16, u16, u16, u16) {
        let (popup_w, popup_h) = self.dimensions();
        let (ax, ay) = self.anchor;
        let x = ax.min(screen_w.saturating_sub(popup_w));
        let y = ay.min(screen_h.saturating_sub(popup_h));
        (x, y, popup_w, popup_h)
    }
}

// ── Unit tests ────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn make_menu() -> ContextMenu {
        let items = vec![
            MenuItem::new("Cut", MenuAction::Cut, None),
            MenuItem::new("Copy", MenuAction::Copy, None),
            MenuItem::separator(),
            MenuItem::new("Paste", MenuAction::Paste, None),
        ];
        ContextMenu::new(items, (0, 0))
    }

    // ── MenuAction::is_inert ────────────────────────────────────────────────

    #[test]
    fn separator_is_inert() {
        assert!(MenuAction::Separator.is_inert());
    }

    #[test]
    fn info_is_inert() {
        assert!(MenuAction::Info.is_inert());
    }

    #[test]
    fn copy_is_not_inert() {
        assert!(!MenuAction::Copy.is_inert());
    }

    // ── MenuItem::is_selectable ─────────────────────────────────────────────

    #[test]
    fn enabled_non_inert_is_selectable() {
        let item = MenuItem::new("Copy", MenuAction::Copy, None);
        assert!(item.is_selectable());
    }

    #[test]
    fn disabled_item_is_not_selectable() {
        let item = MenuItem {
            label: "Cut".into(),
            action: MenuAction::Cut,
            enabled: false,
            shortcut_hint: None,
        };
        assert!(!item.is_selectable());
    }

    #[test]
    fn separator_item_is_not_selectable() {
        assert!(!MenuItem::separator().is_selectable());
    }

    // ── ContextMenu::new initial selection ──────────────────────────────────

    #[test]
    fn initial_selected_skips_separator() {
        let items = vec![
            MenuItem::separator(),
            MenuItem::new("Copy", MenuAction::Copy, None),
        ];
        let m = ContextMenu::new(items, (0, 0));
        assert_eq!(m.selected, 1);
    }

    #[test]
    fn initial_selected_skips_info_header() {
        let items = vec![
            MenuItem {
                label: "Filetype: rust".into(),
                action: MenuAction::Info,
                enabled: false,
                shortcut_hint: None,
            },
            MenuItem::new("Restart LSP", MenuAction::LspRestart, None),
        ];
        let m = ContextMenu::new(items, (0, 0));
        assert_eq!(m.selected, 1);
    }

    #[test]
    fn initial_selected_all_inert_falls_back_to_zero() {
        let items = vec![MenuItem::separator()];
        let m = ContextMenu::new(items, (0, 0));
        assert_eq!(m.selected, 0);
    }

    // ── move_up ─────────────────────────────────────────────────────────────

    #[test]
    fn move_up_from_top_saturates() {
        let mut m = make_menu();
        m.selected = 0;
        m.move_up();
        assert_eq!(m.selected, 0, "should saturate at 0");
    }

    #[test]
    fn move_up_skips_separator() {
        // Items: Cut(0), Copy(1), Sep(2), Paste(3).
        // Start at Paste(3), move_up should skip Sep(2) → Copy(1).
        let mut m = make_menu();
        m.selected = 3;
        m.move_up();
        assert_eq!(m.selected, 1, "should land on Copy skipping separator");
    }

    #[test]
    fn move_up_normal() {
        let mut m = make_menu();
        m.selected = 1; // Copy
        m.move_up();
        assert_eq!(m.selected, 0); // Cut
    }

    // ── move_down ───────────────────────────────────────────────────────────

    #[test]
    fn move_down_skips_separator() {
        // Items: Cut(0), Copy(1), Sep(2), Paste(3).
        // Start at Copy(1), move_down should land on Paste(3).
        let mut m = make_menu();
        m.selected = 1;
        m.move_down();
        assert_eq!(m.selected, 3, "expected Paste at idx 3, got {}", m.selected);
    }

    #[test]
    fn move_down_from_bottom_wraps_to_top() {
        let mut m = make_menu();
        m.selected = 3; // Paste (last selectable)
        m.move_down();
        assert_eq!(m.selected, 0, "should wrap to Cut at idx 0");
    }

    #[test]
    fn move_down_normal() {
        let mut m = make_menu();
        m.selected = 0; // Cut
        m.move_down();
        assert_eq!(m.selected, 1); // Copy
    }

    // ── selected_action ─────────────────────────────────────────────────────

    #[test]
    fn selected_action_copy() {
        let mut m = make_menu();
        m.selected = 1; // Copy
        assert_eq!(m.selected_action(), Some(MenuAction::Copy));
    }

    #[test]
    fn selected_action_separator_is_none() {
        let mut m = make_menu();
        m.selected = 2; // Separator
        assert_eq!(m.selected_action(), None);
    }

    #[test]
    fn selected_action_disabled_is_none() {
        let items = vec![MenuItem {
            label: "Cut".into(),
            action: MenuAction::Cut,
            enabled: false,
            shortcut_hint: None,
        }];
        let m = ContextMenu::new(items, (0, 0));
        assert_eq!(m.selected_action(), None);
    }

    // ── bounding_rect ───────────────────────────────────────────────────────

    #[test]
    fn bounding_rect_anchored_near_bottom_flips_upward() {
        // 24-row screen, anchor at row 22, popup has 6 items + 2 border = 8 rows.
        let items: Vec<MenuItem> = (0..6)
            .map(|i| MenuItem::new(format!("Item {i}"), MenuAction::Paste, None))
            .collect();
        let m = ContextMenu::new(items, (5, 22));
        let (_, y, _, h) = m.bounding_rect(80, 24);

        assert_eq!(h, 8, "popup height = 6 items + 2 border rows; got {h}");
        assert!(
            y + h <= 24,
            "bottom edge ({}+{}={}) must not exceed screen height 24",
            y,
            h,
            y + h,
        );
        assert!(
            y < 22,
            "popup must have shifted up from anchor row 22; got y={y}"
        );
        assert_eq!(y, 24 - 8, "expected popup to sit flush with bottom");
    }

    #[test]
    fn bounding_rect_anchored_near_right_shifts_left() {
        let items = vec![
            MenuItem::new("Reasonably Long Item Label", MenuAction::Paste, None),
            MenuItem::new("Another Long Item Label", MenuAction::Copy, None),
        ];
        let m = ContextMenu::new(items, (75, 5));
        let (x, _, w, _) = m.bounding_rect(80, 24);
        assert!(
            x + w <= 80,
            "right edge {} must not exceed screen width 80; x={x} w={w}",
            x + w,
        );
        assert!(
            x < 75,
            "popup must have shifted left from anchor=75; got x={x}"
        );
    }

    #[test]
    fn dimensions_huge_label_does_not_panic() {
        // Regression: a 65k-char label used to overflow the `content_w + 4`
        // u16 math in debug builds.
        let items = vec![MenuItem::new("x".repeat(65_534), MenuAction::Paste, None)];
        let m = ContextMenu::new(items, (0, 0));
        let (w, h) = m.dimensions();
        assert_eq!(w, u16::MAX);
        assert_eq!(h, 3);
    }

    #[test]
    fn bounding_rect_fits_small_anchor() {
        let items = vec![MenuItem::new("Paste", MenuAction::Paste, None)];
        let m = ContextMenu::new(items, (0, 0));
        let (x, y, w, h) = m.bounding_rect(80, 24);
        assert_eq!(x, 0);
        assert_eq!(y, 0);
        assert!(w > 0 && h > 0);
    }

    #[test]
    fn git_unstage_hunk_dispatches_to_kind() {
        let mut hit = false;
        let handled = MenuAction::GitUnstageHunk.dispatch(|kind| {
            if let MenuActionKind::GitUnstageHunk = kind {
                hit = true;
            }
        });
        assert!(handled && hit, "GitUnstageHunk must dispatch to its kind");
    }

    #[test]
    fn diagnostic_detail_dispatches_to_kind() {
        let mut hit = false;
        let handled = MenuAction::DiagnosticDetail.dispatch(|kind| {
            if let MenuActionKind::DiagnosticDetail = kind {
                hit = true;
            }
        });
        assert!(handled && hit, "DiagnosticDetail must dispatch to its kind");
    }
}
