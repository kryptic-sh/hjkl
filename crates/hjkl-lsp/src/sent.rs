//! The documents a server had been sent when it was given a request.

use std::collections::{
    HashMap,
    VecDeque,
};

use crate::BufferId;

/// A document as a server had last been sent it.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SentDocument {
    /// The version of the `didOpen` or `didChange` sent last.
    pub version: i32,
    /// The buffer whose text that one held. Several buffers can be attached to
    /// one file, and the server holds the text of the one sent last.
    pub buffer_id: BufferId,
}

/// How many requests' documents are kept until they are taken.
const REQUEST_DOCUMENTS_CAPACITY: usize = 64;

/// The documents of the latest requests that an edit may answer, by request
/// id.
#[derive(Debug, Default)]
pub struct RequestDocuments(VecDeque<(i64, HashMap<url::Url, SentDocument>)>);

impl RequestDocuments {
    /// Whether the answer to `method` may hold an edit.
    pub fn wanted_for(method: &str) -> bool {
        matches!(
            method,
            "textDocument/rename"
                | "textDocument/codeAction"
                | "textDocument/formatting"
                | "textDocument/rangeFormatting"
        )
    }

    /// Keep `documents` for `request_id`, dropping the oldest when full.
    pub fn record(&mut self, request_id: i64, documents: HashMap<url::Url, SentDocument>) {
        if self.0.len() == REQUEST_DOCUMENTS_CAPACITY {
            self.0.pop_front();
        }
        self.0.push_back((request_id, documents));
    }

    pub fn take(&mut self, request_id: i64) -> Option<HashMap<url::Url, SentDocument>> {
        let at = self.0.iter().position(|(id, _)| *id == request_id)?;
        self.0.remove(at).map(|(_, documents)| documents)
    }
}
