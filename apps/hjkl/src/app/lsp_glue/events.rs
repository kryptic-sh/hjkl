//! Draining the events the language servers send.

use hjkl_buffer_tui::Sign;
use ratatui::style::{
    Color,
    Modifier,
    Style,
};

use crate::app::{
    App,
    DiagSeverity,
    LspDiag,
    LspPendingRequest,
    LspServerInfo,
};

use super::position::wire_to_col;

/// Default timeout before the sweep drops an unanswered pending request
/// (clearing the status spinner). Generous enough for a cold rust-analyzer
/// goto, short enough that a dead/misconfigured server doesn't spin forever.
const LSP_REQUEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);

/// Shorter timeout for auto-fired completion: it should feel instant, and the
/// popup already shows buffer words, so an unresponsive server (e.g. taplo on
/// TOML) shouldn't keep the spinner lit for long.
const LSP_AUTO_COMPLETION_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

/// Per-request timeout used by the stale-pending sweep.
fn pending_request_timeout(req: &LspPendingRequest) -> std::time::Duration {
    match req {
        LspPendingRequest::Completion { auto: true, .. } => LSP_AUTO_COMPLETION_TIMEOUT,
        _ => LSP_REQUEST_TIMEOUT,
    }
}

/// Convert a `lsp_types::DiagnosticSeverity` to our `DiagSeverity`.
fn convert_severity(s: Option<lsp_types::DiagnosticSeverity>) -> DiagSeverity {
    match s {
        Some(lsp_types::DiagnosticSeverity::ERROR) => DiagSeverity::Error,
        Some(lsp_types::DiagnosticSeverity::WARNING) => DiagSeverity::Warning,
        Some(lsp_types::DiagnosticSeverity::INFORMATION) => DiagSeverity::Info,
        Some(lsp_types::DiagnosticSeverity::HINT) => DiagSeverity::Hint,
        _ => DiagSeverity::Error, // default unknown to Error
    }
}

/// Style for a gutter sign by severity.
fn severity_sign(sev: DiagSeverity) -> (char, Style) {
    match sev {
        DiagSeverity::Error => (
            'E',
            Style::default().fg(Color::Red).add_modifier(Modifier::BOLD),
        ),
        DiagSeverity::Warning => (
            'W',
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        ),
        DiagSeverity::Info => ('I', Style::default().fg(Color::Blue)),
        DiagSeverity::Hint => ('H', Style::default().fg(Color::Cyan)),
    }
}

/// Priority for gutter signs by severity (lower number = higher priority).
fn severity_priority(sev: DiagSeverity) -> u8 {
    match sev {
        DiagSeverity::Error => 100,
        DiagSeverity::Warning => 80,
        DiagSeverity::Info => 60,
        DiagSeverity::Hint => 40,
    }
}

impl App {
    /// Drain all pending LSP events and dispatch them.
    /// Called at the top of every event-loop iteration.
    pub fn drain_lsp_events(&mut self) {
        // Collect events first to avoid holding the borrow on self.lsp
        // while we mutate self in handlers.
        let events: Vec<hjkl_lsp::LspEvent> = if let Some(ref mgr) = self.lsp {
            let mut v = Vec::new();
            while let Some(evt) = mgr.try_recv_event() {
                v.push(evt);
            }
            v
        } else {
            return;
        };

        for evt in events {
            match evt {
                hjkl_lsp::LspEvent::ServerInitialized { key, capabilities } => {
                    tracing::info!(?key, "lsp server initialized");
                    self.lsp_state.insert(
                        key,
                        LspServerInfo {
                            initialized: true,
                            capabilities,
                        },
                    );
                }
                hjkl_lsp::LspEvent::ServerExited { key, status } => {
                    tracing::warn!(?key, ?status, "lsp server exited");
                    self.lsp_state.remove(&key);
                    if let Some(mgr) = &self.lsp {
                        mgr.server_exited(key);
                    }
                }
                hjkl_lsp::LspEvent::Notification {
                    key,
                    method,
                    params,
                } => {
                    tracing::debug!(?key, method, "lsp notification");
                    if method == "textDocument/publishDiagnostics" {
                        // The server that emitted this notification IS `key`
                        // — look its negotiated encoding up directly rather
                        // than via a slot/language detour (audit R2, UTF-16
                        // fix).
                        let encoding = self
                            .lsp_state
                            .get(&key)
                            .map(|info| {
                                hjkl_lsp::PositionEncoding::from_capabilities(&info.capabilities)
                            })
                            .unwrap_or_default();
                        self.handle_publish_diagnostics(params, encoding);
                    }
                }
                hjkl_lsp::LspEvent::Response { request_id, result } => {
                    tracing::debug!(request_id, "lsp response");
                    self.handle_lsp_answer(request_id, result);
                }
            }
        }

        // Drop pending requests whose server exited or never answered, so the
        // "LSP:…" status spinner can't hang forever (e.g. a misconfigured TOML
        // server that exits without responding).
        self.sweep_stale_lsp_pending_at(std::time::Instant::now());
    }

    /// Handle the response to request `request_id`, if it is still pending.
    pub(crate) fn handle_lsp_answer(
        &mut self,
        request_id: i64,
        result: Result<serde_json::Value, hjkl_lsp::RpcError>,
    ) {
        let documents = self.lsp.as_ref().and_then(|mgr| {
            let sent = mgr.take_sent_documents(request_id)?;
            Some(
                sent.into_iter()
                    .map(|(uri, document)| (uri, (document.version, document.buffer_id)))
                    .collect(),
            )
        });
        let Some(mut pending) = self.lsp_pending.remove(&request_id) else {
            return;
        };
        if let Some(basis) = pending.edit_basis_mut() {
            basis.server_documents = documents;
        }
        self.handle_lsp_response(pending, result);
    }

    /// Stamp newly-seen pending requests with `now`, then drop any that have
    /// outlived their per-request timeout (or whose id is no longer pending).
    /// Split from the wall-clock so it can be unit-tested with a controlled
    /// clock.
    pub(crate) fn sweep_stale_lsp_pending_at(&mut self, now: std::time::Instant) {
        // Record first-sight time for any request not yet tracked.
        let ids: Vec<i64> = self.lsp_pending.keys().copied().collect();
        for id in ids {
            self.lsp_pending_seen_at.entry(id).or_insert(now);
        }
        // Collect ids to drop: resolved (no longer pending) or timed out.
        let mut drop_ids: Vec<i64> = Vec::new();
        for (id, seen) in self.lsp_pending_seen_at.iter() {
            let timed_out = match self.lsp_pending.get(id) {
                Some(req) => now.saturating_duration_since(*seen) >= pending_request_timeout(req),
                None => true, // already resolved — clean up its timestamp
            };
            if timed_out {
                drop_ids.push(*id);
            }
        }
        for id in drop_ids {
            if self.lsp_pending.remove(&id).is_some() {
                tracing::warn!(request_id = id, "lsp request timed out; dropping pending");
            }
            self.lsp_pending_seen_at.remove(&id);
        }
    }

    /// Handle a `textDocument/publishDiagnostics` notification.
    ///
    /// `encoding` is the negotiated encoding of the server that sent this
    /// notification; every diagnostic's `range` is converted from that
    /// server's wire units to hjkl's internal char-index columns before
    /// being stored on `LspDiag` (audit R2, UTF-16 fix) — every downstream
    /// consumer (cursor-jump navigation, gutter/underline overlays,
    /// `:LspDiagnostics` entries) already expects char-index columns per
    /// `LspDiag`'s doc comment; only the population site was wrong.
    pub(crate) fn handle_publish_diagnostics(
        &mut self,
        params: serde_json::Value,
        encoding: hjkl_lsp::PositionEncoding,
    ) {
        let parsed: lsp_types::PublishDiagnosticsParams = match serde_json::from_value(params) {
            Ok(p) => p,
            Err(e) => {
                tracing::warn!("publishDiagnostics: failed to parse: {e}");
                return;
            }
        };

        // Convert the LSP URI to a PathBuf for slot matching.
        // lsp_types::Uri is a newtype around url::Url.
        let uri_url: url::Url = match url::Url::parse(parsed.uri.as_str()) {
            Ok(u) => u,
            Err(e) => {
                tracing::warn!("publishDiagnostics: bad URI: {e}");
                return;
            }
        };
        let Some(uri_path) = hjkl_lsp::uri::to_path(&uri_url) else {
            tracing::debug!("publishDiagnostics: non-file URI, skipping");
            return;
        };

        let Some(slot_idx) = self.slot_for_path(&uri_path, None) else {
            tracing::debug!("publishDiagnostics: no matching slot for {:?}", uri_path);
            return;
        };

        // Convert LSP diagnostics to our internal format.
        let mut lsp_diags: Vec<LspDiag> = Vec::new();
        let mut sign_map: std::collections::HashMap<usize, (DiagSeverity, char, Style, u8)> =
            std::collections::HashMap::new();
        let rope = self.slots[slot_idx].buffer().rope();
        // The server's text can have one row more than the buffer, the empty
        // one after the final newline. Show its start at the end of the last
        // row, where the reader can see it.
        let extra_row = self
            .lsp_server_has_final_newline(slot_idx)
            .then(|| rope.len_lines());
        let in_buffer = |position: lsp_types::Position| -> (usize, usize) {
            let row = position.line as usize;
            if Some(row) == extra_row {
                let last = rope.len_lines().saturating_sub(1);
                let col = hjkl_buffer::rope_line_str(&rope, last).chars().count();
                return (last, col);
            }
            // Convert wire units -> char index using this line's CURRENT text.
            // Falls back to the raw wire value when the row is out of range (a
            // server reporting a diagnostic past EOF, or racing a concurrent
            // truncation): reading a nonexistent line would panic, and a
            // column on an already-nonsensical row is moot either way.
            let col = if row < rope.len_lines() {
                wire_to_col(
                    &hjkl_buffer::rope_line_str(&rope, row),
                    position.character,
                    encoding,
                )
            } else {
                position.character as usize
            };
            (row, col)
        };

        for d in &parsed.diagnostics {
            let (start_row, start_col) = in_buffer(d.range.start);
            let (end_row, end_col) = in_buffer(d.range.end);
            let severity = convert_severity(d.severity);
            let code = d.code.as_ref().map(|c| match c {
                lsp_types::NumberOrString::Number(n) => n.to_string(),
                lsp_types::NumberOrString::String(s) => s.clone(),
            });
            let source = d.source.clone();

            lsp_diags.push(LspDiag {
                start_row,
                start_col,
                end_row,
                end_col,
                severity,
                message: d.message.clone(),
                source,
                code,
                range: d.range,
            });

            // For the gutter sign: highest-priority severity per row wins.
            let prio = severity_priority(severity);
            let entry = sign_map
                .entry(start_row)
                .or_insert_with(|| (severity, 'E', Style::default(), 0));
            if prio > entry.3 {
                let (ch, style) = severity_sign(severity);
                *entry = (severity, ch, style, prio);
            }
        }

        // Build gutter signs from the map.
        let diag_signs_lsp: Vec<Sign> = sign_map
            .into_iter()
            .map(|(row, (_, ch, style, priority))| Sign {
                row,
                ch,
                style,
                priority,
            })
            .collect();

        tracing::debug!(
            slot = slot_idx,
            n_diags = lsp_diags.len(),
            n_signs = diag_signs_lsp.len(),
            "lsp publishDiagnostics applied"
        );
        let slot = &mut self.slots[slot_idx];
        slot.lsp_diags = lsp_diags;
        slot.diag_signs_lsp = diag_signs_lsp;
    }

    /// Dispatch a received LSP response to the appropriate handler.
    pub(crate) fn handle_lsp_response(
        &mut self,
        pending: LspPendingRequest,
        result: Result<serde_json::Value, hjkl_lsp::RpcError>,
    ) {
        match pending {
            LspPendingRequest::GotoDefinition {
                buffer_id,
                origin,
                encoding,
            } => {
                self.handle_goto_response(buffer_id, origin, result, "definition", encoding);
            }
            LspPendingRequest::GotoDeclaration {
                buffer_id,
                origin,
                encoding,
            } => {
                self.handle_goto_response(buffer_id, origin, result, "declaration", encoding);
            }
            LspPendingRequest::GotoTypeDefinition {
                buffer_id,
                origin,
                encoding,
            } => {
                self.handle_goto_response(buffer_id, origin, result, "type definition", encoding);
            }
            LspPendingRequest::GotoImplementation {
                buffer_id,
                origin,
                encoding,
            } => {
                self.handle_goto_response(buffer_id, origin, result, "implementation", encoding);
            }
            LspPendingRequest::GotoReferences {
                buffer_id,
                origin,
                encoding,
            } => {
                self.handle_references_response(buffer_id, origin, result, encoding);
            }
            LspPendingRequest::Hover { buffer_id, origin } => {
                self.handle_hover_response(buffer_id, origin, result);
            }
            LspPendingRequest::HoverAtMouse { buffer_id, origin } => {
                self.handle_hover_at_mouse_response(buffer_id, origin, result);
            }
            LspPendingRequest::Completion {
                buffer_id,
                anchor_row,
                anchor_col,
                auto,
            } => {
                self.handle_completion_response(buffer_id, anchor_row, anchor_col, auto, result);
            }
            LspPendingRequest::CodeAction {
                buffer_id,
                anchor_row,
                anchor_col,
                basis,
            } => {
                self.handle_code_action_response(buffer_id, anchor_row, anchor_col, result, basis);
            }
            LspPendingRequest::Rename {
                buffer_id,
                anchor_row,
                anchor_col,
                new_name,
                basis,
            } => {
                self.handle_rename_response(
                    buffer_id, anchor_row, anchor_col, new_name, result, basis,
                );
            }
            LspPendingRequest::Format {
                buffer_id,
                range,
                basis,
            } => {
                self.handle_format_response(buffer_id, range, result, basis);
            }
        }
    }
}
