//! What the app records about its language servers.

use super::EditBasis;

/// LSP diagnostic severity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DiagSeverity {
    Error = 1,
    Warning = 2,
    Info = 3,
    Hint = 4,
}

/// A single LSP diagnostic stored on a `BufferSlot`.
#[derive(Debug, Clone)]
pub struct LspDiag {
    /// 0-based start row.
    pub start_row: usize,
    /// 0-based start char-column.
    pub start_col: usize,
    /// 0-based end row.
    pub end_row: usize,
    /// 0-based end char-column.
    pub end_col: usize,
    pub severity: DiagSeverity,
    pub message: String,
    pub source: Option<String>,
    pub code: Option<String>,
    /// The range as the server sent it, in its own units. A code action's
    /// context sends it back: the columns above cannot name every position.
    pub range: lsp_types::Range,
}

/// Snapshot of a running LSP server's state, tracked by the app.
pub struct LspServerInfo {
    pub initialized: bool,
    pub capabilities: serde_json::Value,
}

/// Tracks an in-flight LSP request so the response handler knows what to do.
/// Each variant carries the buffer context and cursor origin so the result can
/// be acted on (jump, picker, popup) without re-reading app state at response
/// time (the active buffer may have changed by then).
///
/// Variants whose response carries a `Position`/`Range`/`WorkspaceEdit` that
/// gets converted back into hjkl's internal (char-indexed) columns also carry
/// the server's negotiated `encoding` at request-send time, for the same
/// reason `buffer_id`/`origin` are snapshotted rather than re-read from
/// `self.lsp_state` at response time — the server could have restarted or the
/// buffer's language mapping could (in principle) have changed in between
/// (audit R2, UTF-16 fix).
#[derive(Debug, Clone)]
pub enum LspPendingRequest {
    GotoDefinition {
        buffer_id: hjkl_lsp::BufferId,
        /// 0-based (row, col) of the cursor when the request was sent.
        origin: (usize, usize),
        encoding: hjkl_lsp::PositionEncoding,
    },
    GotoDeclaration {
        buffer_id: hjkl_lsp::BufferId,
        origin: (usize, usize),
        encoding: hjkl_lsp::PositionEncoding,
    },
    GotoTypeDefinition {
        buffer_id: hjkl_lsp::BufferId,
        origin: (usize, usize),
        encoding: hjkl_lsp::PositionEncoding,
    },
    GotoImplementation {
        buffer_id: hjkl_lsp::BufferId,
        origin: (usize, usize),
        encoding: hjkl_lsp::PositionEncoding,
    },
    GotoReferences {
        buffer_id: hjkl_lsp::BufferId,
        origin: (usize, usize),
        encoding: hjkl_lsp::PositionEncoding,
    },
    Hover {
        buffer_id: hjkl_lsp::BufferId,
        origin: (usize, usize),
    },
    /// Mouse-hover variant of `Hover` — result goes to the floating
    /// [`hjkl_hover::HoverState`] instead of `info_popup`. Phase 5 mouse support.
    HoverAtMouse {
        buffer_id: hjkl_lsp::BufferId,
        origin: (usize, usize),
    },
    Completion {
        buffer_id: hjkl_lsp::BufferId,
        /// 0-based cursor position when the request was sent.
        anchor_row: usize,
        anchor_col: usize,
        /// `true` when fired implicitly as the user types (identifier / trigger
        /// char), `false` when invoked manually (`<C-n>`/`<C-p>`). Auto requests
        /// stay silent when the server returns nothing.
        auto: bool,
    },
    /// `textDocument/codeAction` — Phase 5.
    CodeAction {
        buffer_id: hjkl_lsp::BufferId,
        anchor_row: usize,
        anchor_col: usize,
        /// What an edit in the answer is read against.
        basis: EditBasis,
    },
    /// `textDocument/rename` — Phase 5.
    Rename {
        buffer_id: hjkl_lsp::BufferId,
        anchor_row: usize,
        anchor_col: usize,
        new_name: String,
        /// What an edit in the answer is read against.
        basis: EditBasis,
    },
    /// `textDocument/formatting` — Phase 5.
    Format {
        buffer_id: hjkl_lsp::BufferId,
        /// `None` = full document; `Some((sr, sc, er, ec))` = range (Phase 5 always None).
        range: Option<(usize, usize, usize, usize)>,
        /// What an edit in the answer is read against.
        basis: EditBasis,
    },
}

impl LspPendingRequest {
    /// The basis of a request whose answer may hold an edit.
    pub(super) fn edit_basis_mut(&mut self) -> Option<&mut EditBasis> {
        match self {
            Self::CodeAction { basis, .. }
            | Self::Rename { basis, .. }
            | Self::Format { basis, .. } => Some(basis),
            Self::GotoDefinition { .. }
            | Self::GotoDeclaration { .. }
            | Self::GotoTypeDefinition { .. }
            | Self::GotoImplementation { .. }
            | Self::GotoReferences { .. }
            | Self::Hover { .. }
            | Self::HoverAtMouse { .. }
            | Self::Completion { .. } => None,
        }
    }
}
