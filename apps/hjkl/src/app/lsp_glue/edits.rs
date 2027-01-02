//! Editing buffers on a language server's behalf.

use serde_json::json;

use crate::app::{
    App,
    DiagSeverity,
    LspPendingRequest,
};

use super::absolutize;
use super::position::{
    row_col_to_wire,
    wire_position_to_pos,
};

/// Apply one document's text edits, whose ranges all refer to the text the
/// server holds: the text `view` holds, followed by a newline when
/// `final_newline` is set. `encoding` gives the ranges' units. The buffer is
/// left holding what loading the resulting file would.
fn apply_text_edits(
    view: &mut hjkl_buffer::View,
    edits: Vec<lsp_types::TextEdit>,
    encoding: hjkl_lsp::PositionEncoding,
    final_newline: bool,
) {
    use hjkl_engine::{
        BufferEdit,
        Pos,
    };

    let rope = view.rope();
    let last_row = rope.len_lines().saturating_sub(1);
    let ended_in_lf = rope.len_chars() > 0 && rope.char(rope.len_chars() - 1) == '\n';
    // A position on the row after the final newline needs that newline in the
    // buffer while the edits apply. A `\r` before it makes the two one break,
    // so the empty row the buffer has after the `\r` is that row.
    let ends_in_cr = rope.len_chars() > 0 && rope.char(rope.len_chars() - 1) == '\r';
    let text_rows = if ends_in_cr {
        last_row
    } else {
        rope.len_lines()
    };
    let added_newline = final_newline
        && edits
            .iter()
            .any(|te| te.range.start.line.max(te.range.end.line) as usize >= text_rows);
    if added_newline {
        let col = hjkl_buffer::rope_line_str(&rope, last_row).chars().count();
        BufferEdit::insert_at(view, Pos::new(last_row as u32, col as u32), "\n");
    }

    // Resolve every range before the first edit: a column past the end of its
    // line means the line's end as the server saw it.
    let rope = view.rope();
    let resolve =
        |p: lsp_types::Position| wire_position_to_pos(&rope, p.line, p.character, encoding);
    let mut resolved: Vec<(std::ops::Range<Pos>, String)> = edits
        .into_iter()
        .map(|te| {
            let start = resolve(te.range.start);
            // An inverted range inserts at its start.
            let end = resolve(te.range.end).max(start);
            (start..end, te.new_text)
        })
        .collect();

    // Latest end first, so that no edit moves a position still to be used, and
    // latest start first among equal ends, so that an insert goes in before the
    // replacement ending where it stands. The sort is stable: reversing first
    // applies edits with the same range last-first, which leaves their texts in
    // array order, as the LSP specification asks of inserts at one position.
    resolved.reverse();
    resolved.sort_by_key(|(range, _)| std::cmp::Reverse((range.end, range.start)));
    for (range, new_text) in resolved {
        BufferEdit::replace_range(view, range, &new_text);
    }

    // Loading a file drops its final newline. Drop the one added above, or,
    // where the server's text had none, one the edits have left at its end. A
    // newline that was never added is still outside the buffer.
    if added_newline || (!final_newline && !ended_in_lf) {
        let rope = view.rope();
        if rope.len_chars() > 0 && rope.char(rope.len_chars() - 1) == '\n' {
            let rows = rope.len_lines();
            let col = hjkl_buffer::rope_line_str(&rope, rows - 2).chars().count();
            let from = Pos::new(rows as u32 - 2, col as u32);
            BufferEdit::delete_range(view, from..Pos::new(rows as u32 - 1, 0));
        }
    }
}

/// The plain text edits `edit` carries, one entry for each time it names a
/// document, in its order. Annotated edits and file operations are left out.
///
/// # Errors
///
/// A URI that does not parse.
fn document_edits(
    edit: lsp_types::WorkspaceEdit,
) -> Result<Vec<(url::Url, Vec<lsp_types::TextEdit>)>, String> {
    // Collect (url, Vec<TextEdit>) pairs from either .changes or .document_changes.
    let mut file_edits: Vec<(url::Url, Vec<lsp_types::TextEdit>)> = Vec::new();

    if let Some(doc_changes) = edit.document_changes {
        match doc_changes {
            lsp_types::DocumentChanges::Edits(edits) => {
                for tde in edits {
                    let url: url::Url = url::Url::parse(tde.text_document.uri.as_str())
                        .map_err(|e| format!("bad URI: {e}"))?;
                    let text_edits: Vec<lsp_types::TextEdit> = tde
                        .edits
                        .into_iter()
                        .filter_map(|e| match e {
                            lsp_types::OneOf::Left(te) => Some(te),
                            lsp_types::OneOf::Right(_) => None, // skip annotated edits
                        })
                        .collect();
                    file_edits.push((url, text_edits));
                }
            }
            lsp_types::DocumentChanges::Operations(ops) => {
                for op in ops {
                    match op {
                        lsp_types::DocumentChangeOperation::Edit(tde) => {
                            let url: url::Url = url::Url::parse(tde.text_document.uri.as_str())
                                .map_err(|e| format!("bad URI: {e}"))?;
                            let text_edits: Vec<lsp_types::TextEdit> = tde
                                .edits
                                .into_iter()
                                .filter_map(|e| match e {
                                    lsp_types::OneOf::Left(te) => Some(te),
                                    lsp_types::OneOf::Right(_) => None,
                                })
                                .collect();
                            file_edits.push((url, text_edits));
                        }
                        lsp_types::DocumentChangeOperation::Op(_) => {
                            // TODO: file create/rename/delete not supported in Phase 5.
                        }
                    }
                }
            }
        }
    } else if let Some(changes) = edit.changes {
        for (uri, edits) in changes {
            let url: url::Url =
                url::Url::parse(uri.as_str()).map_err(|e| format!("bad URI: {e}"))?;
            file_edits.push((url, edits));
        }
    }

    Ok(file_edits)
}

/// The edits of one document: its URL, the path it names if it names a
/// file, and every edit aimed at it.
struct FileEdits {
    url: url::Url,
    path: Option<std::path::PathBuf>,
    edits: Vec<lsp_types::TextEdit>,
}

/// Join the entries that name one file, in the order of their first
/// appearance.
fn merge_by_file(file_edits: Vec<(url::Url, Vec<lsp_types::TextEdit>)>) -> Vec<FileEdits> {
    // Merge entries that name the SAME file before applying anything.
    // `documentChanges` is a JSON array and the spec lets a server emit
    // several `TextDocumentEdit`s for one document, every one with ranges
    // computed against the ORIGINAL document. `apply_text_edits` keeps
    // applied edits from shifting queued ones only within one call, so
    // applying a second entry on its own would land at stale offsets and
    // silently corrupt the buffer. Concatenating a file's entries puts all
    // of its edits in one call. Keep the entries in their order: it
    // decides the order of the texts that inserts at one position leave.
    //
    // Group on the RESOLVED PATH, not the raw URL string: two spellings
    // (percent-encoding, `..` segments) can name the same file. A URL
    // that resolves to no path can't be compared this way, so each such
    // entry stays its own group and still hits the `non-file URI` error of
    // `apply_workspace_edit_inner` with its own URL. First-appearance order is
    // preserved (no sort by path) so application order stays deterministic.
    let mut merged: Vec<FileEdits> = Vec::new();
    for (url, edits) in file_edits {
        let target_path = hjkl_lsp::uri::to_path(&url);
        let existing = target_path.as_ref().and_then(|tp| {
            merged
                .iter_mut()
                .find(|file| file.path.as_ref().is_some_and(|q| q == tp))
        });
        match existing {
            Some(file) => file.edits.extend(edits),
            None => merged.push(FileEdits {
                url,
                path: target_path,
                edits,
            }),
        }
    }
    merged
}

/// Whether `tp` lies in one of `workspace_roots`, as it is spelled or with
/// its symlinks resolved.
fn is_in_a_root(tp: &std::path::Path, workspace_roots: &[std::path::PathBuf]) -> bool {
    let canon = std::fs::canonicalize(tp).unwrap_or_else(|_| tp.to_path_buf());
    workspace_roots.iter().any(|r| {
        let rc = std::fs::canonicalize(r).unwrap_or_else(|_| r.clone());
        tp.starts_with(r) || canon.starts_with(&rc)
    })
}

impl App {
    // ── Code actions ──────────────────────────────────────────────────────

    /// `<leader>ca` — request code actions at the cursor.
    pub(crate) fn lsp_code_actions(&mut self) {
        if self.lsp.is_none() {
            self.bus
                .error("LSP: not enabled (set [lsp] enabled = true in config)");
            return;
        }
        if !self.lsp_active_supports("/codeActionProvider") {
            self.bus.error("LSP: server has no code-action support");
            return;
        }
        let slot = self.active();
        let path = match slot.filename.as_ref() {
            Some(p) => absolutize(p),
            None => {
                self.bus.error(
                    "LSP: no file open in this buffer (use :e <file> or open from the picker)",
                );
                return;
            }
        };
        let Some(uri) = hjkl_lsp::uri::from_path(&path).ok() else {
            self.bus.error("LSP: cannot build URI");
            return;
        };
        let cursor = self.active_editor().buffer().cursor();
        let encoding = self.active_position_encoding();
        let rope = self.active_editor().buffer().rope();
        let wire_col = row_col_to_wire(&rope, cursor.row, cursor.col, encoding);
        let row = cursor.row as u32;
        let buffer_id = slot.buffer_id as hjkl_lsp::BufferId;

        // Collect diagnostics that overlap the cursor position. The outgoing
        // `context` carries each range as the server sent it, so that the
        // server can match it with its own.
        let overlapping_diags: Vec<lsp_types::Diagnostic> = slot
            .lsp_diags
            .iter()
            .filter(|d| {
                let after_start = (cursor.row, cursor.col) >= (d.start_row, d.start_col);
                let before_end = cursor.row < d.end_row
                    || (cursor.row == d.end_row && cursor.col < d.end_col)
                    || (cursor.row == d.start_row && d.start_row == d.end_row);
                after_start && (before_end || cursor.row == d.start_row)
            })
            .map(|d| {
                let severity = match d.severity {
                    DiagSeverity::Error => Some(lsp_types::DiagnosticSeverity::ERROR),
                    DiagSeverity::Warning => Some(lsp_types::DiagnosticSeverity::WARNING),
                    DiagSeverity::Info => Some(lsp_types::DiagnosticSeverity::INFORMATION),
                    DiagSeverity::Hint => Some(lsp_types::DiagnosticSeverity::HINT),
                };
                let code = d.code.as_ref().map(|c| {
                    if let Ok(n) = c.parse::<i32>() {
                        lsp_types::NumberOrString::Number(n)
                    } else {
                        lsp_types::NumberOrString::String(c.clone())
                    }
                });
                lsp_types::Diagnostic {
                    range: d.range,
                    severity,
                    code,
                    source: d.source.clone(),
                    message: d.message.clone(),
                    ..Default::default()
                }
            })
            .collect();

        let params = json!({
            "textDocument": { "uri": uri.as_str() },
            "range": {
                "start": { "line": row, "character": wire_col },
                "end": { "line": row, "character": wire_col },
            },
            "context": {
                "diagnostics": overlapping_diags,
                "triggerKind": 1, // CodeActionTriggerKind::Invoked
            },
        });

        let request_id = self.lsp_alloc_request_id();
        self.lsp_pending.insert(
            request_id,
            LspPendingRequest::CodeAction {
                buffer_id,
                anchor_row: cursor.row,
                anchor_col: cursor.col,
                encoding,
            },
        );
        if let Some(mgr) = self.lsp.as_ref() {
            mgr.send_request(request_id, buffer_id, "textDocument/codeAction", params);
        }
    }

    /// Handle a `textDocument/codeAction` response.
    pub(crate) fn handle_code_action_response(
        &mut self,
        _buffer_id: hjkl_lsp::BufferId,
        _anchor_row: usize,
        _anchor_col: usize,
        result: Result<serde_json::Value, hjkl_lsp::RpcError>,
        encoding: hjkl_lsp::PositionEncoding,
    ) {
        let val = match result {
            Ok(v) => v,
            Err(e) => {
                self.bus.error(format!("LSP codeAction: {}", e.message));
                return;
            }
        };

        if val.is_null() {
            self.bus.warn("no code actions");
            return;
        }

        let actions: Vec<lsp_types::CodeActionOrCommand> = match serde_json::from_value(val) {
            Ok(a) => a,
            Err(_) => {
                self.bus.error("LSP codeAction: could not parse response");
                return;
            }
        };

        if actions.is_empty() {
            self.bus.warn("no code actions");
            return;
        }

        if actions.len() == 1 {
            let action = actions.into_iter().next().unwrap();
            self.apply_code_action_or_command(action, encoding);
            return;
        }

        // Multiple actions — open picker. Store actions in pending_code_actions
        // so the picker can index into them via ApplyCodeAction(i). The
        // encoding is stashed alongside since the picker selection (and thus
        // the eventual `apply_code_action_or_command` call) happens frames
        // later, well after this response handler returns.
        use crate::picker_action::AppAction;
        let entries: Vec<(String, AppAction)> = actions
            .iter()
            .enumerate()
            .map(|(i, action)| {
                let label = match action {
                    lsp_types::CodeActionOrCommand::CodeAction(ca) => ca.title.clone(),
                    lsp_types::CodeActionOrCommand::Command(cmd) => cmd.title.clone(),
                };
                (label, AppAction::ApplyCodeAction(i))
            })
            .collect();

        self.pending_code_actions = actions;
        self.pending_code_actions_encoding = encoding;
        let source = Box::new(crate::picker_sources::StaticListSource::new(
            "code actions".to_string(),
            entries,
        ));
        self.picker = Some(crate::picker::Picker::new(source));
    }

    /// Apply a single code action or command.
    pub(crate) fn apply_code_action_or_command(
        &mut self,
        item: lsp_types::CodeActionOrCommand,
        encoding: hjkl_lsp::PositionEncoding,
    ) {
        match item {
            lsp_types::CodeActionOrCommand::CodeAction(ca) => {
                // Apply workspace edit first, then execute command if present.
                if let Some(edit) = ca.edit {
                    match self.apply_workspace_edit(edit, encoding) {
                        Ok(count) => {
                            self.bus.info(format!("{count} files changed"));
                        }
                        Err(e) => {
                            self.bus.error(format!("LSP codeAction: {e}"));
                            return;
                        }
                    }
                }
                if let Some(cmd) = ca.command {
                    self.lsp_execute_command(&cmd.command, &cmd.arguments.unwrap_or_default());
                }
            }
            lsp_types::CodeActionOrCommand::Command(cmd) => {
                self.lsp_execute_command(&cmd.command, &cmd.arguments.unwrap_or_default());
            }
        }
    }

    /// Fire-and-forget `workspace/executeCommand`. Phase 5: no response handling.
    fn lsp_execute_command(&mut self, command: &str, args: &[serde_json::Value]) {
        let buffer_id = self.active().buffer_id as hjkl_lsp::BufferId;
        let request_id = self.lsp_alloc_request_id();
        let params = json!({
            "command": command,
            "arguments": args,
        });
        // Fire and forget — don't register a pending entry.
        if let Some(mgr) = self.lsp.as_ref() {
            mgr.send_request(request_id, buffer_id, "workspace/executeCommand", params);
        }
    }

    // ── WorkspaceEdit application ─────────────────────────────────────────

    /// The E21 refusal for editing slot `idx`, or `None` when it may be
    /// edited: `'modifiable'` is off, or a window showing the slot is in the
    /// read-only blame view. The focused slot reads its live editor's
    /// `modifiable`; another slot reads its settings template, which `:set`
    /// keeps in step. The blame overlay is per window, so any window showing
    /// the slot refuses, not just the focused one.
    pub(crate) fn slot_unmodifiable_reason(&self, idx: usize) -> Option<&'static str> {
        let modifiable = if idx == self.focused_slot_idx() {
            self.active_editor().is_modifiable()
        } else {
            self.slots[idx].settings().modifiable
        };
        if !modifiable {
            return Some(hjkl_engine::E21_NOMODIFIABLE);
        }
        self.windows_for_slot(idx)
            .into_iter()
            .any(|wid| self.window_editor(wid).view_mode() == hjkl_engine::ViewMode::Blame)
            .then_some(hjkl_engine::E21_BLAME_VIEW)
    }

    /// Apply a `WorkspaceEdit` to the open slots (and open new ones as needed).
    /// Returns the count of files changed on success, or an error string.
    ///
    /// `encoding` is the negotiated encoding of the server that produced
    /// `edit` — every `TextEdit.range` in it is relative to that ONE
    /// server's wire units, regardless of which file (and thus which
    /// server's own attached document) each edit targets, so a single
    /// encoding is correct for the whole call (audit R2, UTF-16 fix).
    pub(crate) fn apply_workspace_edit(
        &mut self,
        edit: lsp_types::WorkspaceEdit,
        encoding: hjkl_lsp::PositionEncoding,
    ) -> Result<usize, String> {
        let result = self.apply_workspace_edit_inner(edit, encoding);
        // Settle every slot the edit touched even when the inner body
        // returned early (e.g. a later entry naming a non-file URI), so the
        // slots edited before the error are still drained and notified.
        self.settle();
        result
    }

    fn apply_workspace_edit_inner(
        &mut self,
        edit: lsp_types::WorkspaceEdit,
        encoding: hjkl_lsp::PositionEncoding,
    ) -> Result<usize, String> {
        let file_edits = document_edits(edit)?;

        let file_edits = merge_by_file(file_edits);

        let workspace_roots = self.lsp_workspace_roots();
        let mut out_of_root: Vec<std::path::PathBuf> = Vec::new();

        // DISTINCT files, not entries — the caller reports this to the user as
        // "{count} files changed", and a server that split one file across two
        // `TextDocumentEdit`s must not inflate it.
        let count = file_edits.len();
        for FileEdits {
            url,
            path: target_path,
            edits,
        } in file_edits
        {
            // A server may direct edits at files OUTSIDE every workspace root
            // (e.g. `~/.bashrc`). Still apply them — buffers are not saved
            // automatically and legitimate multi-root / out-of-tree setups
            // exist — but record the path so the user gets a visible warning
            // before a hurried `:w` / `:wa` persists them.
            if let Some(ref tp) = target_path {
                let in_root = is_in_a_root(tp, &workspace_roots);
                if !in_root {
                    out_of_root.push(tp.clone());
                }
            }
            // Find or open the slot for this URI.
            let (slot_idx, opened) = if let Some(ref tp) = target_path {
                self.slot_for_edit(tp)?
            } else {
                return Err(format!("non-file URI: {url}"));
            };

            if edits.is_empty() {
                continue;
            }
            self.apply_to_slot(slot_idx, opened, edits, encoding)?;
        }

        self.warn_out_of_root(&out_of_root);

        Ok(count)
    }

    /// The directories a workspace edit is expected to stay within.
    fn lsp_workspace_roots(&self) -> Vec<std::path::PathBuf> {
        // Active LSP workspace roots, for the out-of-root warning.
        // When no server is tracked yet (`lsp_state` empty) fall back to the
        // process cwd so the containment check still means something.
        if self.lsp_state.is_empty() {
            std::env::current_dir().ok().into_iter().collect()
        } else {
            self.lsp_state.keys().map(|k| k.root.clone()).collect()
        }
    }

    /// The slot that holds `tp`, opening one when none does, and whether it
    /// was opened now.
    ///
    /// # Errors
    ///
    /// The file cannot be opened.
    fn slot_for_edit(&mut self, tp: &std::path::Path) -> Result<(usize, bool), String> {
        // Try to find an existing slot.
        let existing = self.slots.iter().position(|s| {
            s.filename.as_ref().is_some_and(|p| {
                let abs = if p.is_absolute() {
                    p.clone()
                } else {
                    std::env::current_dir().unwrap_or_default().join(p)
                };
                abs == tp
            })
        });
        match existing {
            Some(idx) => Ok((idx, false)),
            None => {
                let idx = self.open_new_slot(tp.to_path_buf())?;
                self.check_and_arm_opened_slot(idx);
                Ok((idx, true))
            }
        }
    }

    /// Apply one document's `edits` to slot `slot_idx` as one undo step.
    /// `opened` says the slot was opened for this edit.
    ///
    /// # Errors
    ///
    /// The slot may not be edited.
    fn apply_to_slot(
        &mut self,
        slot_idx: usize,
        opened: bool,
        edits: Vec<lsp_types::TextEdit>,
        encoding: hjkl_lsp::PositionEncoding,
    ) -> Result<(), String> {
        // A `nomodifiable` buffer or the blame view refuses the edit, as
        // every other mutation does: E21, no undo entry, no change.
        if let Some(reason) = self.slot_unmodifiable_reason(slot_idx) {
            return Err(reason.to_string());
        }
        // A file opened just now was read from the disk by the server,
        // before its `didOpen` reached it.
        let final_newline = if opened {
            self.slots[slot_idx].eol.newline_on_disk
        } else {
            self.lsp_server_has_final_newline(slot_idx)
        };
        // One undo step per touched slot for the whole batch.
        self.push_undo_for_slot(slot_idx);

        // This runs ONCE over every edit aimed at this file (merged by
        // `merge_by_file`), which is what makes the ordering hold across
        // entry boundaries too.
        apply_text_edits(
            self.slots[slot_idx].buffer_mut(),
            edits,
            encoding,
            final_newline,
        );
        // The edits bump `dirty_gen` only. Record them as a
        // content reset + dirty so settle resets the syntax tree, tells
        // the LSP (full sync) and clears `[New File]` for every touched
        // slot, focused or not.
        let view = self.slots[slot_idx].buffer_mut();
        view.set_pending_content_reset(true);
        view.mark_content_dirty();
        Ok(())
    }

    /// Warn about the files an edit reached outside the workspace roots, if any.
    fn warn_out_of_root(&mut self, out_of_root: &[std::path::PathBuf]) {
        if !out_of_root.is_empty() {
            let names = out_of_root
                .iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join(", ");
            self.bus.warn(format!(
                "LSP: workspace edit modified file(s) OUTSIDE the workspace root: {names} — review before saving"
            ));
        }
    }

    // ── Rename ────────────────────────────────────────────────────────────

    /// Send a `textDocument/rename` request.
    pub(crate) fn lsp_rename(&mut self, new_name: String) {
        if self.lsp.is_none() {
            self.bus
                .error("LSP: not enabled (set [lsp] enabled = true in config)");
            return;
        }
        if !self.lsp_active_supports("/renameProvider") {
            self.bus.error("LSP: server has no rename support");
            return;
        }
        let slot = self.active();
        let path = match slot.filename.as_ref() {
            Some(p) => absolutize(p),
            None => {
                self.bus.error(
                    "LSP: no file open in this buffer (use :e <file> or open from the picker)",
                );
                return;
            }
        };
        let Some(uri) = hjkl_lsp::uri::from_path(&path).ok() else {
            self.bus.error("LSP: cannot build URI");
            return;
        };
        let cursor = self.active_editor().buffer().cursor();
        let encoding = self.active_position_encoding();
        let rope = self.active_editor().buffer().rope();
        let wire_col = row_col_to_wire(&rope, cursor.row, cursor.col, encoding);
        let buffer_id = slot.buffer_id as hjkl_lsp::BufferId;

        let params = json!({
            "textDocument": { "uri": uri.as_str() },
            "position": { "line": cursor.row as u32, "character": wire_col },
            "newName": new_name,
        });

        let request_id = self.lsp_alloc_request_id();
        self.lsp_pending.insert(
            request_id,
            LspPendingRequest::Rename {
                buffer_id,
                anchor_row: cursor.row,
                anchor_col: cursor.col,
                new_name,
                encoding,
            },
        );
        if let Some(mgr) = self.lsp.as_ref() {
            mgr.send_request(request_id, buffer_id, "textDocument/rename", params);
        }
    }

    /// Handle a `textDocument/rename` response.
    pub(crate) fn handle_rename_response(
        &mut self,
        _buffer_id: hjkl_lsp::BufferId,
        _anchor_row: usize,
        _anchor_col: usize,
        _new_name: String,
        result: Result<serde_json::Value, hjkl_lsp::RpcError>,
        encoding: hjkl_lsp::PositionEncoding,
    ) {
        let val = match result {
            Ok(v) => v,
            Err(e) => {
                self.bus.error(format!("LSP rename: {}", e.message));
                return;
            }
        };

        if val.is_null() {
            self.bus.error("E: cannot rename here");
            return;
        }

        let workspace_edit: lsp_types::WorkspaceEdit = match serde_json::from_value(val) {
            Ok(we) => we,
            Err(_) => {
                self.bus.error("LSP rename: could not parse response");
                return;
            }
        };

        match self.apply_workspace_edit(workspace_edit, encoding) {
            Ok(count) => {
                self.bus.info(format!("renamed: {count} files changed"));
            }
            Err(e) => {
                self.bus.error(format!("LSP rename: {e}"));
            }
        }
    }

    // ── Format ────────────────────────────────────────────────────────────

    /// `:LspFormat` — send a `textDocument/formatting` request.
    pub(crate) fn lsp_format(&mut self) {
        if self.lsp.is_none() {
            self.bus
                .error("LSP: not enabled (set [lsp] enabled = true in config)");
            return;
        }
        if !self.lsp_active_supports("/documentFormattingProvider") {
            self.bus.error("LSP: server has no formatting support");
            return;
        }
        let slot = self.active();
        let path = match slot.filename.as_ref() {
            Some(p) => absolutize(p),
            None => {
                self.bus.error(
                    "LSP: no file open in this buffer (use :e <file> or open from the picker)",
                );
                return;
            }
        };
        let Some(uri) = hjkl_lsp::uri::from_path(&path).ok() else {
            self.bus.error("LSP: cannot build URI");
            return;
        };
        let buffer_id = slot.buffer_id as hjkl_lsp::BufferId;
        let tab_size = self.active_editor().settings().tabstop as u32;
        let insert_spaces = self.active_editor().settings().expandtab;

        let params = json!({
            "textDocument": { "uri": uri.as_str() },
            "options": {
                "tabSize": tab_size,
                "insertSpaces": insert_spaces,
            },
        });

        let encoding = self.active_position_encoding();
        let request_id = self.lsp_alloc_request_id();
        self.lsp_pending.insert(
            request_id,
            LspPendingRequest::Format {
                buffer_id,
                range: None,
                encoding,
            },
        );
        if let Some(mgr) = self.lsp.as_ref() {
            mgr.send_request(request_id, buffer_id, "textDocument/formatting", params);
        }
    }

    /// Handle a `textDocument/formatting` response.
    pub(crate) fn handle_format_response(
        &mut self,
        buffer_id: hjkl_lsp::BufferId,
        _range: Option<(usize, usize, usize, usize)>,
        result: Result<serde_json::Value, hjkl_lsp::RpcError>,
        encoding: hjkl_lsp::PositionEncoding,
    ) {
        let val = match result {
            Ok(v) => v,
            Err(e) => {
                self.bus.error(format!("LSP format: {}", e.message));
                return;
            }
        };

        if val.is_null() {
            self.bus.warn("no formatting changes");
            return;
        }

        let edits: Vec<lsp_types::TextEdit> = match serde_json::from_value(val) {
            Ok(e) => e,
            Err(_) => {
                self.bus.error("LSP format: could not parse response");
                return;
            }
        };

        if edits.is_empty() {
            self.bus.warn("no formatting changes");
            return;
        }

        // Find the slot matching buffer_id.
        let slot_idx = self
            .slots
            .iter()
            .position(|s| s.buffer_id as hjkl_lsp::BufferId == buffer_id);
        let Some(slot_idx) = slot_idx else {
            self.bus.error("LSP format: buffer no longer open");
            return;
        };

        // A `nomodifiable` buffer or the blame view refuses the format: E21,
        // no change and no undo entry.
        if let Some(reason) = self.slot_unmodifiable_reason(slot_idx) {
            self.bus.error(reason);
            return;
        }
        let final_newline = self.lsp_server_has_final_newline(slot_idx);
        // One undo step for the whole format.
        self.push_undo_for_slot(slot_idx);

        apply_text_edits(
            self.slots[slot_idx].buffer_mut(),
            edits,
            encoding,
            final_newline,
        );
        // The edits bump `dirty_gen` only; record the format as a
        // content reset + dirty so settle resets the syntax tree, tells the
        // LSP and clears `[New File]`.
        let view = self.slots[slot_idx].buffer_mut();
        view.set_pending_content_reset(true);
        view.mark_content_dirty();
        self.settle();

        self.bus.info("formatted");
    }
}

#[cfg(test)]
mod tests {
    /// A `WorkspaceEdit` targeting a file OUTSIDE every active LSP workspace
    /// root must still apply (buffers are never auto-saved, and multi-root /
    /// out-of-tree setups are legitimate) but must push a visible WARN toast
    /// naming the out-of-root file so the user is alerted before `:w`.
    #[test]
    #[allow(clippy::mutable_key_type)] // lsp_types::Uri interns via Cell internally
    fn workspace_edit_outside_root_warns() {
        use std::str::FromStr;

        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let victim = outside.path().join("victim.txt");
        std::fs::write(&victim, "hello\n").unwrap();

        let mut app = super::App::new(None, false, None, None).unwrap();
        // Pretend a server is running rooted at `root`.
        app.lsp_state.insert(
            hjkl_lsp::ServerKey {
                language: "rust".into(),
                root: root.path().to_path_buf(),
            },
            crate::app::LspServerInfo {
                initialized: true,
                capabilities: serde_json::Value::Null,
            },
        );

        let url = hjkl_lsp::uri::from_path(&victim).unwrap();
        let uri = lsp_types::Uri::from_str(url.as_str()).unwrap();
        let te = lsp_types::TextEdit {
            range: lsp_types::Range::new(
                lsp_types::Position::new(0, 0),
                lsp_types::Position::new(0, 5),
            ),
            new_text: "howdy".into(),
        };
        let mut changes = std::collections::HashMap::new();
        changes.insert(uri, vec![te]);
        let edit = lsp_types::WorkspaceEdit {
            changes: Some(changes),
            ..Default::default()
        };

        let applied = app
            .apply_workspace_edit(edit, hjkl_lsp::PositionEncoding::Utf8)
            .unwrap();
        assert_eq!(applied, 1, "the out-of-root edit must still be applied");

        let warned = app
            .bus
            .history()
            .any(|h| h.severity == hjkl_holler::Severity::Warn && h.body.contains("victim.txt"));
        assert!(warned, "expected a WARN toast naming the out-of-root file");
    }
}
