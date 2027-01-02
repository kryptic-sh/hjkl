//! LSP glue — bridges `App` state with `hjkl_lsp::LspManager`.

mod checks;
mod completion;
mod document;
mod edits;
mod events;
mod goto;
mod hover;
mod language;
mod notify;
mod position;
mod state;
mod workspace_edit;

use std::path::PathBuf;

use serde_json::json;

use super::{
    App,
    BufferSlot,
    canon_for_match,
};

pub use checks::EditBasis;
pub use completion::BufferWordsCache;
pub(super) use document::ServerDocument;
pub use hover::HoverTimer;
pub(super) use language::language_id_for_ext;
use position::row_col_to_wire;
pub use state::{
    DiagSeverity,
    LspDiag,
    LspPendingRequest,
    LspServerInfo,
};

/// Resolve a (possibly relative) buffer path against `current_dir` so the
/// resulting `PathBuf` is absolute. `url::Url::from_file_path` (used by
/// `hjkl_lsp::uri::from_path`) requires an absolute path; without this
/// helper, opening hjkl with a relative path like `apps/hjkl/src/main.rs`
/// silently fails to attach to the LSP server.
fn absolutize(p: &std::path::Path) -> PathBuf {
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir()
            .ok()
            .map_or_else(|| p.to_path_buf(), |cwd| cwd.join(p))
    }
}

/// JSON-pointer to the server-capability that gates an LSP request `method`,
/// or `None` for methods that need no capability check (e.g. notifications or
/// `workspace/executeCommand`). Used to skip requests a server can't service.
fn capability_pointer_for_method(method: &str) -> Option<&'static str> {
    Some(match method {
        "textDocument/definition" => "/definitionProvider",
        "textDocument/declaration" => "/declarationProvider",
        "textDocument/typeDefinition" => "/typeDefinitionProvider",
        "textDocument/implementation" => "/implementationProvider",
        "textDocument/references" => "/referencesProvider",
        "textDocument/hover" => "/hoverProvider",
        "textDocument/completion" => "/completionProvider",
        "textDocument/codeAction" => "/codeActionProvider",
        "textDocument/rename" => "/renameProvider",
        "textDocument/formatting" => "/documentFormattingProvider",
        _ => return None,
    })
}

impl App {
    /// The slot holding the file at `path`. One under that very name wins
    /// over one that only leads to the same file, and of several that
    /// `requester` names. Names are compared first, without a look at the file
    /// system.
    fn slot_for_path(
        &self,
        path: &std::path::Path,
        requester: Option<hjkl_lsp::BufferId>,
    ) -> Option<usize> {
        let find = |matches: &dyn Fn(&BufferSlot) -> bool| {
            requester
                .and_then(|id| {
                    self.slots.iter().position(|slot| {
                        slot.buffer_id as hjkl_lsp::BufferId == id && matches(slot)
                    })
                })
                .or_else(|| self.slots.iter().position(matches))
        };
        let name = absolutize(path);
        find(&|slot: &BufferSlot| {
            slot.filename
                .as_deref()
                .is_some_and(|other| absolutize(other) == name)
        })
        .or_else(|| {
            let target = canon_for_match(&name);
            find(&|slot: &BufferSlot| slot.resolved_file().as_ref() == Some(&target))
        })
    }

    /// Send `method` to the server of `buffer_id`, after the text it needs to
    /// answer: an ex line settles only after its last command.
    fn lsp_send_request(
        &mut self,
        request_id: i64,
        buffer_id: hjkl_lsp::BufferId,
        method: &str,
        params: serde_json::Value,
    ) {
        self.lsp_flush_changes();
        if let Some(mgr) = self.lsp.as_ref() {
            mgr.send_request(request_id, buffer_id, method, params);
        }
    }

    /// The initialized [`LspServerInfo`] for the server attached to
    /// `slot_idx`'s language, if any. Shared lookup used by both the
    /// incremental-sync capability gate and [`Self::position_encoding_for_slot`].
    fn lsp_server_info_for_slot(&self, slot_idx: usize) -> Option<&LspServerInfo> {
        let lang = self.slot_language_id(slot_idx)?;
        self.lsp_state
            .iter()
            .find(|(k, _)| k.language == lang)
            .map(|(_, info)| info)
    }

    /// True when an *initialized* LSP server for the active buffer's language
    /// advertises the capability at `pointer` (a JSON pointer such as
    /// `"/completionProvider"`). A capability explicitly set to `false` counts
    /// as unsupported.
    ///
    /// Gating requests on this prevents queuing a pending request that the
    /// server will never answer — either because it hasn't finished its
    /// `initialize` handshake or because it doesn't implement the feature.
    /// Without it, an auto-fired request (e.g. completion on every keystroke to
    /// a TOML server with no completion support) leaves the "LSP:…" status
    /// spinner stuck.
    fn lsp_active_supports(&self, pointer: &str) -> bool {
        let Some(lang) = self.slot_language_id(self.focused_slot_idx()) else {
            return false;
        };
        self.lsp_state.iter().any(|(k, info)| {
            k.language == lang
                && info.initialized
                && info
                    .capabilities
                    .pointer(pointer)
                    .is_some_and(|v| *v != serde_json::Value::Bool(false))
        })
    }

    /// LSP server name for the active buffer, if one is attached.
    ///
    /// Returns the `language` string from the first matching [`ServerKey`]
    /// in `lsp_state` (which doubles as the server name in the simple
    /// one-server-per-language setup used today).
    pub(crate) fn active_lsp_server_name(&self) -> Option<String> {
        self.lsp.as_ref()?;
        let lang = self.slot_language_id(self.focused_slot_idx())?;
        self.lsp_state
            .keys()
            .find(|k| k.language == lang)
            .map(|k| k.language.clone())
    }

    /// Gracefully shut down the LSP subsystem, if one is attached.
    ///
    /// Takes `self.lsp` (leaving `None` behind) and calls
    /// [`hjkl_lsp::LspManager::shutdown`], which sends `ShutdownAll` and
    /// blocks (bounded ~2s) joining the background thread so every child
    /// language-server process (rust-analyzer, gopls, tsserver, …) is killed
    /// and reaped before the call returns — instead of being orphaned when
    /// the process exits, which is all `Drop for LspManager` can guarantee
    /// (it only fire-and-forgets `ShutdownAll` on a detached thread that the
    /// process exit races).
    ///
    /// Idempotent: a second call finds `self.lsp` already `None` and is a
    /// no-op. Must be called on every normal exit path from `main` —
    /// including the error-return path — so a language server never
    /// outlives the editor just because it exited with an error.
    pub fn shutdown(&mut self) {
        if let Some(lsp) = self.lsp.take() {
            lsp.shutdown();
        }
    }

    /// Restart the LSP server for the active buffer: detach every buffer it
    /// serves, then re-attach them.
    ///
    /// The server stops only once its last document closes, so all of them
    /// close before any reopens.
    pub(crate) fn restart_lsp(&mut self) {
        let focused = self.focused_slot_idx();
        // The server each buffer was attached to, which its file's name and
        // filetype may no longer lead to.
        let server_of = |idx: usize| self.slots[idx].lsp_doc.as_ref().map(|doc| &doc.key);
        let key = server_of(focused);
        let slots: Vec<usize> = (0..self.slots.len())
            .filter(|&idx| idx == focused || (key.is_some() && server_of(idx) == key))
            .collect();
        for &idx in &slots {
            self.lsp_detach_buffer(idx);
        }
        for &idx in &slots {
            self.lsp_attach_buffer(idx);
        }
        self.bus.info("LSP restarted");
    }

    /// Return `true` when the active buffer has a running, initialized LSP
    /// server attached (i.e. its file extension maps to a configured language
    /// and the server has completed the `initialize` handshake).
    ///
    /// Used by the right-click context menu to enable/disable LSP items.
    pub(crate) fn active_has_lsp(&self) -> bool {
        if self.lsp.is_none() {
            return false;
        }
        let Some(lang) = self.slot_language_id(self.focused_slot_idx()) else {
            return false;
        };
        self.lsp_state.keys().any(|k| k.language == lang)
    }

    /// Allocate a fresh monotonic request id for an outgoing LSP request.
    pub(crate) fn lsp_alloc_request_id(&mut self) -> i64 {
        let id = self.lsp_next_request_id;
        self.lsp_next_request_id += 1;
        id
    }

    /// Build `TextDocumentPositionParams` JSON for the current cursor position.
    ///
    /// `character` is converted from hjkl's internal char-index column to the
    /// active server's negotiated wire units via [`row_col_to_wire`] — sending
    /// the raw char index would be wrong for any line with a multi-byte char
    /// before the cursor, for BOTH encodings (UTF-8 wants byte offsets,
    /// UTF-16 wants code-unit offsets; only ASCII lines have all three
    /// coincide) (audit R2, UTF-16 fix). The returned `(usize, usize)` origin
    /// stays in internal char-index units — it's used for local bookkeeping
    /// (cursor jumps, popups), never re-sent over the wire.
    fn lsp_position_params(
        &self,
    ) -> Option<(
        serde_json::Value,
        hjkl_lsp::BufferId,
        (usize, usize),
        hjkl_lsp::PositionEncoding,
    )> {
        let slot = self.active();
        let path = absolutize(slot.filename.as_ref()?);
        let uri = hjkl_lsp::uri::from_path(&path).ok()?;
        let cursor = self.active_editor().buffer().cursor();
        let row = cursor.row;
        let col = cursor.col;
        let encoding = self.active_position_encoding();
        let rope = self.active_editor().buffer().rope();
        let wire_col = row_col_to_wire(&rope, row, col, encoding);
        let params = json!({
            "textDocument": { "uri": uri.as_str() },
            "position": { "line": row as u32, "character": wire_col },
        });
        let buffer_id = slot.buffer_id as hjkl_lsp::BufferId;
        Some((params, buffer_id, (row, col), encoding))
    }

    /// Internal: send a goto-flavour request and register it as pending.
    /// `extras` is merged into the top-level params object before sending —
    /// most goto methods take only `TextDocumentPositionParams`, but
    /// `textDocument/references` requires an additional `context` field
    /// (`{ includeDeclaration: bool }`) per the LSP spec.
    fn lsp_send_goto(
        &mut self,
        method: &str,
        extras: Option<serde_json::Value>,
        make_pending: impl FnOnce(
            hjkl_lsp::BufferId,
            (usize, usize),
            hjkl_lsp::PositionEncoding,
        ) -> LspPendingRequest,
    ) {
        if self.lsp.is_none() {
            self.bus
                .error("LSP: not enabled (set [lsp] enabled = true in config)");
            return;
        }
        if let Some(ptr) = capability_pointer_for_method(method)
            && !self.lsp_active_supports(ptr)
        {
            self.bus
                .error(format!("LSP: server does not support {method}"));
            return;
        }
        let Some((mut params, buffer_id, origin, encoding)) = self.lsp_position_params() else {
            self.bus
                .error("LSP: no file open in this buffer (use :e <file> or open from the picker)");
            return;
        };
        if let (Some(extra), Some(obj)) = (extras, params.as_object_mut())
            && let Some(extra_obj) = extra.as_object()
        {
            for (k, v) in extra_obj {
                obj.insert(k.clone(), v.clone());
            }
        }
        let request_id = self.lsp_alloc_request_id();
        let pending = make_pending(buffer_id, origin, encoding);
        self.lsp_pending.insert(request_id, pending);
        self.lsp_send_request(request_id, buffer_id, method, params);
    }

    /// `true` when an LSP server is attached for the buffer in `slot_idx`
    /// (its language has an initialized entry in `lsp_state`). When a server
    /// owns diagnostics for a buffer, the noisy tree-sitter parse-error gutter
    /// signs are suppressed — a single syntax error makes the TS error-recovery
    /// flag a cascade of downstream lines, which conflicts with the server's
    /// precise diagnostics. TS signs remain a fallback for non-LSP buffers.
    pub(crate) fn slot_has_lsp(&self, slot_idx: usize) -> bool {
        let Some(slot) = self.slots.get(slot_idx) else {
            return false;
        };
        let lang = slot
            .filename
            .as_ref()
            .and_then(|p| p.extension())
            .and_then(|e| e.to_str())
            .and_then(|e| language_id_for_ext(&self.directory, e));
        match lang {
            Some(l) => self.lsp_state.keys().any(|k| k.language == l),
            None => false,
        }
    }

    /// Dispatch an LSP-related [`crate::keymap_actions::AppAction`].
    ///
    /// Handles variants:
    ///   - ShowDiagAtCursor, LspCodeActions, LspRename
    ///   - LspGotoDef, LspGotoDecl, LspGotoRef, LspGotoImpl, LspGotoTypeDef
    ///   - LspHover
    ///   - DiagNext, DiagPrev, DiagNextError, DiagPrevError
    pub(crate) fn dispatch_lsp_action(&mut self, action: crate::keymap_actions::AppAction) {
        use crate::keymap_actions::AppAction;
        match action {
            AppAction::ShowDiagAtCursor => self.show_diag_at_cursor(),
            AppAction::LspCodeActions => self.lsp_code_actions(),
            AppAction::LspRename => {
                // Phase 5 MVP: prompt user to use :Rename <newname>.
                self.bus.info("use :Rename <newname> to rename");
            }
            AppAction::LspGotoDef => self.lsp_goto_definition(),
            AppAction::LspGotoDecl => self.lsp_goto_declaration(),
            AppAction::LspGotoRef => self.lsp_goto_references(),
            AppAction::LspGotoImpl => self.lsp_goto_implementation(),
            AppAction::LspGotoTypeDef => self.lsp_goto_type_definition(),
            AppAction::LspHover => self.lsp_hover(),
            AppAction::DiagNext => self.lnext_severity(None),
            AppAction::DiagPrev => self.lprev_severity(None),
            AppAction::DiagNextError => self.lnext_severity(Some(super::DiagSeverity::Error)),
            AppAction::DiagPrevError => self.lprev_severity(Some(super::DiagSeverity::Error)),
            _ => {}
        }
    }
}
