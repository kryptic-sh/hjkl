//! Hover, from request to popup.

use std::time::Instant;

use crate::app::{
    App,
    LspPendingRequest,
};

use super::absolutize;
use super::position::col_to_wire;

/// Tracks how long the mouse has been stationary at a given terminal cell.
/// Used to fire the LSP `textDocument/hover` request after [`HOVER_DELAY`].
pub struct HoverTimer {
    /// Terminal cell (col, row) the mouse is resting on.
    pub cell: (u16, u16),
    /// When the mouse first arrived at this cell.
    pub started_at: Instant,
    /// `true` once we've fired the LSP hover RPC — prevents re-sending.
    pub request_sent: bool,
}

impl App {
    /// `K` — show hover info.
    pub(crate) fn lsp_hover(&mut self) {
        if !self.active().features.hover {
            return;
        }
        // In BLAME mode `K` shows the cursor line's commit message (the same
        // markdown popup), not an LSP symbol hover — the buffer is a read-only
        // blame view.
        if self.active_editor().is_blame() {
            let (row, col) = self.active_editor().cursor();
            let win_id = self.focused_window();
            let cell = crate::app::mouse::doc_to_cell(self, win_id, row, col).unwrap_or((0, 0));
            self.show_blame_commit_hover(row, cell);
            return;
        }
        self.lsp_send_goto("textDocument/hover", None, |buf, orig, _encoding| {
            LspPendingRequest::Hover {
                buffer_id: buf,
                origin: orig,
            }
        });
    }

    /// Mouse-hover variant: send `textDocument/hover` for an explicit doc
    /// position without moving the cursor. Used by the Phase 5 hover-popup
    /// timer so the user's cursor stays in place.
    ///
    /// `doc_col` is a char-index column (same convention as the cursor);
    /// converted to the active server's wire units before sending (audit R2,
    /// UTF-16 fix) — no encoding needs to be remembered for the response
    /// since hover results carry no position we convert back.
    pub(crate) fn lsp_hover_at_doc(&mut self, doc_row: usize, doc_col: usize) {
        if !self.active().features.hover {
            return;
        }
        if self.lsp.is_none() {
            return; // LSP not running — silently skip mouse hover
        }
        if !self.lsp_active_supports("/hoverProvider") {
            return; // server can't hover — silently skip (mouse-idle fire)
        }
        let slot = self.active();
        let path = match slot.filename.as_ref() {
            Some(p) => absolutize(p),
            None => return,
        };
        let Ok(uri) = hjkl_lsp::uri::from_path(&path) else {
            return;
        };
        let buffer_id = slot.buffer_id as hjkl_lsp::BufferId;
        let encoding = self.active_position_encoding();
        let line = hjkl_buffer::rope_line_str(&self.active_editor().buffer().rope(), doc_row);
        let wire_col = col_to_wire(&line, doc_col, encoding);
        let params = serde_json::json!({
            "textDocument": { "uri": uri.as_str() },
            "position": { "line": doc_row as u32, "character": wire_col },
        });
        let request_id = self.lsp_alloc_request_id();
        let pending = LspPendingRequest::HoverAtMouse {
            buffer_id,
            origin: (doc_row, doc_col),
        };
        self.lsp_pending.insert(request_id, pending);
        if let Some(mgr) = self.lsp.as_ref() {
            mgr.send_request(request_id, buffer_id, "textDocument/hover", params);
        }
    }

    /// Handle a hover response (K-key) — show the compact cursor-anchored hover
    /// popup, the same widget mouse hover uses (content-sized, not an 80%×60%
    /// modal). `origin` is the cursor's doc `(row, col)` from the request.
    pub(crate) fn handle_hover_response(
        &mut self,
        _buffer_id: hjkl_lsp::BufferId,
        origin: (usize, usize),
        result: Result<serde_json::Value, hjkl_lsp::RpcError>,
    ) {
        let val = match result {
            Ok(v) => v,
            Err(e) => {
                self.bus.error(format!("LSP hover: {}", e.message));
                return;
            }
        };
        if val.is_null() {
            self.bus.warn("no hover info");
            return;
        }
        let hover: lsp_types::Hover = match serde_json::from_value(val) {
            Ok(h) => h,
            Err(_) => {
                self.bus.error("LSP hover: could not parse response");
                return;
            }
        };
        let text = extract_hover_markdown(&hover.contents);
        if text.trim().is_empty() {
            self.bus.warn("no hover info");
        } else {
            // Anchor at the cursor cell and reuse the mouse-hover popup so K
            // and mouse hover share the same compact, content-sized rendering.
            let win_id = self.focused_window();
            let (doc_row, doc_col) = origin;
            let cell =
                crate::app::mouse::doc_to_cell(self, win_id, doc_row, doc_col).unwrap_or((0, 0));
            self.hover_popup = Some(hjkl_hover::HoverState::new(
                text,
                hjkl_hover::HoverAnchor::new(cell.0, cell.1),
            ));
        }
    }

    /// Handle a mouse-hover response — set `hover_popup` if the timer is
    /// still armed at the same cell. Drops the result if the user moved.
    pub(crate) fn handle_hover_at_mouse_response(
        &mut self,
        _buffer_id: hjkl_lsp::BufferId,
        _origin: (usize, usize),
        result: Result<serde_json::Value, hjkl_lsp::RpcError>,
    ) {
        // Drop the response if a blocking overlay (context menu, picker,
        // command field) opened while the RPC was in flight — the popup
        // would render through the overlay onto the buffer text behind it.
        if self.overlay_active() {
            return;
        }
        // Only show the popup when the timer is still armed and the RPC was
        // sent from it (guard against stale in-flight requests).
        let timer_cell = match &self.hover_timer {
            Some(t) if t.request_sent => t.cell,
            _ => return, // user moved before the response arrived
        };

        // Silently drop errors for mouse hover.
        let Ok(val) = result else { return };
        if val.is_null() {
            return; // no hover info — don't show an empty popup
        }
        let hover: lsp_types::Hover = match serde_json::from_value(val) {
            Ok(h) => h,
            Err(_) => return,
        };
        let text = extract_hover_markdown(&hover.contents);
        if text.trim().is_empty() {
            return;
        }
        self.hover_popup = Some(hjkl_hover::HoverState::new(
            text,
            hjkl_hover::HoverAnchor::new(timer_cell.0, timer_cell.1),
        ));
    }
}

/// Extract raw markdown from LSP hover contents for rendering by
/// `hjkl-markdown-tui` (K-key popup and mouse hover popup paths).
///
/// `MarkedString::LanguageString` is wrapped in a CommonMark fenced block so
/// the markdown renderer can syntax-highlight it.
fn extract_hover_markdown(contents: &lsp_types::HoverContents) -> String {
    match contents {
        lsp_types::HoverContents::Scalar(ms) => marked_string_to_md(ms),
        lsp_types::HoverContents::Array(items) => items
            .iter()
            .map(marked_string_to_md)
            .collect::<Vec<_>>()
            .join("\n\n"),
        // MarkupContent: already markdown (or plain text for `kind = "plaintext"`).
        lsp_types::HoverContents::Markup(mc) => mc.value.clone(),
    }
}

fn marked_string_to_md(ms: &lsp_types::MarkedString) -> String {
    match ms {
        // Plain string — pass through as-is; valid CommonMark.
        lsp_types::MarkedString::String(s) => s.clone(),
        // Language-annotated snippet — wrap in a fenced code block.
        lsp_types::MarkedString::LanguageString(ls) => {
            format!("```{}\n{}\n```", ls.language, ls.value)
        }
    }
}
