//! What must hold before a server's edit changes a buffer, and what is kept
//! from the time of the request to check it.

use std::collections::HashMap;
use std::path::{
    Path,
    PathBuf,
};
use std::time::SystemTime;

use crate::app::App;

use super::absolutize;
use super::position::wire_position_to_pos;

/// What the answer to a request is read against, where it may hold an edit.
#[derive(Debug, Clone, Default)]
pub struct EditBasis {
    /// The units of the answering server's positions.
    pub(super) encoding: hjkl_lsp::PositionEncoding,
    /// The buffer the request was made from.
    pub(super) requester: Option<hjkl_lsp::BufferId>,
    sent_at: Option<SystemTime>,
    /// The open buffers, as they were when the request went out.
    buffers: Vec<RequestBuffer>,
    /// The documents the answering server held when it was given the request,
    /// each with its version and the buffer whose text was sent last: filled
    /// in when the answer arrives.
    pub(super) server_documents: Option<HashMap<url::Url, (i32, hjkl_lsp::BufferId)>>,
}

/// One buffer of an [`EditBasis`].
#[derive(Debug, Clone)]
struct RequestBuffer {
    buffer_id: hjkl_lsp::BufferId,
    /// See [`crate::app::BufferSlot::resolved_file`].
    path: Option<PathBuf>,
    /// The name its document was opened under.
    uri: Option<url::Url>,
    text: ropey::Rope,
    dirty: bool,
}

impl EditBasis {
    /// The record of the buffer `buffer_id`, or else of the file at `path`,
    /// which may have been closed and opened again since.
    fn find(&self, buffer_id: hjkl_lsp::BufferId, path: Option<&Path>) -> Option<&RequestBuffer> {
        self.buffers
            .iter()
            .find(|then| then.buffer_id == buffer_id)
            .or_else(|| {
                path.and_then(|path| {
                    self.buffers
                        .iter()
                        .find(|then| then.path.as_deref() == Some(path))
                })
            })
    }
}

#[cfg(test)]
impl EditBasis {
    /// Say that the answering server held `documents`, at these versions,
    /// each sent last by the first buffer recorded on it.
    pub(crate) fn server_holds(mut self, documents: &[(&Path, i32)]) -> Self {
        let held = documents
            .iter()
            .map(|&(path, version)| {
                let uri = hjkl_lsp::uri::from_path(path).unwrap();
                let buffer = self
                    .buffers
                    .iter()
                    .find(|then| then.uri.as_ref() == Some(&uri))
                    .expect("a buffer on the document");
                let id = buffer.buffer_id;
                (uri, (version, id))
            })
            .collect();
        self.server_documents = Some(held);
        self
    }

    /// Whether it records no buffer.
    pub(crate) fn is_empty(&self) -> bool {
        self.buffers.is_empty()
    }
}

#[cfg(test)]
impl From<hjkl_lsp::PositionEncoding> for EditBasis {
    /// An edit that answers no request: no buffer is recorded.
    fn from(encoding: hjkl_lsp::PositionEncoding) -> Self {
        Self {
            encoding,
            ..Self::default()
        }
    }
}

/// Whether two of `edits` cover the same text of `rope`. Edits may touch, and
/// any number of them may insert at one position.
fn ranges_overlap(
    rope: &ropey::Rope,
    edits: &[lsp_types::TextEdit],
    encoding: hjkl_lsp::PositionEncoding,
) -> bool {
    // Positions past the end of a line or of the text mean its end, so the
    // ranges are compared as they will be applied.
    let resolve =
        |p: lsp_types::Position| wire_position_to_pos(rope, p.line, p.character, encoding);
    let mut spans: Vec<_> = edits
        .iter()
        .map(|te| {
            let start = resolve(te.range.start);
            (start, resolve(te.range.end).max(start))
        })
        .collect();
    spans.sort_unstable();
    let mut covered = hjkl_engine::Pos::ORIGIN;
    spans.into_iter().any(|(start, end)| {
        let overlaps = start < covered;
        covered = covered.max(end);
        overlaps
    })
}

impl App {
    /// Record the open buffers for a request from the focused one, whose
    /// server counts positions in `encoding`.
    pub(crate) fn lsp_edit_basis(&self, encoding: hjkl_lsp::PositionEncoding) -> EditBasis {
        let buffers = self
            .slots
            .iter()
            .enumerate()
            .map(|(idx, slot)| RequestBuffer {
                buffer_id: slot.buffer_id as hjkl_lsp::BufferId,
                path: slot.resolved_file(),
                uri: slot
                    .filename
                    .as_deref()
                    .and_then(|name| hjkl_lsp::uri::from_path(&absolutize(name)).ok()),
                text: slot.buffer().rope(),
                dirty: self.is_dirty(idx),
            })
            .collect();
        EditBasis {
            encoding,
            requester: Some(self.active().buffer_id as hjkl_lsp::BufferId),
            sent_at: Some(SystemTime::now()),
            buffers,
            server_documents: None,
        }
    }

    /// Check that slot `idx` can take `edits`. `opened` says the slot was
    /// opened for them, and `versions` holds the document versions the server
    /// named.
    ///
    /// # Errors
    ///
    /// The slot may not be edited, its text is not the one the edits were made
    /// for, or two of the edits overlap.
    pub(super) fn check_edit_target(
        &self,
        idx: usize,
        opened: bool,
        versions: &[i32],
        edits: &[lsp_types::TextEdit],
        basis: &EditBasis,
    ) -> Result<(), String> {
        // A `nomodifiable` buffer or the blame view refuses the edit, as
        // every other mutation does.
        if let Some(reason) = self.slot_unmodifiable_reason(idx) {
            return Err(reason.to_string());
        }
        let slot = &self.slots[idx];
        let name = || {
            slot.filename
                .as_ref()
                .map_or_else(|| "[No Name]".to_string(), |p| p.display().to_string())
        };
        let refused = |why: &str| Err(format!("{} {why}, edit not applied", name()));
        let path = slot.resolved_file();
        let then = basis.find(slot.buffer_id as hjkl_lsp::BufferId, path.as_deref());
        // The buffer's document on the server, if it held it.
        let held = then
            .and_then(|then| then.uri.as_ref())
            .and_then(|uri| basis.server_documents.as_ref()?.get(uri));
        match then {
            Some(then) => {
                if slot.buffer().rope() != then.text {
                    return refused("changed since the request");
                }
                // Of two buffers on one file the server holds the one sent
                // last.
                if held.is_some_and(|&(_, last)| {
                    basis
                        .find(last, None)
                        .is_none_or(|last| last.text != then.text)
                }) {
                    return refused("differs from the text the language server holds");
                }
                // A server that did not hold the buffer read the file, and a
                // save since the request would hide the difference. With no
                // word from the server, it held the buffer that asked.
                let seen = held.is_some()
                    || (basis.server_documents.is_none()
                        && basis.requester == Some(then.buffer_id));
                if then.dirty && !seen {
                    return refused("had unsaved changes the language server did not see");
                }
            }
            // Not open at the request, so the server read the file, which
            // must still be what the buffer holds.
            None => {
                if !opened && self.is_dirty(idx) {
                    return refused("has unsaved changes");
                }
                let written = path.and_then(|p| std::fs::metadata(p).ok()?.modified().ok());
                if written
                    .zip(basis.sent_at)
                    .is_some_and(|(written, sent_at)| written > sent_at)
                {
                    return refused("was written since the request");
                }
            }
        }
        if held.is_some_and(|&(version, _)| versions.iter().any(|&named| named != version)) {
            return refused("is at another version than the edit is for");
        }
        if ranges_overlap(&slot.buffer().rope(), edits, basis.encoding) {
            return refused("would get overlapping ranges");
        }
        Ok(())
    }
}
