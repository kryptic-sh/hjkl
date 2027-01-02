//! Keeping the servers' copies of open documents in step with the buffers.

use hjkl_buffer::floor_char_boundary;

use crate::app::App;

use super::absolutize;
use super::document::{
    ServerDocument,
    ServerTextEnd,
};

/// True when `edits`, applied in the given array order, are ascending and
/// non-overlapping in byte space: each edit's `start_byte` is at or past
/// the previous edit's `new_end_byte`.
///
/// Only a batch that satisfies this can [`build_text_changes`] safely
/// slice replacement text from the POST-edit rope (see its doc comment):
/// for such a batch, everything recorded after edit *i* sits strictly to
/// its right, so nothing shifts edit *i*'s `[start_byte, new_end_byte)`
/// between the moment it was recorded and the final rope.
///
/// A batch recorded in end-DESCENDING application order — e.g.
/// `apply_workspace_edit`'s deliberate sort (so applying a later edit
/// doesn't shift an earlier edit's positions), or a block-delete fan-out —
/// fails this check: edits recorded earlier sit to the RIGHT of edits
/// applied after them, so later (leftward) edits shift the earlier ones'
/// byte ranges in the final rope out from under this slicing approach.
fn edits_ascending_disjoint(edits: &[hjkl_engine::ContentEdit]) -> bool {
    edits
        .windows(2)
        .all(|w| w[0].new_end_byte <= w[1].start_byte)
}

/// True when `edits`, sent as changes to a server holding the text ending as
/// `sent`, leave it with what a full sync ending as `now` would send. `edits`
/// are [`edits_ascending_disjoint`], and `len_bytes` is the text's length
/// after them.
fn edits_keep_final_newline(
    sent: ServerTextEnd,
    now: ServerTextEnd,
    edits: &[hjkl_engine::ContentEdit],
    len_bytes: usize,
) -> bool {
    if sent.newline != now.newline {
        return false;
    }
    // Without the newline the server holds exactly the buffer's text.
    if !now.newline {
        return true;
    }
    // A batch stopping short of the end leaves the last bytes as they were.
    if edits.last().is_some_and(|e| e.new_end_byte < len_bytes) {
        return true;
    }
    // At the end of the text, a `\r` and the newline are one break to the
    // server, while the buffer's positions count a row after the `\r`. In a
    // batch, the text between two edits can end in one unseen.
    edits.len() == 1 && !sent.cr && !now.cr
}

/// Build the `TextChange[]` array for `textDocument/didChange` incremental
/// sync from the engine's `ContentEdit` batch.
///
/// LSP positions are interpreted relative to the document state *before*
/// each change is applied (and *after* every preceding change in the same
/// array). Our `ContentEdit`s were recorded against the buffer's evolving
/// state during the edit run, so they already satisfy this contract — we
/// just need the replacement text. Slice it directly from the rope via
/// `byte_slice(start..end).to_string()`: ropey returns a `RopeSlice` in
/// O(log N) and converts only the slice's bytes to a `String` — no
/// document-wide allocation. Replaces the prior path which forced a
/// full `content_joined()` build (~3 MB on a 1.86 M-line file, ~15 % of
/// per-keystroke CPU when LSP was attached).
///
/// Slicing from the FINAL rope is only correct when the batch is
/// [`edits_ascending_disjoint`] — returns `None` otherwise (e.g. for
/// `apply_workspace_edit`'s end-descending batches) so the caller falls
/// back to a full-document sync instead of deriving the wrong replacement
/// text (audit R2, fix 2).
///
/// Caller MUST verify the server uses UTF-8 `positionEncoding`; this
/// function passes byte columns straight through.
fn build_text_changes(
    rope: &ropey::Rope,
    edits: &[hjkl_engine::ContentEdit],
) -> Option<Vec<hjkl_lsp::TextChange>> {
    if !edits_ascending_disjoint(edits) {
        return None;
    }
    let len_bytes = rope.len_bytes();
    Some(
        edits
            .iter()
            .map(|e| {
                // Clamp then snap to char boundaries: `.min(len_bytes)` can land
                // in the middle of a multi-byte char (e.g. on emoji/CJK content),
                // causing `byte_slice` to panic. `floor_char_boundary` floors
                // each bound to the start of the char that contains it.
                let start = floor_char_boundary(rope, e.start_byte.min(len_bytes));
                let end = floor_char_boundary(rope, e.new_end_byte.min(len_bytes)).max(start);
                let text = rope.byte_slice(start..end).to_string();
                hjkl_lsp::TextChange {
                    start_line: e.start_position.0,
                    start_col: e.start_position.1,
                    end_line: e.old_end_position.0,
                    end_col: e.old_end_position.1,
                    text,
                }
            })
            .collect(),
    )
}

impl App {
    /// Send a `textDocument/didChange` notification for the buffer in
    /// `slot_idx`, which need not be the focused slot — `apply_workspace_edit`
    /// uses this to keep OTHER files' server-side documents in sync when a
    /// workspace edit touches buffers the user hasn't focused (audit R2, fix
    /// 3). Without a per-slot notify, a non-focused buffer's server copy
    /// stayed stale — wrong diagnostics / cross-file positions — until the
    /// user happened to focus that slot.
    ///
    /// Only sends when the buffer's `dirty_gen` has advanced since the last
    /// send to `slot_idx` — this naturally batches rapid keystroke edits on
    /// the focused slot and is a no-op resend guard for every other slot.
    pub(crate) fn lsp_notify_change_for_slot(
        &mut self,
        slot_idx: usize,
        edits: &[hjkl_engine::ContentEdit],
    ) {
        if self.lsp.as_ref().is_none() {
            return;
        }
        let Some(slot) = self.slots.get(slot_idx) else {
            return;
        };
        let dg = slot.buffer().dirty_gen();
        let sent = slot.lsp_doc.as_ref().map(|doc| doc.end);
        let ahead = slot.lsp_doc.as_ref().is_some_and(|doc| doc.ahead);
        let len_bytes = slot.buffer().rope().len_bytes();
        let now = self.lsp_text_end(slot_idx);

        // Skip if nothing the server holds has changed since the last send.
        if slot.last_lsp_dirty_gen == Some(dg)
            && sent.is_none_or(|sent| sent.newline == now.newline)
        {
            return;
        }

        // The server holds whichever of two buffers on a document sent last, so
        // changes to this one may not apply to what it holds.
        let shared = slot.lsp_doc.as_ref().is_some_and(|doc| {
            self.slots.iter().enumerate().any(|(idx, other)| {
                idx != slot_idx
                    && other
                        .lsp_doc
                        .as_ref()
                        .is_some_and(|other| other.key == doc.key && other.path == doc.path)
            })
        });

        // `edits_ascending_disjoint` also gates incremental sync: a batch
        // recorded in end-descending order (e.g. `apply_workspace_edit`) can't
        // be safely sliced from the final rope — see `build_text_changes`'s
        // doc comment (audit R2, fix 2).
        let use_incremental = !ahead
            && !shared
            && !edits.is_empty()
            && self.lsp_supports_incremental_utf8_for_slot(slot_idx)
            && edits_ascending_disjoint(edits)
            && sent.is_none_or(|sent| edits_keep_final_newline(sent, now, edits, len_bytes));

        let slot = &mut self.slots[slot_idx];
        slot.last_lsp_dirty_gen = Some(dg);
        if let Some(doc) = slot.lsp_doc.as_mut() {
            doc.end = now;
            doc.ahead = false;
        }

        let Some(mgr) = self.lsp.as_ref() else {
            return;
        };
        let slot = &self.slots[slot_idx];
        let buffer_id = slot.buffer_id as hjkl_lsp::BufferId;

        if use_incremental {
            // Slice per-edit text directly from the rope — avoids the
            // ~3 MB content_joined build that dominated the LSP path on
            // huge files. `View::rope()` is an O(1) Arc-clone.
            let rope = slot.buffer().rope();
            let changes = build_text_changes(&rope, edits).expect(
                "use_incremental already checked edits_ascending_disjoint, \
                so build_text_changes must succeed",
            );
            tracing::debug!(
                buffer_id,
                dg,
                n_changes = changes.len(),
                "lsp didChange incremental"
            );
            mgr.notify_change_incremental(buffer_id, changes);
        } else {
            // Full-sync fallback (server doesn't support incremental,
            // or `:e!` / formatter wiped the edit log): we still need
            // the whole document, so pay for a copy of it here.
            let text = self.lsp_document_text(slot_idx, now);
            tracing::debug!(
                buffer_id,
                dg,
                n_edits = edits.len(),
                text_len = text.len(),
                "lsp didChange full"
            );
            mgr.notify_change(buffer_id, text);
        }
    }

    /// The settle has drained slot `idx`'s queued changes, so none that the
    /// server already has can be sent on top of it.
    pub(in crate::app) fn lsp_changes_drained(&mut self, idx: usize) {
        if let Some(doc) = self.slots[idx].lsp_doc.as_mut() {
            doc.ahead = false;
        }
    }

    /// Send the servers the changes made since the last settle, and do
    /// nothing else: settling would also scroll the view to the cursor. The
    /// changes stay queued for the settle, so the whole text is sent.
    pub(super) fn lsp_flush_changes(&mut self) {
        for idx in 0..self.slots.len() {
            let slot = &self.slots[idx];
            let dg = slot.buffer().dirty_gen();
            let unsent = dg != slot.settled_gen && slot.last_lsp_dirty_gen != Some(dg);
            if unsent || self.lsp_final_newline_is_stale(idx) {
                self.lsp_notify_change_for_slot(idx, &[]);
                let slot = &mut self.slots[idx];
                let queued = dg != slot.settled_gen;
                if let Some(doc) = slot.lsp_doc.as_mut() {
                    doc.ahead = queued;
                }
            }
        }
    }

    /// Notify the LSP server that the buffer in `slot_idx` was saved. Flushes
    /// the current (post-format-on-save) text with a full `didChange` first so
    /// the server flychecks exactly what was written, then sends `didSave` —
    /// which is what triggers rust-analyzer's `cargo clippy` run. No-op when LSP
    /// is disabled or the buffer isn't attached to a server.
    pub(crate) fn lsp_notify_save_slot(&mut self, slot_idx: usize) {
        if self.lsp.is_none() {
            return;
        }
        let Some(slot) = self.slots.get(slot_idx) else {
            return;
        };
        let buffer_id = slot.buffer_id as hjkl_lsp::BufferId;
        let dg = slot.buffer().dirty_gen();
        let end = self.lsp_text_end(slot_idx);
        let text = self.lsp_document_text(slot_idx, end);
        if let Some(mgr) = self.lsp.as_ref() {
            mgr.notify_change(buffer_id, text);
            mgr.notify_save(buffer_id);
        }
        // Record the synced gen so the next edit's incremental didChange isn't
        // a redundant resend of the same state.
        let slot = &mut self.slots[slot_idx];
        slot.last_lsp_dirty_gen = Some(dg);
        if let Some(doc) = slot.lsp_doc.as_mut() {
            doc.end = end;
            doc.ahead = dg != slot.settled_gen;
        }
    }

    /// True when the LSP server attached to `slot_idx`'s language announced
    /// both incremental sync (`textDocumentSync.change == 2`) and UTF-8
    /// `positionEncoding`. Falls back conservatively when capabilities are
    /// missing. Parameterized on `slot_idx` (rather than always the focused
    /// buffer) so [`Self::lsp_notify_change_for_slot`] can gate incremental
    /// sync correctly for a non-focused slot too (audit R2, fix 3).
    fn lsp_supports_incremental_utf8_for_slot(&self, slot_idx: usize) -> bool {
        // Incremental sync only ever uses the byte-column `TextChange` path
        // (see `build_text_changes`), which is only safe over UTF-8 —
        // everything else falls back to full-document sync regardless of
        // encoding (no positions to convert there).
        if self.position_encoding_for_slot(slot_idx) != hjkl_lsp::PositionEncoding::Utf8 {
            return false;
        }
        let Some(info) = self.lsp_server_info_for_slot(slot_idx) else {
            return false;
        };
        let caps = &info.capabilities;

        // textDocumentSync.change == 2 = Incremental.
        // The field can be either an integer (legacy shape) or a
        // `TextDocumentSyncOptions` object with a `change` integer.
        let sync = caps.get("textDocumentSync");
        let change_kind = sync
            .and_then(|v| {
                v.as_i64()
                    .or_else(|| v.get("change").and_then(|c| c.as_i64()))
            })
            .unwrap_or(0);
        change_kind == 2
    }

    /// Attach `slot_idx` to the appropriate language server (if configured).
    pub(crate) fn lsp_attach_buffer(&mut self, slot_idx: usize) {
        if !self.slots[slot_idx].features.lsp {
            return;
        }
        let Some(mgr) = self.lsp.as_ref() else { return };

        let slot = &self.slots[slot_idx];
        let path = match slot.filename.as_ref() {
            Some(p) => absolutize(p),
            None => return,
        };

        let Some(language_id) = self.slot_language_id(slot_idx) else {
            return;
        };

        // Only attach if there's a configured server for this language.
        let Some(server) = self.config.lsp.servers.get(language_id.as_str()) else {
            return;
        };
        let key = hjkl_lsp::ServerKey::for_file(&language_id, &path, &server.root_markers);

        // The `Arc` is handed across the LSP boundary as-is, and the runtime
        // serializes `didOpen` straight from the borrow.
        let end = self.lsp_text_end(slot_idx);
        let text = self.lsp_document_text(slot_idx, end);

        let buffer_id = self.slots[slot_idx].buffer_id as hjkl_lsp::BufferId;
        mgr.attach_buffer(buffer_id, &path, &language_id, text);
        // The runtime ignores a second attach, so the server and what it holds
        // then stay as recorded.
        let slot = &mut self.slots[slot_idx];
        let ahead = slot.buffer().dirty_gen() != slot.settled_gen;
        slot.lsp_doc.get_or_insert(ServerDocument {
            key,
            path,
            end,
            ahead,
        });
    }

    /// Close the LSP document for `slot_idx`.
    pub(crate) fn lsp_detach_buffer(&mut self, slot_idx: usize) {
        let Some(mgr) = self.lsp.as_ref() else { return };
        let buffer_id = self.slots[slot_idx].buffer_id as hjkl_lsp::BufferId;
        mgr.detach_buffer(buffer_id);
        self.slots[slot_idx].lsp_doc = None;
    }
}

#[cfg(test)]
mod tests {
    use super::{
        build_text_changes,
        floor_char_boundary,
    };

    /// Apply a single-row `TextChange` (row 0 only — sufficient for these
    /// single-line fixtures) to `doc`, replacing the byte range
    /// `[start_col, end_col)` with `change.text`. Mirrors what a real LSP
    /// client does when it applies a `contentChanges` array in order.
    fn apply_change(doc: &str, change: &hjkl_lsp::TextChange) -> String {
        assert_eq!(change.start_line, 0);
        assert_eq!(change.end_line, 0);
        let start = change.start_col as usize;
        let end = change.end_col as usize;
        let mut out = String::new();
        out.push_str(&doc[..start]);
        out.push_str(&change.text);
        out.push_str(&doc[end..]);
        out
    }

    /// `floor_char_boundary` must floor a byte index that falls inside a
    /// multi-byte char (here a 4-byte emoji U+1F600) to the char's first byte.
    #[test]
    fn snap_floors_interior_emoji_byte() {
        // "😀" encodes as 4 bytes: F0 9F 98 80
        let rope = ropey::Rope::from_str("hi😀bye");
        // Char starts at byte 2; bytes 3, 4, 5 are interior continuation bytes.
        let emoji_start = 2usize;
        for interior in emoji_start..emoji_start + 4 {
            let snapped = floor_char_boundary(&rope, interior);
            assert_eq!(
                snapped, emoji_start,
                "byte {interior} inside emoji should snap to byte {emoji_start}, got {snapped}"
            );
        }
        // Byte past the emoji should snap to itself (it's already aligned).
        let past = emoji_start + 4;
        assert_eq!(floor_char_boundary(&rope, past), past);
    }

    /// `build_text_changes` must not panic when `new_end_byte` is clamped
    /// into the middle of a multi-byte char.
    #[test]
    fn build_text_changes_no_panic_on_emoji() {
        use hjkl_engine::ContentEdit;
        // Build a rope whose length falls mid-emoji when clamped.
        // "abc😀" = 3 + 4 = 7 bytes; len_bytes = 7.
        // Craft an edit whose new_end_byte = len - 2 lands inside the 4-byte emoji.
        let rope = ropey::Rope::from_str("abc😀\n");
        let len = rope.len_bytes();
        let edit = ContentEdit {
            start_byte: 0,
            old_end_byte: 0,
            new_end_byte: len.saturating_sub(2), // interior emoji byte
            start_position: (0, 0),
            old_end_position: (0, 0),
            new_end_position: (0, 0),
        };
        // Must not panic.
        let changes = build_text_changes(&rope, &[edit]).expect("single edit is ascending-safe");
        assert!(!changes.is_empty());
        // The extracted text must be valid UTF-8 (implicit: it compiled to String).
        assert!(std::str::from_utf8(changes[0].text.as_bytes()).is_ok());
    }

    /// Regression (audit R2, fix 2): a batch recorded in end-DESCENDING
    /// application order — exactly what `apply_workspace_edit` produces
    /// (it deliberately sorts edits by range-end descending so applying a
    /// later edit doesn't shift an earlier edit's positions) — must NOT be
    /// sliced from the final rope. Doing so silently derives the wrong
    /// replacement text.
    ///
    /// Worked example from a `foo` -> `x` rename over `"foo bar foo"`:
    /// the rightmost `foo` (bytes 8..11) is replaced first, then the
    /// leftmost `foo` (bytes 0..3) — final doc `"x bar x"` (7 bytes). The
    /// pre-fix code sliced the first edit's `[8, 9)` from the 7-byte final
    /// rope (clamped to `[7, 7)`) and got `""` instead of `"x"`, which,
    /// replayed against the pre-edit doc, drops the trailing `x` entirely.
    #[test]
    fn build_text_changes_rejects_descending_batch() {
        use hjkl_engine::ContentEdit;

        let pre = "foo bar foo";
        let post = "x bar x";
        let final_rope = ropey::Rope::from_str(post);

        let edits = vec![
            // Rightmost "foo" (bytes 8..11) -> "x", recorded (and applied)
            // first — matches `apply_workspace_edit`'s descending sort.
            ContentEdit {
                start_byte: 8,
                old_end_byte: 11,
                new_end_byte: 9,
                start_position: (0, 8),
                old_end_position: (0, 11),
                new_end_position: (0, 9),
            },
            // Leftmost "foo" (bytes 0..3) -> "x", recorded second.
            ContentEdit {
                start_byte: 0,
                old_end_byte: 3,
                new_end_byte: 1,
                start_position: (0, 0),
                old_end_position: (0, 3),
                new_end_position: (0, 1),
            },
        ];

        assert!(
            build_text_changes(&final_rope, &edits).is_none(),
            "descending batch must be rejected instead of sliced from the \
            final rope — the caller must fall back to a full-document sync"
        );

        // Sanity: this is exactly the scenario that corrupted the server's
        // copy pre-fix — `pre` replayed with the (rejected) old behaviour
        // would have produced "x bar " instead of `post`, dropping the
        // trailing "x".
        let _ = pre;
    }

    /// Companion to the descending-batch rejection above: an
    /// ascending-and-disjoint batch (the common case — edits recorded in
    /// left-to-right application order) must still produce changes that,
    /// replayed in order against the pre-edit document, reconstruct the
    /// post-edit document exactly.
    #[test]
    fn build_text_changes_ascending_batch_replays_correctly() {
        use hjkl_engine::ContentEdit;

        // "foo bar foo" -> replace first "foo" with "x" (ascending step 1)
        // -> "x bar foo" -> replace second "foo" with "y" (ascending step 2)
        // -> "x bar y".
        let pre = "foo bar foo";
        let post = "x bar y";
        let final_rope = ropey::Rope::from_str(post);

        let edits = vec![
            // Leftmost "foo" (bytes 0..3) -> "x", recorded first.
            ContentEdit {
                start_byte: 0,
                old_end_byte: 3,
                new_end_byte: 1,
                start_position: (0, 0),
                old_end_position: (0, 3),
                new_end_position: (0, 1),
            },
            // Second "foo", recorded against the state AFTER the first
            // edit ("x bar foo") where it sits at bytes 6..9 -> "y".
            ContentEdit {
                start_byte: 6,
                old_end_byte: 9,
                new_end_byte: 7,
                start_position: (0, 6),
                old_end_position: (0, 9),
                new_end_position: (0, 7),
            },
        ];

        let changes =
            build_text_changes(&final_rope, &edits).expect("ascending batch must be accepted");
        assert_eq!(changes.len(), 2);

        let mut doc = pre.to_string();
        for change in &changes {
            doc = apply_change(&doc, change);
        }
        assert_eq!(
            doc, post,
            "replaying the ascending batch's changes against the pre-edit \
            doc must reconstruct the post-edit doc"
        );
    }
}
