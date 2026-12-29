//! Initial and incremental parsing for byte slices and ropes.

use std::ops::Range;
use std::time::Instant;

use tree_sitter::ParseOptions;

use super::Highlighter;
use super::parse_counter;

/// The parsed syntax tree for a buffer, plus a dirty flag for incremental
/// update bookkeeping.
pub struct Syntax {
    pub(crate) tree: tree_sitter::Tree,
    pub dirty: bool,
}

impl Syntax {
    /// Access the underlying tree-sitter `Tree`.
    pub fn tree(&self) -> &tree_sitter::Tree {
        &self.tree
    }
}

/// Default parser timeout for `parse_incremental`, in microseconds.
/// `0` = no timeout (fast path that takes the direct `Parser::parse`
/// call instead of the streaming callback form).
pub(super) const DEFAULT_PARSE_TIMEOUT_MICROS: u64 = 0;

impl Highlighter {
    /// Apply an `InputEdit` to the retained tree, if any. No-op when the
    /// highlighter has no retained tree.
    ///
    /// The parent-spans cache was removed (bonsai cache redesign). The tree
    /// is the only cache — `highlight_range` walks the tree on every call.
    /// Child caches stay intact: `spans_by_hash` is keyed by
    /// `(language, content_hash)`, so unchanged injection blocks survive the
    /// edit; changed blocks miss naturally because their bytes hash
    /// differently, and `evict_stale` prunes entries whose `(lang, hash)`
    /// pairs no longer appear in the current render.
    pub fn edit(&mut self, edit: &tree_sitter::InputEdit) {
        if let Some(tree) = self.tree.as_mut() {
            tree.edit(edit);
        }
    }

    /// Reparse `source` against the retained tree (if any) under the
    /// configured timeout. Returns `true` on success, replacing the
    /// retained tree. Returns `false` on timeout, leaving the previous
    /// retained tree in place.
    ///
    /// **Important:** when this returns `false`, do not call
    /// [`Highlighter::highlight_range`] until a subsequent
    /// `parse_incremental` succeeds — the retained tree is stale relative
    /// to `source`.
    ///
    /// The parent-spans cache has been removed. The tree is the only cache.
    /// `highlight_range` walks the tree (via `QueryCursor::set_byte_range`)
    /// on every call; no post-parse cache update is needed here.
    pub fn parse_incremental(&mut self, source: &[u8]) -> bool {
        if self.parse_timeout_micros == 0 {
            match self.parser.parse(source, self.tree.as_ref()) {
                Some(t) => {
                    self.tree = Some(t);
                    true
                }
                None => false,
            }
        } else {
            let deadline =
                Instant::now() + std::time::Duration::from_micros(self.parse_timeout_micros);
            let mut progress = move |_state: &tree_sitter::ParseState| {
                if Instant::now() >= deadline {
                    return std::ops::ControlFlow::Break(());
                }
                std::ops::ControlFlow::Continue(())
            };
            let mut opts = ParseOptions::new().progress_callback(&mut progress);
            let bytes = source;
            let len = bytes.len();
            match self.parser.parse_with_options(
                &mut |i, _| {
                    if i < len {
                        &bytes[i..]
                    } else {
                        Default::default()
                    }
                },
                self.tree.as_ref(),
                Some(opts.reborrow()),
            ) {
                Some(t) => {
                    self.tree = Some(t);
                    true
                }
                None => false,
            }
        }
    }

    /// Like `parse_incremental` but on success returns the byte ranges
    /// tree-sitter reports as structurally changed between the prior
    /// retained tree (with `tree.edit` deltas already applied via
    /// [`Highlighter::edit`]) and the freshly-parsed tree. Empty on
    /// initial parse (no prior tree to diff against). Returns `None` on
    /// parse failure / timeout.
    pub fn parse_incremental_with_changes(&mut self, source: &[u8]) -> Option<Vec<Range<usize>>> {
        let old_tree = self.tree.clone();
        if self.parse_timeout_micros == 0 {
            let result = self.parser.parse(source, self.tree.as_ref());
            return match result {
                Some(t) => {
                    let changes: Vec<Range<usize>> = old_tree
                        .as_ref()
                        .map(|old| {
                            old.changed_ranges(&t)
                                .map(|r| r.start_byte..r.end_byte)
                                .collect()
                        })
                        .unwrap_or_default();
                    self.tree = Some(t);
                    Some(changes)
                }
                None => None,
            };
        }
        let deadline = Instant::now() + std::time::Duration::from_micros(self.parse_timeout_micros);
        let mut progress = move |_state: &tree_sitter::ParseState| {
            if Instant::now() >= deadline {
                return std::ops::ControlFlow::Break(());
            }
            std::ops::ControlFlow::Continue(())
        };
        let mut opts = ParseOptions::new().progress_callback(&mut progress);
        let bytes = source;
        let len = bytes.len();
        let result = self.parser.parse_with_options(
            &mut |i, _| {
                if i < len {
                    &bytes[i..]
                } else {
                    Default::default()
                }
            },
            self.tree.as_ref(),
            Some(opts.reborrow()),
        );
        match result {
            Some(t) => {
                let changes: Vec<Range<usize>> = old_tree
                    .as_ref()
                    .map(|old| {
                        old.changed_ranges(&t)
                            .map(|r| r.start_byte..r.end_byte)
                            .collect()
                    })
                    .unwrap_or_default();
                self.tree = Some(t);
                Some(changes)
            }
            None => None,
        }
    }

    /// Parse `source` from scratch with the parser timeout disabled. Used on
    /// initial load and after `reset()`.
    pub fn parse_initial(&mut self, source: &[u8]) {
        parse_counter::increment();

        let result = self.parser.parse(source, None);
        if let Some(t) = result {
            self.tree = Some(t);
        }
    }

    /// Parse `rope` from scratch without building a contiguous `String`.
    ///
    /// Tree-sitter's `parse_with_options` callback receives a byte offset and
    /// returns a chunk starting there. `ropey::Rope::chunk_at_byte` is O(log N)
    /// and returns a reference into the rope's internal B-tree node — no full
    /// document copy required.
    ///
    /// Equivalent to `parse_initial(rope.to_string().as_bytes())` but avoids
    /// the O(N) allocation. On a 1.86 M-line / 3 MB document this saves ~3 MB
    /// per dirty_gen tick.
    pub fn parse_initial_rope(&mut self, rope: &ropey::Rope) {
        parse_counter::increment();
        let total_bytes = rope.len_bytes();
        let result = self.parser.parse_with_options(
            &mut |byte_offset: usize, _position: tree_sitter::Point| -> &[u8] {
                if byte_offset >= total_bytes {
                    return &[];
                }
                let (chunk, chunk_start, _, _) = rope.chunk_at_byte(byte_offset);
                let offset_within_chunk = byte_offset - chunk_start;
                &chunk.as_bytes()[offset_within_chunk..]
            },
            None,
            None,
        );
        if let Some(t) = result {
            self.tree = Some(t);
        }
    }

    /// Reparse `rope` against the retained tree (if any). Returns `true` on
    /// success. Streaming — no contiguous `String` allocation.
    ///
    /// Same semantics as `parse_incremental(&[u8])` but reads bytes chunk-by-
    /// chunk from the rope's internal B-tree nodes via `chunk_at_byte`.
    pub fn parse_incremental_rope(&mut self, rope: &ropey::Rope) -> bool {
        let total_bytes = rope.len_bytes();
        if self.parse_timeout_micros == 0 {
            let result = self.parser.parse_with_options(
                &mut |byte_offset: usize, _position: tree_sitter::Point| -> &[u8] {
                    if byte_offset >= total_bytes {
                        return &[];
                    }
                    let (chunk, chunk_start, _, _) = rope.chunk_at_byte(byte_offset);
                    let offset_within_chunk = byte_offset - chunk_start;
                    &chunk.as_bytes()[offset_within_chunk..]
                },
                self.tree.as_ref(),
                None,
            );
            match result {
                Some(t) => {
                    self.tree = Some(t);
                    true
                }
                None => false,
            }
        } else {
            let deadline =
                Instant::now() + std::time::Duration::from_micros(self.parse_timeout_micros);
            let mut progress = move |_state: &tree_sitter::ParseState| {
                if Instant::now() >= deadline {
                    return std::ops::ControlFlow::Break(());
                }
                std::ops::ControlFlow::Continue(())
            };
            let mut opts = ParseOptions::new().progress_callback(&mut progress);
            let result = self.parser.parse_with_options(
                &mut |byte_offset: usize, _position: tree_sitter::Point| -> &[u8] {
                    if byte_offset >= total_bytes {
                        return &[];
                    }
                    let (chunk, chunk_start, _, _) = rope.chunk_at_byte(byte_offset);
                    let offset_within_chunk = byte_offset - chunk_start;
                    &chunk.as_bytes()[offset_within_chunk..]
                },
                self.tree.as_ref(),
                Some(opts.reborrow()),
            );
            match result {
                Some(t) => {
                    self.tree = Some(t);
                    true
                }
                None => false,
            }
        }
    }

    /// Read accessor for the retained tree.
    pub fn tree(&self) -> Option<&tree_sitter::Tree> {
        self.tree.as_ref()
    }

    /// Override the parser timeout used by `parse_incremental`. `0` disables
    /// the timeout.
    pub fn set_parse_timeout_micros(&mut self, micros: u64) {
        self.parse_timeout_micros = micros;
    }

    /// Drop the retained tree.
    pub fn reset(&mut self) {
        self.tree = None;
        self.child_cache.spans_by_hash.clear();
    }

    /// Parse `source` and return the resulting `Syntax`. Standalone — does
    /// not touch the retained tree.
    pub fn parse(&mut self, source: &[u8]) -> Option<Syntax> {
        let tree = self.parser.parse(source, None)?;
        Some(Syntax { tree, dirty: false })
    }
}

#[cfg(test)]
mod tests {
    use super::super::Highlighter;
    use super::super::tests::c_grammar_loader;

    #[test]
    #[ignore = "network + compiler"]
    fn parse_returns_syntax() {
        let (g, _tmp) = c_grammar_loader();
        let mut h = Highlighter::new(g).unwrap();
        let syntax = h.parse(b"int main() {}");
        assert!(syntax.is_some());
    }

    #[test]
    #[ignore = "network + compiler"]
    fn incremental_edit_matches_cold_parse() {
        let (g, _tmp) = c_grammar_loader();
        let pre: &[u8] = b"int main() {}";
        let post: &[u8] = b"int Xmain() {}";

        let mut h_inc = Highlighter::new(g.clone()).unwrap();
        h_inc.parse_initial(pre);
        let edit = tree_sitter::InputEdit {
            start_byte: 4,
            old_end_byte: 4,
            new_end_byte: 5,
            start_position: tree_sitter::Point { row: 0, column: 4 },
            old_end_position: tree_sitter::Point { row: 0, column: 4 },
            new_end_position: tree_sitter::Point { row: 0, column: 5 },
        };
        h_inc.edit(&edit);
        assert!(h_inc.parse_incremental(post));
        let inc_spans = h_inc.highlight_range(post, 0..post.len());

        let mut h_cold = Highlighter::new(g).unwrap();
        let cold_spans = h_cold.highlight(post);

        assert_eq!(inc_spans, cold_spans);
    }

    #[test]
    #[ignore = "network + compiler"]
    fn reset_clears_tree() {
        let (g, _tmp) = c_grammar_loader();
        let mut h = Highlighter::new(g).unwrap();
        h.parse_initial(b"int main() {}");
        assert!(h.tree().is_some());
        h.reset();
        assert!(h.tree().is_none());
    }
}
