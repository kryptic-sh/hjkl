//! A buffer's text as a language server holds it: with the final newline a
//! save adds.

use std::sync::Arc;

use crate::app::App;

/// How the text a language server holds for a buffer ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ServerTextEnd {
    /// The final newline a save adds follows the buffer's text.
    pub newline: bool,
    /// The buffer's text ends with a `\r`, as with CRLF line endings, which
    /// that newline completes.
    pub cr: bool,
}

impl App {
    /// How the text the server should now hold for slot `idx` ends.
    pub(super) fn lsp_text_end(&self, idx: usize) -> ServerTextEnd {
        let rope = self.slots[idx].buffer().rope();
        let chars = rope.len_chars();
        ServerTextEnd {
            newline: self.slots[idx]
                .eol
                .trailing_newline_for(chars == 0, self.slot_fixendofline(idx)),
            cr: chars > 0 && rope.char(chars - 1) == '\r',
        }
    }

    /// True when whether a save of slot `idx` adds a final newline has changed
    /// since the server was last sent its text: by `'endofline'` or
    /// `'fixendofline'`, or by filling or emptying a buffer loaded empty.
    pub(crate) fn lsp_final_newline_is_stale(&self, idx: usize) -> bool {
        self.slots[idx]
            .lsp_sent_end
            .is_some_and(|sent| sent.newline != self.lsp_text_end(idx).newline)
    }

    /// The whole text of slot `idx` to send to a server, ending as `end` says.
    pub(super) fn lsp_document_text(&self, idx: usize, end: ServerTextEnd) -> Arc<String> {
        let buffer = self.slots[idx].buffer();
        if !end.newline {
            return buffer.content_joined();
        }
        // Copied from the rope, not from `content_joined`, which would build a
        // second copy of the document when its cache is cold.
        let rope = buffer.rope();
        let mut text = String::with_capacity(rope.len_bytes() + 1);
        text.extend(rope.chunks());
        text.push('\n');
        Arc::new(text)
    }

    /// True when the text the server holds for slot `idx` ends with a newline
    /// its buffer does not have. A buffer no server was sent answers for the
    /// file, which is what a server reads.
    pub(super) fn lsp_server_has_final_newline(&self, idx: usize) -> bool {
        let slot = &self.slots[idx];
        slot.lsp_sent_end
            .map_or(slot.eol.newline_on_disk, |sent| sent.newline)
    }
}
