//! Completion, from trigger to accept.

use crate::app::{
    App,
    LspPendingRequest,
};
use crate::completion::{
    Completion,
    item_from_lsp,
};

use super::language::language_id_for_ext;

/// Cached buffer-word harvest, keyed by a fingerprint of every open
/// buffer's identity and dirty_gen; rebuilt only when an open buffer
/// changes. Bounded at MAX_WORDS items like the harvest itself.
///
/// `pub` (not `pub(crate)`) because the enclosing `crate::app` module is
/// private to the crate, so clippy's `redundant_pub_crate` would flag the
/// narrower qualifier; the reachability is identical.
pub struct BufferWordsCache {
    fingerprint: u64,
    /// The raw harvest, NOT filtered by `exclude` — the exclude token
    /// changes every keystroke, so filtering happens at query time.
    items: Vec<crate::completion::CompletionItem>,
    /// Number of times the harvest actually rescanned (cache misses).
    /// Tests read this to prove a repeat call on unchanged buffers hits
    /// the cache instead of rescanning.
    pub scans: u64,
}

impl App {
    /// Locate the `completionProvider` capability object for the active
    /// buffer's language server, if one is attached. Returns the object so
    /// callers can inspect `triggerCharacters` etc.
    fn active_completion_provider(&self) -> Option<&serde_json::Value> {
        let lang = self
            .active()
            .filename
            .as_ref()
            .and_then(|p| p.extension())
            .and_then(|e| e.to_str())
            .and_then(|e| language_id_for_ext(&self.directory, e))?;
        self.lsp_state.iter().find_map(|(key, info)| {
            (key.language == lang)
                .then(|| info.capabilities.pointer("/completionProvider"))
                .flatten()
        })
    }

    /// `true` when a `textDocument/completion` request is already in flight.
    /// Used to suppress request storms while auto-completing as the user types.
    fn lsp_has_pending_completion(&self) -> bool {
        self.lsp_pending
            .values()
            .any(|p| matches!(p, LspPendingRequest::Completion { .. }))
    }

    /// Auto-fire completion as the user types in insert mode.
    ///
    /// Fires when `ch` is either a server-declared trigger character (e.g. `.`,
    /// `::`) **or** an identifier character (letter / digit / `_`) so the popup
    /// surfaces keywords, locals, fields and types mid-word — not only after a
    /// member-access dot.
    ///
    /// When an LSP server is attached, fires a `textDocument/completion` request
    /// (its response is augmented with buffer words). When no server is
    /// attached, opens a buffer-words-only popup synchronously so completion of
    /// already-typed identifiers still works without a language server.
    pub(crate) fn maybe_auto_trigger_completion(&mut self, ch: char) {
        // Decide whether to fire, and whether an LSP server is available, while
        // only borrowing `self` immutably — then act with the mutable borrow.
        let (has_provider, is_trigger) = match self.active_completion_provider() {
            Some(p) => {
                let is_trigger = p
                    .pointer("/triggerCharacters")
                    .and_then(|v| v.as_array())
                    .is_some_and(|arr| {
                        arr.iter()
                            .any(|s| s.as_str() == Some(ch.to_string().as_str()))
                    });
                (true, is_trigger)
            }
            None => (false, false),
        };
        let is_ident = ch.is_alphanumeric() || ch == '_';
        if !(is_trigger || is_ident) {
            return;
        }
        // Surface buffer-dictionary words immediately when typing an identifier,
        // so completion works regardless of whether a language server is
        // attached or responsive (e.g. a TOML server that never answers). When
        // an LSP response lands it replaces this popup with merged server +
        // buffer-word results.
        if is_ident {
            self.open_buffer_word_completion();
        }
        // Augment with LSP results when a server offers completion. The pending
        // guard avoids a request storm; the local prefix filter narrows the
        // open popup until the response lands.
        if has_provider && !self.lsp_has_pending_completion() {
            self.lsp_request_completion_inner(true);
        }
    }

    /// Open a completion popup populated purely from unique identifier tokens
    /// found across all open buffers (vim's keyword completion, `<C-n>`). Used
    /// when no LSP server is attached so word completion still works.
    pub(crate) fn open_buffer_word_completion(&mut self) {
        let cursor = self.active_editor().buffer().cursor();
        let (row, col) = (cursor.row, cursor.col);
        let anchor_col = self.identifier_start_col(row, col);
        let token = self.token_between(row, anchor_col, col);
        let items = self.buffer_word_items(&token);
        if items.is_empty() {
            return;
        }
        let mut popup = Completion::new(row, anchor_col, items);
        if !token.is_empty() {
            popup.set_prefix(&token);
            if popup.is_empty() {
                return;
            }
        }
        self.completion = Some(popup);
    }

    /// The text between CHAR columns `[lo, hi)` on `row` (the partial word
    /// under the cursor). Empty when out of range.
    ///
    /// `lo`/`hi` are CHAR indices — the same unit as `View::cursor().col`,
    /// `Completion::anchor_col`, and every caller of this method (audit-r2
    /// fix 7: this used to slice `line[lo..hi]` treating them as BYTE
    /// offsets, silently truncating or misaligning the token on any line
    /// with multibyte content before the cursor). Convert to byte offsets
    /// via [`hjkl_buffer::Position::byte_offset`] before slicing.
    pub(crate) fn token_between(&self, row: usize, lo: usize, hi: usize) -> String {
        let rope = self.active_editor().buffer().rope();
        if row >= rope.len_lines() {
            return String::new();
        }
        let line = hjkl_buffer::rope_line_str(&rope, row);
        let char_count = line.chars().count();
        let lo = lo.min(char_count);
        let hi = hi.min(char_count);
        if lo > hi {
            return String::new();
        }
        let byte_lo = hjkl_buffer::Position::new(row, lo).byte_offset(&line);
        let byte_hi = hjkl_buffer::Position::new(row, hi).byte_offset(&line);
        line[byte_lo..byte_hi].to_string()
    }

    /// Collect unique identifier tokens from every open buffer as completion
    /// items (kind `Other`). Tokens must start with a letter or `_` and be at
    /// least two chars; `exclude` (the partial word currently under the cursor)
    /// is skipped so the popup never suggests exactly what's being typed.
    ///
    /// Bounded: scans at most `MAX_SCAN_BYTES` per buffer and returns at most
    /// `MAX_WORDS` items so a giant buffer can't stall the insert path.
    ///
    /// The harvest is cached in [`BufferWordsCache`], keyed by a fingerprint
    /// of every open buffer's identity and `dirty_gen`, so the hot callers
    /// (every identifier keystroke, every LSP response) don't rescan the
    /// buffers on each call. The cache stores the harvest WITHOUT the
    /// `exclude` filter — the exclude token changes every keystroke, so it is
    /// applied to the returned items at query time instead.
    pub(crate) fn buffer_word_items(
        &mut self,
        exclude: &str,
    ) -> Vec<crate::completion::CompletionItem> {
        use crate::completion::CompletionItem;
        const MAX_WORDS: usize = 2000;
        const MAX_SCAN_BYTES: usize = 1_000_000;

        // Fingerprint of every open buffer's identity + content generation:
        // any buffer edit or open/close changes it; cursor moves and the
        // exclude token don't.
        let mut fingerprint: u64 = 0;
        for slot in &self.slots {
            fingerprint = fingerprint.wrapping_mul(31).wrapping_add(slot.buffer_id);
            fingerprint = fingerprint
                .wrapping_mul(31)
                .wrapping_add(slot.buffer().dirty_gen());
        }

        if let Some(cache) = &self.buffer_words_cache
            && cache.fingerprint == fingerprint
        {
            return cache
                .items
                .iter()
                .filter(|i| i.label != exclude)
                .cloned()
                .collect();
        }

        let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut items: Vec<CompletionItem> = Vec::new();

        let is_word_char = |c: char| c.is_alphanumeric() || c == '_';
        let is_word_start = |c: char| c.is_alphabetic() || c == '_';

        'buffers: for slot in &self.slots {
            let rope = slot.buffer().rope();
            let mut word = String::new();
            let mut scanned = 0usize;
            for ch in rope.chars() {
                scanned += ch.len_utf8();
                if is_word_char(ch) {
                    word.push(ch);
                } else if !word.is_empty() {
                    Self::push_buffer_word(&mut word, &mut seen, &mut items, is_word_start);
                    if items.len() >= MAX_WORDS {
                        break 'buffers;
                    }
                }
                if scanned >= MAX_SCAN_BYTES {
                    break;
                }
            }
            if !word.is_empty() {
                Self::push_buffer_word(&mut word, &mut seen, &mut items, is_word_start);
                if items.len() >= MAX_WORDS {
                    break 'buffers;
                }
            }
        }

        let scans = self.buffer_words_cache.as_ref().map_or(0, |c| c.scans) + 1;
        self.buffer_words_cache = Some(BufferWordsCache {
            fingerprint,
            items: items.clone(),
            scans,
        });

        items.into_iter().filter(|i| i.label != exclude).collect()
    }

    /// Helper for [`Self::buffer_word_items`]: accept `word` as a candidate
    /// when it is a valid identifier and not already seen. Clears `word` for
    /// reuse either way. The `exclude` filter is applied at query time (the
    /// cache stores the full harvest), not here.
    fn push_buffer_word(
        word: &mut String,
        seen: &mut std::collections::HashSet<String>,
        items: &mut Vec<crate::completion::CompletionItem>,
        is_word_start: impl Fn(char) -> bool,
    ) {
        if word.len() >= 2
            && word.chars().next().is_some_and(&is_word_start)
            && seen.insert(word.clone())
        {
            items.push(crate::completion::CompletionItem::new(word.clone()));
        }
        word.clear();
    }

    /// Send a `textDocument/completion` request for the current cursor position
    /// (manual `<C-n>`/`<C-p>` invocation).
    pub(crate) fn lsp_request_completion(&mut self) {
        self.lsp_request_completion_inner(false);
    }

    /// Shared completion request. `auto` marks implicit (as-you-type) requests
    /// so an empty server response stays silent instead of flashing a warning.
    ///
    /// The popup anchor is snapped back to the **start of the identifier under
    /// the cursor** (not the raw cursor column) so the local prefix filter
    /// tracks the whole partial word as the user keeps typing. The LSP request
    /// itself still uses the true cursor position.
    fn lsp_request_completion_inner(&mut self, auto: bool) {
        if self.lsp.is_none() {
            if !auto {
                self.bus
                    .error("LSP: not enabled (set [lsp] enabled = true in config)");
            }
            return;
        }
        // Skip entirely when no initialized server advertises completion — an
        // auto-fire on every keystroke to a server that never answers would
        // otherwise pile up pending requests and hang the status spinner.
        if !self.lsp_active_supports("/completionProvider") {
            if !auto {
                self.bus.error("LSP: server has no completion support");
            }
            return;
        }
        let Some((params, buffer_id, (row, col), _encoding)) = self.lsp_position_params() else {
            if !auto {
                self.bus.error(
                    "LSP: no file open in this buffer (use :e <file> or open from the picker)",
                );
            }
            return;
        };
        let anchor_col = self.identifier_start_col(row, col);
        let request_id = self.lsp_alloc_request_id();
        self.lsp_pending.insert(
            request_id,
            LspPendingRequest::Completion {
                buffer_id,
                anchor_row: row,
                anchor_col,
                auto,
            },
        );
        if let Some(mgr) = self.lsp.as_ref() {
            mgr.send_request(request_id, buffer_id, "textDocument/completion", params);
        }
    }

    /// Scan left from CHAR column `col` on `row` over identifier characters
    /// (alphanumeric / `_`) and return the CHAR column where the current word
    /// begins. When the character before the cursor is not an identifier char
    /// (e.g. right after a `.`), this returns `col` unchanged.
    ///
    /// CHAR-based to match `View::cursor().col`, `Completion::anchor_col`,
    /// and `token_between` — every real caller passes a char column (audit-r2
    /// fix 7: this used to slice `line[..end]` treating `col` as a BYTE
    /// offset, which silently mis-scanned on any line with multibyte content
    /// before the cursor — e.g. an accented letter or emoji shifted every
    /// identifier boundary after it left by however many extra bytes it
    /// contributed, truncating the completion prefix).
    pub(crate) fn identifier_start_col(&self, row: usize, col: usize) -> usize {
        let rope = self.active_editor().buffer().rope();
        if row >= rope.len_lines() {
            return col;
        }
        let line = hjkl_buffer::rope_line_str(&rope, row);
        let chars: Vec<char> = line.chars().collect();
        let end = col.min(chars.len());
        let mut start = end;
        // Walk back from the cursor over the contiguous run of identifier
        // chars, in char-index space throughout — no byte offsets needed.
        for i in (0..end).rev() {
            if chars[i].is_alphanumeric() || chars[i] == '_' {
                start = i;
            } else {
                break;
            }
        }
        start
    }

    /// Handle a `textDocument/completion` response.
    pub(crate) fn handle_completion_response(
        &mut self,
        buffer_id: hjkl_lsp::BufferId,
        anchor_row: usize,
        anchor_col: usize,
        auto: bool,
        result: Result<serde_json::Value, hjkl_lsp::RpcError>,
    ) {
        let val = match result {
            Ok(v) => v,
            Err(e) => {
                self.bus.error(format!("LSP completion: {}", e.message));
                return;
            }
        };

        // Guard: discard if user left insert mode or switched buffer.
        use hjkl_engine::VimMode;
        use hjkl_vim::VimEditorExt;
        if self.active_editor().vim_mode() != VimMode::Insert {
            return;
        }
        if (self.active().buffer_id as hjkl_lsp::BufferId) != buffer_id {
            return;
        }

        // Parse CompletionResponse (null | CompletionList | Vec<CompletionItem>).
        let lsp_items: Vec<lsp_types::CompletionItem> = if val.is_null() {
            Vec::new()
        } else if let Ok(list) = serde_json::from_value::<lsp_types::CompletionList>(val.clone()) {
            list.items
        } else {
            serde_json::from_value::<Vec<lsp_types::CompletionItem>>(val).unwrap_or_default()
        };

        // The partial word currently under the cursor — used both to filter the
        // popup and as the `exclude` token for buffer-word harvesting.
        let cursor = self.active_editor().buffer().cursor();
        let prefix = if cursor.row == anchor_row && cursor.col >= anchor_col {
            self.token_between(anchor_row, anchor_col, cursor.col)
        } else {
            String::new()
        };

        let mut items: Vec<crate::completion::CompletionItem> =
            lsp_items.into_iter().map(item_from_lsp).collect();

        // Augment LSP results with unique tokens from the open buffers (vim-like
        // keyword completion). Dedupe by label so a word the server already
        // returned isn't listed twice; buffer words rank below exact LSP hits
        // via the shared fuzzy scorer once the prefix is applied.
        let existing: std::collections::HashSet<String> =
            items.iter().map(|i| i.label.clone()).collect();
        for w in self.buffer_word_items(&prefix) {
            if !existing.contains(&w.label) {
                items.push(w);
            }
        }

        if items.is_empty() {
            // As-you-type requests stay quiet; only an explicit invocation
            // reports an empty result.
            if !auto {
                self.bus.warn("no completions");
            }
            return;
        }

        let mut popup = Completion::new(anchor_row, anchor_col, items);
        // The user may have typed further chars between firing the request and
        // this response landing. Filter the freshly-opened popup by whatever is
        // currently between the anchor and the cursor so it shows the right
        // subset immediately rather than the full list for one frame.
        if !prefix.is_empty() {
            popup.set_prefix(&prefix);
        }
        if popup.is_empty() {
            return;
        }
        self.completion = Some(popup);
    }

    /// Accept the currently selected completion item, inserting its text
    /// into the buffer and dismissing the popup.
    ///
    /// Replace strategy: delete from `anchor_col` to the current cursor col
    /// on the same row, then insert `insert_text` at that position.
    /// TODO: honour `text_edit` with non-prefix ranges (filed for follow-up).
    pub(crate) fn accept_completion(&mut self) {
        let Some(popup) = self.completion.take() else {
            return;
        };
        let item = match popup.selected_item() {
            Some(i) => i.clone(),
            None => return,
        };

        let cursor = self.active_editor().buffer().cursor();
        let row = cursor.row;
        let cur_col = cursor.col;
        let anchor_col = popup.anchor_col.min(cur_col);

        // For Function/Method items: ensure parens exist and place cursor inside.
        // Strip trivial snippet markers ($0, ${0}) before examining the text.
        let raw_text = &item.insert_text;
        let is_fn = matches!(
            item.kind,
            crate::completion::CompletionKind::Function | crate::completion::CompletionKind::Method
        );

        let (actual_text, cursor_offset) = if is_fn {
            // Strip a trailing `$0` or `${0}` snippet placeholder if present.
            let stripped = if raw_text.ends_with("$0") {
                &raw_text[..raw_text.len() - 2]
            } else if raw_text.ends_with("${0}") {
                &raw_text[..raw_text.len() - 4]
            } else {
                raw_text.as_str()
            };

            if let Some(paren_pos) = stripped.find('(') {
                // Already has parens — place cursor after the `(`. `paren_pos`
                // is a byte index; the cursor column is a CHAR column, so count
                // chars before it rather than adding the byte offset.
                (
                    stripped.to_string(),
                    stripped[..paren_pos].chars().count() + 1,
                )
            } else {
                // Bare name — append `()` and place cursor between them.
                let with_parens = format!("{}()", stripped);
                let offset = stripped.chars().count() + 1; // after `(`
                (with_parens, offset)
            }
        } else {
            // Non-function: cursor at end of inserted text (char column).
            (raw_text.clone(), raw_text.chars().count())
        };

        // Replace [anchor_col, cur_col) with actual_text via the editor's
        // tracked mutation funnel. Going through `mutate_edit` (rather than
        // poking `buffer_mut()` directly) records a `ContentEdit` so settle
        // drains it → `syntax.apply_edits` updates the tree-sitter tree and
        // the LSP is told (didChange).
        // Without this, accepting a completion left the parse tree and the LSP
        // server with stale text — diagnostics / parse-error gutter signs for
        // the now-fixed line lingered until the next manual edit (#143).
        use hjkl_buffer::{
            Edit,
            Position,
        };
        self.active_editor_mut().mutate_edit(Edit::Replace {
            start: Position::new(row, anchor_col),
            end: Position::new(row, cur_col),
            with: actual_text,
        });

        // Move cursor to computed offset within the inserted text.
        let new_col = anchor_col + cursor_offset;
        self.active_editor_mut().jump_cursor(row, new_col);
        // completion was already taken via `take()` above, so it's already None.
    }
}

#[cfg(test)]
mod tests {
    // ── buffer_word_items harvest cache ───────────────────────────────────

    /// The harvest must be cached: a second call on unchanged buffers must
    /// not rescan (proven by `BufferWordsCache::scans`), and a content
    /// change must invalidate the cache and rescan. On the uncached
    /// implementation `scans` climbs on every call, so this is red there.
    #[test]
    fn buffer_word_items_caches_harvest_and_invalidates() {
        let mut app = super::App::new(None, false, None, None).unwrap();
        hjkl_engine::BufferEdit::replace_all(
            app.active_editor_mut().buffer_mut(),
            "alpha beta gamma\n",
        );

        let first = app.buffer_word_items("");
        assert!(!first.is_empty(), "seed words must be harvested");
        assert_eq!(
            app.buffer_words_cache.as_ref().unwrap().scans,
            1,
            "first call must scan exactly once"
        );

        let second = app.buffer_word_items("");
        let second_labels: Vec<&str> = second.iter().map(|i| i.label.as_str()).collect();
        let first_labels: Vec<&str> = first.iter().map(|i| i.label.as_str()).collect();
        assert_eq!(
            second_labels, first_labels,
            "unchanged buffers must yield the same items"
        );
        assert_eq!(
            app.buffer_words_cache.as_ref().unwrap().scans,
            1,
            "second call must hit the cache, not rescan"
        );

        hjkl_engine::BufferEdit::replace_all(
            app.active_editor_mut().buffer_mut(),
            "delta epsilon zeta\n",
        );
        let third = app.buffer_word_items("");
        assert_eq!(
            app.buffer_words_cache.as_ref().unwrap().scans,
            2,
            "a content change must invalidate the cache and rescan"
        );
        assert!(
            !third.iter().any(|i| i.label == "alpha"),
            "old words must be gone after the content change"
        );
        assert!(
            third.iter().any(|i| i.label == "delta"),
            "new words must appear after the content change"
        );
    }

    /// The `exclude` filter must apply per query against the cached harvest:
    /// two different excludes on unchanged buffers must both filter the same
    /// cached item set, proving the cache is reusable across excludes.
    #[test]
    fn buffer_word_items_exclude_filters_through_cache() {
        let mut app = super::App::new(None, false, None, None).unwrap();
        hjkl_engine::BufferEdit::replace_all(app.active_editor_mut().buffer_mut(), "foo foobar\n");

        let mut labels = |exclude: &str| -> Vec<String> {
            app.buffer_word_items(exclude)
                .into_iter()
                .map(|i| i.label)
                .collect()
        };

        let without_foo = labels("foo");
        assert!(
            without_foo.iter().any(|l| l == "foobar"),
            "foobar must survive excluding foo: {without_foo:?}"
        );
        assert!(
            !without_foo.iter().any(|l| l == "foo"),
            "foo must be excluded: {without_foo:?}"
        );

        let without_foobar = labels("foobar");
        assert!(
            without_foobar.iter().any(|l| l == "foo"),
            "foo must survive excluding foobar: {without_foobar:?}"
        );
        assert!(
            !without_foobar.iter().any(|l| l == "foobar"),
            "foobar must be excluded: {without_foobar:?}"
        );
        // Both queries were served from the same single harvest.
        assert_eq!(app.buffer_words_cache.as_ref().unwrap().scans, 1);
    }
}
