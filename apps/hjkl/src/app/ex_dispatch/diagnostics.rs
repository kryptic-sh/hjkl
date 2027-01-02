//! The LSP diagnostic commands.

use hjkl_info_popup::InfoPopup;

use super::super::App;

impl App {
    // ── LSP diagnostic navigation ─────────────────────────────────────────────

    /// `:LspDiagnostics` — open a picker listing all LSP diagnostics for the active buffer.
    pub(crate) fn open_diag_picker(&mut self) {
        let diags = self.active().lsp_diags.clone();
        if diags.is_empty() {
            self.bus.warn("no diagnostics");
            return;
        }

        let entries: Vec<crate::picker_sources::DiagEntry> = diags
            .iter()
            .map(|d| {
                let src = d.source.as_deref().unwrap_or("");
                let code = d.code.as_deref().unwrap_or("");
                let annotation = match (src, code) {
                    ("", "") => String::new(),
                    (s, "") | ("", s) => format!(" ({s})"),
                    (s, c) => format!(" ({s}[{c}])"),
                };
                crate::picker_sources::DiagEntry {
                    label: format!(
                        "{}:{} [{}]{} {}",
                        d.start_row + 1,
                        d.start_col + 1,
                        sev_label(d.severity),
                        annotation,
                        d.message.lines().next().unwrap_or("")
                    ),
                    start_row: d.start_row,
                    start_col: d.start_col,
                }
            })
            .collect();

        let source = Box::new(crate::picker_sources::DiagSource::new(entries));
        self.picker = Some(crate::picker::Picker::new(source));
    }

    /// Jump to the next diagnostic (optionally filtered by minimum severity).
    /// `severity` = `Some(Error)` means skip non-Error diags.
    pub(crate) fn lnext_severity(&mut self, severity: Option<super::super::DiagSeverity>) {
        let (row, col) = self.active_editor().cursor();
        // Clone data we need before any mutable borrow.
        let candidates: Vec<super::super::LspDiag> = self
            .active()
            .lsp_diags
            .iter()
            .filter(|d| severity.is_none_or(|s| d.severity <= s))
            .cloned()
            .collect();

        if candidates.is_empty() {
            self.bus.warn("no diagnostics");
            return;
        }

        // Find the first diag after the current cursor position; wrap around.
        let target = candidates
            .iter()
            .find(|d| (d.start_row, d.start_col) > (row, col))
            .or_else(|| candidates.first())
            .cloned();

        if let Some(d) = target {
            self.active_editor_mut()
                .jump_cursor(d.start_row, d.start_col);
            self.active_editor_mut().ensure_cursor_in_scrolloff();
            self.sync_viewport_from_editor();
            let msg = d.message.lines().next().unwrap_or("").to_string();
            self.bus
                .info(format!("[{}] {}", sev_label(d.severity), msg));
        }
    }

    /// Jump to the previous diagnostic (optionally filtered).
    pub(crate) fn lprev_severity(&mut self, severity: Option<super::super::DiagSeverity>) {
        let (row, col) = self.active_editor().cursor();
        let candidates: Vec<super::super::LspDiag> = self
            .active()
            .lsp_diags
            .iter()
            .filter(|d| severity.is_none_or(|s| d.severity <= s))
            .cloned()
            .collect();

        if candidates.is_empty() {
            self.bus.warn("no diagnostics");
            return;
        }

        // Find the last diag before the current cursor position; wrap around.
        let target = candidates
            .iter()
            .rev()
            .find(|d| (d.start_row, d.start_col) < (row, col))
            .or_else(|| candidates.last())
            .cloned();

        if let Some(d) = target {
            self.active_editor_mut()
                .jump_cursor(d.start_row, d.start_col);
            self.active_editor_mut().ensure_cursor_in_scrolloff();
            self.sync_viewport_from_editor();
            let msg = d.message.lines().next().unwrap_or("").to_string();
            self.bus
                .info(format!("[{}] {}", sev_label(d.severity), msg));
        }
    }

    /// Whether the active buffer has any LSP diagnostic that touches `row`
    /// (its span covers the row). Used by the gutter context menu (#114 P6)
    /// to decide whether to surface diagnostic-specific entries.
    pub(crate) fn diagnostic_on_row(&self, row: usize) -> bool {
        self.active()
            .lsp_diags
            .iter()
            .any(|d| d.start_row <= row && row <= d.end_row)
    }

    /// `<leader>d` — show all diagnostics overlapping the cursor in info popup.
    pub(crate) fn show_diag_at_cursor(&mut self) {
        let (row, col) = self.active_editor().cursor();
        let diags = &self.active().lsp_diags;
        let hits: Vec<_> = diags
            .iter()
            .filter(|d| {
                // Overlaps cursor if cursor falls within [start, end).
                let after_start = (row, col) >= (d.start_row, d.start_col);
                let before_end = (row, col) < (d.end_row, d.end_col)
                    || (row == d.end_row && d.end_col == 0 && row == d.start_row);
                after_start && (before_end || row == d.start_row)
            })
            .collect();

        if hits.is_empty() {
            self.bus.warn("no diagnostics at cursor");
            return;
        }

        let text = hits
            .iter()
            .map(|d| format!("[{}] {}", sev_label(d.severity), d.message))
            .collect::<Vec<_>>()
            .join("\n---\n");
        self.info_popup = Some(InfoPopup::new("diagnostics", text));
    }
}

/// Short severity label.
fn sev_label(s: super::super::DiagSeverity) -> &'static str {
    match s {
        super::super::DiagSeverity::Error => "E",
        super::super::DiagSeverity::Warning => "W",
        super::super::DiagSeverity::Info => "I",
        super::super::DiagSeverity::Hint => "H",
    }
}
