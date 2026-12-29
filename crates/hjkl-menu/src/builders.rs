//! Context menu builders for each editor zone.

use crate::MenuAction;
use crate::MenuItem;

/// Build the context menu for a right-click in the Code or Gutter zone.
///
/// Cut / Copy are enabled only when a visual selection is active (`has_sel`).
/// LSP items are shown but disabled when no language server is attached
/// (`has_lsp = false`).
///
/// ```rust
/// use hjkl_menu::{build_code_menu, MenuAction};
///
/// let items = build_code_menu(true, true);
/// assert!(items.iter().any(|it| it.action == MenuAction::LspGotoDefinition));
/// ```
pub fn build_code_menu(has_sel: bool, has_lsp: bool) -> Vec<MenuItem> {
    vec![
        // ── Clipboard ──────────────────────────────────────────────────────
        MenuItem {
            label: "Cut".into(),
            action: MenuAction::Cut,
            enabled: has_sel,
            shortcut_hint: Some("x".into()),
        },
        MenuItem {
            label: "Copy".into(),
            action: MenuAction::Copy,
            enabled: has_sel,
            shortcut_hint: Some("y".into()),
        },
        MenuItem::new("Paste", MenuAction::Paste, Some("p".into())),
        // ── Separator ──────────────────────────────────────────────────────
        MenuItem::separator(),
        // ── LSP: navigation ────────────────────────────────────────────────
        MenuItem {
            label: "Go to Definition".into(),
            action: MenuAction::LspGotoDefinition,
            enabled: has_lsp,
            shortcut_hint: Some("gd".into()),
        },
        MenuItem {
            label: "Go to References".into(),
            action: MenuAction::LspGotoReferences,
            enabled: has_lsp,
            shortcut_hint: Some("gr".into()),
        },
        MenuItem {
            label: "Hover".into(),
            action: MenuAction::LspHover,
            enabled: has_lsp,
            shortcut_hint: Some("K".into()),
        },
        // ── Separator ──────────────────────────────────────────────────────
        MenuItem::separator(),
        // ── LSP: edits ─────────────────────────────────────────────────────
        MenuItem {
            label: "Rename Symbol".into(),
            action: MenuAction::LspRename,
            enabled: has_lsp,
            shortcut_hint: Some("<leader>rn".into()),
        },
        MenuItem {
            label: "Code Actions".into(),
            action: MenuAction::LspCodeActions,
            enabled: has_lsp,
            shortcut_hint: Some("<leader>ca".into()),
        },
        MenuItem {
            label: "Format Document".into(),
            action: MenuAction::LspFormat,
            enabled: has_lsp,
            shortcut_hint: Some(":LspFormat".into()),
        },
    ]
}

/// Which git-hunk state, if any, is under the gutter pointer. Drives whether the
/// gutter menu offers stage/revert (unstaged) or unstage (already staged).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum GitHunkKind {
    /// No git hunk on this line.
    #[default]
    None,
    /// An unstaged change (index↔buffer) — stageable / revertable.
    Unstaged,
    /// A staged change (HEAD↔index) — unstageable.
    Staged,
}

/// Build the context menu for a right-click in the gutter / sign column
/// (#114 P6/P10, #115).
///
/// When a diagnostic sign is present on the clicked line (`has_diag`), the
/// menu leads with diagnostic-aware entries — "Show Diagnostic" (always usable
/// when a diagnostic is present) and "Code Actions" (enabled only when a
/// language server is attached, since quick-fixes come from the server).
///
/// The git section adapts to `git`: an [`GitHunkKind::Unstaged`] change offers
/// Stage / Revert / Show Hunk Diff; a [`GitHunkKind::Staged`] change offers
/// Unstage / Show Hunk Diff. Below a separator it falls through to the same
/// Code-zone actions so the gutter is never a dead-end.
///
/// ```rust
/// use hjkl_menu::{build_gutter_menu, GitHunkKind, MenuAction};
///
/// // Diagnostic present + LSP attached → leads with Show Diagnostic.
/// let items = build_gutter_menu(true, GitHunkKind::None, true, false);
/// assert_eq!(items[0].action, MenuAction::DiagnosticDetail);
///
/// // Unstaged hunk → Stage / Revert offered.
/// let un = build_gutter_menu(false, GitHunkKind::Unstaged, false, false);
/// assert!(un.iter().any(|it| it.action == MenuAction::GitStageHunk));
/// assert!(un.iter().any(|it| it.action == MenuAction::GitRevertHunk));
///
/// // Staged hunk → Unstage offered, no Stage/Revert.
/// let st = build_gutter_menu(false, GitHunkKind::Staged, false, false);
/// assert!(st.iter().any(|it| it.action == MenuAction::GitUnstageHunk));
/// assert!(!st.iter().any(|it| it.action == MenuAction::GitStageHunk));
///
/// // Nothing gutter-specific → plain Code menu.
/// let plain = build_gutter_menu(false, GitHunkKind::None, true, false);
/// assert!(!plain.iter().any(|it| it.action == MenuAction::DiagnosticDetail));
/// ```
pub fn build_gutter_menu(
    has_diag: bool,
    git: GitHunkKind,
    has_lsp: bool,
    has_sel: bool,
) -> Vec<MenuItem> {
    // Nothing gutter-specific on this line → reuse the Code menu verbatim.
    if !has_diag && git == GitHunkKind::None {
        return build_code_menu(has_sel, has_lsp);
    }

    let mut items = Vec::new();

    // Diagnostic entries lead when a diagnostic is on the line (#114 P6).
    if has_diag {
        items.push(MenuItem::new(
            "Show Diagnostic",
            MenuAction::DiagnosticDetail,
            Some("<leader>e".into()),
        ));
        items.push(MenuItem {
            label: "Code Actions".into(),
            action: MenuAction::LspCodeActions,
            enabled: has_lsp,
            shortcut_hint: Some("<leader>ca".into()),
        });
        items.push(MenuItem::separator());
    }

    // Git-hunk entries adapt to staged state (#114 P6/P10, #115).
    match git {
        GitHunkKind::Unstaged => {
            items.push(MenuItem::new(
                "Stage Hunk",
                MenuAction::GitStageHunk,
                Some(":GitStage".into()),
            ));
            items.push(MenuItem::new(
                "Revert Hunk",
                MenuAction::GitRevertHunk,
                Some(":GitRevert".into()),
            ));
            items.push(MenuItem::new(
                "Show Hunk Diff",
                MenuAction::GitShowHunk,
                Some(":GitDiff".into()),
            ));
            items.push(MenuItem::separator());
        }
        GitHunkKind::Staged => {
            items.push(MenuItem::new(
                "Unstage Hunk",
                MenuAction::GitUnstageHunk,
                Some(":GitUnstage".into()),
            ));
            items.push(MenuItem::new(
                "Show Hunk Diff",
                MenuAction::GitShowHunk,
                Some(":GitDiff".into()),
            ));
            items.push(MenuItem::separator());
        }
        GitHunkKind::None => {}
    }

    // Append the standard Code-zone actions so navigation / clipboard / format
    // stay reachable from the gutter.
    items.extend(build_code_menu(has_sel, has_lsp));
    items
}

/// Build the context menu for a right-click on the status line.
///
/// `ft` is the file-type label (e.g. `"rust"`, `"(none)"`).
/// `lsp_name` is `Some("rust-analyzer")` when a server is attached, `None`
/// otherwise.
///
/// ```rust
/// use hjkl_menu::{build_status_line_menu, MenuAction};
///
/// let items = build_status_line_menu("rust", Some("rust-analyzer"));
/// assert!(items[0].label.contains("rust"));
/// assert!(!items[0].enabled, "info header must not be selectable");
/// ```
pub fn build_status_line_menu(ft: &str, lsp_name: Option<&str>) -> Vec<MenuItem> {
    let ft_label = format!("Filetype: {ft}");
    let lsp_label = match lsp_name {
        Some(name) => format!("LSP: {name}"),
        None => "LSP: (none)".to_string(),
    };
    let has_lsp = lsp_name.is_some();
    vec![
        // Header: filetype info — not selectable.
        MenuItem {
            label: ft_label,
            action: MenuAction::Info,
            enabled: false,
            shortcut_hint: None,
        },
        // Header: LSP server info — not selectable.
        MenuItem {
            label: lsp_label,
            action: MenuAction::Info,
            enabled: false,
            shortcut_hint: None,
        },
        MenuItem::separator(),
        MenuItem {
            label: "Restart LSP".into(),
            action: MenuAction::LspRestart,
            enabled: has_lsp,
            shortcut_hint: None,
        },
        MenuItem::separator(),
        MenuItem::new("Open File…", MenuAction::OpenFilePicker, None),
    ]
}

/// Build the context menu for a right-click on a split border.
///
/// ```rust
/// use hjkl_menu::{build_split_border_menu, MenuAction};
///
/// let items = build_split_border_menu();
/// assert_eq!(items[0].action, MenuAction::WindowEqualize);
/// assert_eq!(items[1].action, MenuAction::WindowClose);
/// ```
pub fn build_split_border_menu() -> Vec<MenuItem> {
    vec![
        MenuItem::new("Equalize Splits", MenuAction::WindowEqualize, None),
        MenuItem::new("Close This Window", MenuAction::WindowClose, None),
    ]
}

/// Build the context menu for a right-click on a picker overlay row.
///
/// `has_path` controls whether the split / tab / copy-path items are enabled.
/// When the focused row has no file-system path (e.g. a git-log entry),
/// those items are shown but disabled.
///
/// ```rust
/// use hjkl_menu::{build_picker_menu, MenuAction};
///
/// let items = build_picker_menu(true);
/// assert!(items.iter().any(|it| it.action == MenuAction::PickerOpen && it.enabled));
/// ```
pub fn build_picker_menu(has_path: bool) -> Vec<MenuItem> {
    vec![
        MenuItem::new("Open", MenuAction::PickerOpen, Some("Enter".into())),
        MenuItem {
            label: "Open in Horizontal Split".into(),
            action: MenuAction::PickerOpenSplit,
            enabled: has_path,
            shortcut_hint: None,
        },
        MenuItem {
            label: "Open in Vertical Split".into(),
            action: MenuAction::PickerOpenVSplit,
            enabled: has_path,
            shortcut_hint: None,
        },
        MenuItem {
            label: "Open in New Tab".into(),
            action: MenuAction::PickerOpenTab,
            enabled: has_path,
            shortcut_hint: None,
        },
        MenuItem::separator(),
        MenuItem {
            label: "Copy Path".into(),
            action: MenuAction::PickerCopyPath,
            enabled: has_path,
            shortcut_hint: None,
        },
    ]
}

/// Build the context menu for a right-click on the tab bar.
///
/// `more_than_one_tab` disables close actions when there is only one tab open.
///
/// ```rust
/// use hjkl_menu::{build_tab_menu, MenuAction};
///
/// let items = build_tab_menu(false);
/// assert!(!items[0].enabled, "CloseTab disabled when only one tab");
/// let items = build_tab_menu(true);
/// assert!(items[0].enabled);
/// ```
pub fn build_tab_menu(more_than_one_tab: bool) -> Vec<MenuItem> {
    vec![
        MenuItem {
            label: "Close Tab".into(),
            action: MenuAction::TabClose,
            enabled: more_than_one_tab,
            shortcut_hint: None,
        },
        MenuItem {
            label: "Close Other Tabs".into(),
            action: MenuAction::TabCloseOthers,
            enabled: more_than_one_tab,
            shortcut_hint: None,
        },
        MenuItem {
            label: "Close Tabs to the Right".into(),
            action: MenuAction::TabCloseRight,
            enabled: more_than_one_tab,
            shortcut_hint: None,
        },
        MenuItem {
            label: "Close Tabs to the Left".into(),
            action: MenuAction::TabCloseLeft,
            enabled: more_than_one_tab,
            shortcut_hint: None,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    // ── build_code_menu ─────────────────────────────────────────────────────

    #[test]
    fn build_code_menu_with_selection_enables_cut_copy() {
        let items = build_code_menu(true, false);
        assert!(items[0].enabled); // Cut
        assert!(items[1].enabled); // Copy
        assert!(items[2].enabled); // Paste
    }

    #[test]
    fn build_code_menu_no_selection_disables_cut_copy() {
        let items = build_code_menu(false, false);
        assert!(!items[0].enabled); // Cut
        assert!(!items[1].enabled); // Copy
        assert!(items[2].enabled); // Paste always enabled
    }

    #[test]
    fn build_code_menu_includes_lsp_items_when_lsp_attached() {
        let items = build_code_menu(false, true);
        let lsp_actions = [
            MenuAction::LspGotoDefinition,
            MenuAction::LspGotoReferences,
            MenuAction::LspHover,
            MenuAction::LspRename,
            MenuAction::LspCodeActions,
            MenuAction::LspFormat,
        ];
        for action in &lsp_actions {
            let item = items
                .iter()
                .find(|it| &it.action == action)
                .unwrap_or_else(|| panic!("{action:?} not found in menu"));
            assert!(
                item.enabled,
                "{action:?} should be enabled when has_lsp=true"
            );
        }
    }

    #[test]
    fn build_code_menu_disables_lsp_items_when_no_lsp() {
        let items = build_code_menu(false, false);
        let lsp_actions = [
            MenuAction::LspGotoDefinition,
            MenuAction::LspGotoReferences,
            MenuAction::LspHover,
            MenuAction::LspRename,
            MenuAction::LspCodeActions,
            MenuAction::LspFormat,
        ];
        for action in &lsp_actions {
            let item = items
                .iter()
                .find(|it| &it.action == action)
                .unwrap_or_else(|| panic!("{action:?} not found in menu"));
            assert!(
                !item.enabled,
                "{action:?} should be disabled when has_lsp=false"
            );
        }
    }

    #[test]
    fn build_code_menu_separator_layout() {
        let items = build_code_menu(true, true);
        let expected_order = [
            MenuAction::Cut,
            MenuAction::Copy,
            MenuAction::Paste,
            MenuAction::LspGotoDefinition,
            MenuAction::LspGotoReferences,
            MenuAction::LspHover,
            MenuAction::LspRename,
            MenuAction::LspCodeActions,
            MenuAction::LspFormat,
        ];
        let non_sep: Vec<&MenuAction> = items
            .iter()
            .filter(|it| it.action != MenuAction::Separator)
            .map(|it| &it.action)
            .collect();
        assert_eq!(non_sep.len(), expected_order.len());
        for (got, want) in non_sep.iter().zip(expected_order.iter()) {
            assert_eq!(*got, want, "order mismatch");
        }
        let sep_positions: Vec<usize> = items
            .iter()
            .enumerate()
            .filter(|(_, it)| it.action == MenuAction::Separator)
            .map(|(i, _)| i)
            .collect();
        assert_eq!(sep_positions.len(), 2, "expected exactly 2 separators");
        assert_eq!(items[sep_positions[0]].action, MenuAction::Separator);
        assert_eq!(items[sep_positions[0] - 1].action, MenuAction::Paste);
        assert_eq!(items[sep_positions[1] + 1].action, MenuAction::LspRename);
    }

    // ── build_gutter_menu (#114 P6) ─────────────────────────────────────────

    #[test]
    fn build_gutter_menu_with_diag_leads_with_diagnostic_detail() {
        let items = build_gutter_menu(true, GitHunkKind::None, true, false);
        assert_eq!(
            items[0].action,
            MenuAction::DiagnosticDetail,
            "gutter menu with a diagnostic must lead with Show Diagnostic"
        );
        // Code Actions appears and is enabled when LSP is attached.
        assert!(
            items
                .iter()
                .any(|it| it.action == MenuAction::LspCodeActions && it.enabled),
            "Code Actions must be enabled when LSP is attached"
        );
        // The standard Code menu is still appended below.
        assert!(
            items.iter().any(|it| it.action == MenuAction::Paste),
            "gutter menu must still include the Code actions"
        );
    }

    #[test]
    fn build_gutter_menu_code_actions_disabled_without_lsp() {
        let items = build_gutter_menu(true, GitHunkKind::None, false, false);
        let ca = items
            .iter()
            .find(|it| it.action == MenuAction::LspCodeActions)
            .expect("Code Actions present");
        assert!(!ca.enabled, "Code Actions disabled when no LSP attached");
    }

    #[test]
    fn build_gutter_menu_without_diag_is_plain_code_menu() {
        let gutter = build_gutter_menu(false, GitHunkKind::None, true, false);
        let code = build_code_menu(false, true);
        let g: Vec<&MenuAction> = gutter.iter().map(|it| &it.action).collect();
        let c: Vec<&MenuAction> = code.iter().map(|it| &it.action).collect();
        assert_eq!(g, c, "no diagnostic → identical to the Code menu");
        assert!(
            !gutter
                .iter()
                .any(|it| it.action == MenuAction::DiagnosticDetail),
            "no DiagnosticDetail row when the line has no diagnostic"
        );
    }

    #[test]
    fn build_gutter_menu_unstaged_offers_stage_and_revert() {
        let items = build_gutter_menu(false, GitHunkKind::Unstaged, false, false);
        assert!(items.iter().any(|it| it.action == MenuAction::GitStageHunk));
        assert!(
            items
                .iter()
                .any(|it| it.action == MenuAction::GitRevertHunk)
        );
        assert!(items.iter().any(|it| it.action == MenuAction::GitShowHunk));
        assert!(
            !items
                .iter()
                .any(|it| it.action == MenuAction::GitUnstageHunk),
            "unstaged hunk must not offer Unstage"
        );
    }

    #[test]
    fn build_gutter_menu_staged_offers_unstage_only() {
        let items = build_gutter_menu(false, GitHunkKind::Staged, false, false);
        assert!(
            items
                .iter()
                .any(|it| it.action == MenuAction::GitUnstageHunk)
        );
        assert!(items.iter().any(|it| it.action == MenuAction::GitShowHunk));
        assert!(
            !items.iter().any(|it| it.action == MenuAction::GitStageHunk),
            "staged hunk must not offer Stage"
        );
        assert!(
            !items
                .iter()
                .any(|it| it.action == MenuAction::GitRevertHunk),
            "staged hunk must not offer Revert (use Unstage)"
        );
    }

    // ── build_tab_menu ──────────────────────────────────────────────────────

    #[test]
    fn build_tab_menu_single_tab_disables_close() {
        let items = build_tab_menu(false);
        assert!(!items[0].enabled); // Close Tab
    }

    #[test]
    fn build_tab_menu_multi_tab_enables_close() {
        let items = build_tab_menu(true);
        assert!(items[0].enabled); // Close Tab
        assert!(items[1].enabled); // Close Other Tabs
    }

    // ── build_status_line_menu ──────────────────────────────────────────────

    #[test]
    fn build_status_line_menu_includes_filetype_info() {
        let items = build_status_line_menu("rust", Some("rust-analyzer"));
        let ft_item = &items[0];
        assert!(
            ft_item.label.contains("rust"),
            "first item label should contain 'rust', got {:?}",
            ft_item.label
        );
        assert!(
            !ft_item.enabled,
            "filetype info item must not be selectable"
        );
        assert_eq!(
            ft_item.action,
            MenuAction::Info,
            "filetype item uses Info action"
        );
    }

    #[test]
    fn build_status_line_menu_lsp_name_shown() {
        let items = build_status_line_menu("rust", Some("rust-analyzer"));
        let lsp_item = &items[1];
        assert!(
            lsp_item.label.contains("rust-analyzer"),
            "lsp item label should contain server name, got {:?}",
            lsp_item.label
        );
    }

    #[test]
    fn build_status_line_menu_restart_disabled_when_no_lsp() {
        let items = build_status_line_menu("(none)", None);
        let restart = items
            .iter()
            .find(|it| it.action == MenuAction::LspRestart)
            .expect("LspRestart item must exist");
        assert!(
            !restart.enabled,
            "LspRestart should be disabled when lsp_name is None"
        );
    }

    #[test]
    fn build_status_line_menu_restart_enabled_when_lsp_present() {
        let items = build_status_line_menu("rust", Some("rust-analyzer"));
        let restart = items
            .iter()
            .find(|it| it.action == MenuAction::LspRestart)
            .expect("LspRestart item must exist");
        assert!(
            restart.enabled,
            "LspRestart should be enabled when lsp_name is Some"
        );
    }

    #[test]
    fn build_status_line_menu_open_file_always_enabled() {
        let items = build_status_line_menu("(none)", None);
        let open = items
            .iter()
            .find(|it| it.action == MenuAction::OpenFilePicker)
            .expect("OpenFilePicker item must exist");
        assert!(open.enabled, "Open File… should always be enabled");
    }

    // ── build_split_border_menu ─────────────────────────────────────────────

    #[test]
    fn build_split_border_menu_has_equalize_and_close() {
        let items = build_split_border_menu();
        let non_sep: Vec<&MenuItem> = items.iter().filter(|it| !it.action.is_inert()).collect();
        assert_eq!(non_sep.len(), 2, "expected exactly 2 real items");
        assert_eq!(non_sep[0].action, MenuAction::WindowEqualize);
        assert_eq!(non_sep[1].action, MenuAction::WindowClose);
        assert!(non_sep[0].enabled);
        assert!(non_sep[1].enabled);
    }

    // ── build_picker_menu ───────────────────────────────────────────────────

    #[test]
    fn build_picker_menu_all_enabled_when_has_path() {
        let items = build_picker_menu(true);
        for it in &items {
            if it.action.is_inert() {
                continue;
            }
            assert!(
                it.enabled,
                "{:?} should be enabled when has_path=true",
                it.action
            );
        }
    }

    #[test]
    fn build_picker_menu_disables_path_items_when_no_path() {
        let items = build_picker_menu(false);
        let open = items
            .iter()
            .find(|it| it.action == MenuAction::PickerOpen)
            .unwrap();
        assert!(open.enabled, "PickerOpen should always be enabled");
        for action in &[
            MenuAction::PickerOpenSplit,
            MenuAction::PickerOpenVSplit,
            MenuAction::PickerOpenTab,
            MenuAction::PickerCopyPath,
        ] {
            let item = items
                .iter()
                .find(|it| &it.action == action)
                .unwrap_or_else(|| panic!("{action:?} not found"));
            assert!(
                !item.enabled,
                "{action:?} should be disabled when has_path=false"
            );
        }
    }
}
