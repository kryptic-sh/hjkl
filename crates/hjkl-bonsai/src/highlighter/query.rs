//! Highlight query execution, predicate evaluation, and directive metadata.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::OnceLock;

use tree_sitter::{
    QueryCursor,
    QueryPredicateArg,
    StreamingIterator as _,
};

use super::Highlighter;
use super::spans::{
    HighlightSpan,
    sort_by_start_then_depth,
};
use crate::predicate::{
    MatchContext,
    MatchMetadata,
    MetaValue,
    PredicateArg,
    Source,
};

/// Global set of unknown predicate names that have already been warned about.
/// Using `OnceLock<std::sync::Mutex<HashSet<String>>>` so we warn exactly once
/// per process per unknown name, avoiding log spam.
static WARNED_PREDICATES: OnceLock<std::sync::Mutex<std::collections::HashSet<String>>> =
    OnceLock::new();

fn warn_unknown_predicate_once(name: &str) {
    let set =
        WARNED_PREDICATES.get_or_init(|| std::sync::Mutex::new(std::collections::HashSet::new()));
    if let Ok(mut guard) = set.lock()
        && guard.insert(name.to_string())
    {
        tracing::warn!(predicate = name, "unknown predicate — match still emitted");
    }
}

impl Highlighter {
    /// Run the highlights query against the retained tree, scoped to
    /// `byte_range`. Returns spans whose byte range overlaps `byte_range`,
    /// sorted by start byte. Empty when there's no retained tree.
    ///
    /// The parent-spans cache has been removed (bonsai cache redesign).
    /// This method walks the tree-sitter query restricted to `byte_range`
    /// via `QueryCursor::set_byte_range` on every call. The tree is the
    /// only cache — no incremental span cache needed.
    pub fn highlight_range(
        &mut self,
        source: &[u8],
        byte_range: Range<usize>,
    ) -> Vec<HighlightSpan> {
        let Some(tree) = self.tree.as_ref() else {
            return Vec::new();
        };

        let mut cursor = QueryCursor::new();
        cursor.set_byte_range(byte_range);
        let mut matches = cursor.matches(&self.compiled.query, tree.root_node(), source);

        let registry = &self.registry;
        let capture_names = &self.compiled.capture_names;
        let pre_extracted = &self.compiled.pre_extracted;

        let mut spans: Vec<HighlightSpan> = Vec::new();
        let pattern_info = &self.compiled.pattern_info;
        while let Some(m) = matches.next() {
            let pattern_idx = m.pattern_index;
            let info = pattern_info.get(pattern_idx).copied().unwrap_or_default();

            // Build the (capture_idx, node) pairs used by MatchContext —
            // only when the pattern actually invokes predicates or
            // directives that need them. For most highlight-only patterns
            // (Rust ~95% of matches) this branch is skipped entirely.
            let cap_pairs: Vec<(u32, tree_sitter::Node<'_>)> = if info.needs_cap_pairs() {
                m.captures().iter().map(|c| (c.index, c.node)).collect()
            } else {
                Vec::new()
            };

            if info.has_predicate {
                let mut skip_match = false;
                for pred in self.compiled.query.general_predicates(pattern_idx) {
                    let op = pred.operator.as_ref();
                    if !op.ends_with('?') {
                        continue;
                    }
                    let args: Vec<PredicateArg<'_>> = pred
                        .args
                        .iter()
                        .map(|a| match a {
                            QueryPredicateArg::Capture(idx) => PredicateArg::Capture(*idx),
                            QueryPredicateArg::String(s) => PredicateArg::Str(s.as_ref()),
                        })
                        .collect();
                    let ctx = MatchContext {
                        pattern_index: pattern_idx,
                        captures: &cap_pairs,
                        source,
                        src: None,
                        args: &args,
                        capture_names,
                    };
                    match registry.get_predicate(op) {
                        Some(p) => {
                            if !p.eval(&ctx) {
                                skip_match = true;
                                break;
                            }
                        }
                        None => warn_unknown_predicate_once(op),
                    }
                }
                if skip_match {
                    continue;
                }
            }

            // Build MatchMetadata only if any source actually contributes.
            let meta = if info.needs_meta() {
                let mut meta = MatchMetadata::default();
                if info.has_property_setting {
                    for prop in self.compiled.query.property_settings(pattern_idx) {
                        let key = prop.key.as_ref();
                        let val = prop.value.as_deref();
                        let value = match val {
                            Some(v) => MetaValue::Str(v.to_string()),
                            None => MetaValue::Bool(true),
                        };
                        if let Some(cap_id) = prop.capture_id {
                            meta.capture_mut(cap_id as u32)
                                .insert(key.to_string(), value);
                        } else {
                            meta.pattern.insert(key.to_string(), value);
                        }
                    }
                }
                if info.has_directive {
                    for pred in self.compiled.query.general_predicates(pattern_idx) {
                        let op = pred.operator.as_ref();
                        if !op.ends_with('!') {
                            continue;
                        }
                        let args: Vec<PredicateArg<'_>> = pred
                            .args
                            .iter()
                            .map(|a| match a {
                                QueryPredicateArg::Capture(idx) => PredicateArg::Capture(*idx),
                                QueryPredicateArg::String(s) => PredicateArg::Str(s.as_ref()),
                            })
                            .collect();
                        let ctx = MatchContext {
                            pattern_index: pattern_idx,
                            captures: &cap_pairs,
                            source,
                            src: None,
                            args: &args,
                            capture_names,
                        };
                        if let Some(d) = registry.get_directive(op) {
                            d.apply(&ctx, &mut meta);
                        } else {
                            warn_unknown_predicate_once(op);
                        }
                    }
                }
                if info.has_pre_extracted {
                    for pe in pre_extracted
                        .iter()
                        .filter(|d| d.pattern_index == pattern_idx)
                    {
                        let cap_idx = self.compiled.capture_index.get(&pe.capture_name).copied();
                        if let Some(cap_idx) = cap_idx {
                            let value = match &pe.value {
                                Some(v) => MetaValue::Str(v.clone()),
                                None => MetaValue::Bool(true),
                            };
                            meta.capture_mut(cap_idx).insert(pe.key.clone(), value);
                        }
                    }
                }
                Some(meta)
            } else {
                None
            };

            // Emit spans for each capture in the match.
            for capture in m.captures() {
                let node = capture.node;
                let start = node.start_byte();
                let end = node.end_byte();
                if start >= end || end > source.len() {
                    continue;
                }
                let capture_name = capture_names[capture.index as usize].clone();

                // Skip the HashMap clone for the common no-meta path
                // (HashMap::new() is alloc-free at zero capacity, so the
                // resulting empty map stays cheap).
                let span_meta: HashMap<String, MetaValue> = match meta.as_ref() {
                    Some(meta)
                        if !meta.pattern.is_empty()
                            || meta.per_capture.contains_key(&capture.index) =>
                    {
                        let mut m = meta.pattern.clone();
                        if let Some(cap_meta) = meta.per_capture.get(&capture.index) {
                            for (k, v) in cap_meta {
                                m.insert(k.clone(), v.clone());
                            }
                        }
                        m
                    }
                    _ => HashMap::new(),
                };

                spans.push(HighlightSpan {
                    byte_range: start..end,
                    capture: capture_name,
                    metadata: if span_meta.is_empty() {
                        None
                    } else {
                        Some(Box::new(span_meta))
                    },
                });
            }
        }

        sort_by_start_then_depth(&mut spans);
        spans
    }

    /// Parse `source` and run the highlights query, returning all
    /// `HighlightSpan`s in source order.
    pub fn highlight(&mut self, source: &[u8]) -> Vec<HighlightSpan> {
        if self.tree.is_none() {
            self.parse_initial(source);
        } else if !self.parse_incremental(source) {
            return Vec::new();
        }
        self.highlight_range(source, 0..source.len())
    }

    /// Like [`Highlighter::highlight_range`] but reads source text from a
    /// `ropey::Rope` instead of a contiguous `&[u8]`.
    ///
    /// Tree-sitter's `TextProvider` closure receives per-node byte slices
    /// directly from the rope's B-tree chunks — no full-document `String`
    /// materialised. The retained parse tree (built via
    /// [`Highlighter::parse_initial_rope`] / [`Highlighter::parse_incremental_rope`])
    /// must already reflect `rope` before this is called.
    ///
    /// Predicate/directive evaluation goes through `Source::Rope` so
    /// `capture_text` reads per-capture slices on demand rather than
    /// indexing into a monolithic buffer.
    pub fn highlight_range_rope(
        &mut self,
        rope: &ropey::Rope,
        byte_range: Range<usize>,
    ) -> Vec<HighlightSpan> {
        let Some(tree) = self.tree.as_ref() else {
            return Vec::new();
        };

        let source_len = rope.len_bytes();
        let total_bytes = source_len;
        let mut cursor = QueryCursor::new();
        cursor.set_byte_range(byte_range);

        // Rope-backed text-provider: tree-sitter calls the closure with each
        // matched node to extract its text for predicate evaluation.
        // `rope_node_chunks` materialises only the node's byte range — no
        // full-document copy.
        let src = Source::Rope(rope);
        let mut matches = cursor.matches(
            &self.compiled.query,
            tree.root_node(),
            |node: tree_sitter::Node| {
                let s = node.start_byte();
                let e = node.end_byte().min(total_bytes);
                if s >= e {
                    rope_node_chunks(rope, 0, 0)
                } else {
                    rope_node_chunks(rope, s, e)
                }
            },
        );

        let registry = &self.registry;
        let capture_names = &self.compiled.capture_names;
        let pre_extracted = &self.compiled.pre_extracted;
        let pattern_info = &self.compiled.pattern_info;

        let mut spans: Vec<HighlightSpan> = Vec::new();

        while let Some(m) = matches.next() {
            let pattern_idx = m.pattern_index;
            let info = pattern_info.get(pattern_idx).copied().unwrap_or_default();

            let cap_pairs: Vec<(u32, tree_sitter::Node<'_>)> = if info.needs_cap_pairs() {
                m.captures().iter().map(|c| (c.index, c.node)).collect()
            } else {
                Vec::new()
            };

            if info.has_predicate {
                let mut skip_match = false;
                for pred in self.compiled.query.general_predicates(pattern_idx) {
                    let op = pred.operator.as_ref();
                    if !op.ends_with('?') {
                        continue;
                    }
                    let args: Vec<PredicateArg<'_>> = pred
                        .args
                        .iter()
                        .map(|a| match a {
                            QueryPredicateArg::Capture(idx) => PredicateArg::Capture(*idx),
                            QueryPredicateArg::String(s) => PredicateArg::Str(s.as_ref()),
                        })
                        .collect();
                    let ctx = MatchContext {
                        pattern_index: pattern_idx,
                        captures: &cap_pairs,
                        source: b"",
                        src: Some(&src),
                        args: &args,
                        capture_names,
                    };
                    match registry.get_predicate(op) {
                        Some(p) => {
                            if !p.eval(&ctx) {
                                skip_match = true;
                                break;
                            }
                        }
                        None => warn_unknown_predicate_once(op),
                    }
                }
                if skip_match {
                    continue;
                }
            }

            let meta = if info.needs_meta() {
                let mut meta = MatchMetadata::default();
                if info.has_property_setting {
                    for prop in self.compiled.query.property_settings(pattern_idx) {
                        let key = prop.key.as_ref();
                        let val = prop.value.as_deref();
                        let value = match val {
                            Some(v) => MetaValue::Str(v.to_string()),
                            None => MetaValue::Bool(true),
                        };
                        if let Some(cap_id) = prop.capture_id {
                            meta.capture_mut(cap_id as u32)
                                .insert(key.to_string(), value);
                        } else {
                            meta.pattern.insert(key.to_string(), value);
                        }
                    }
                }
                if info.has_directive {
                    for pred in self.compiled.query.general_predicates(pattern_idx) {
                        let op = pred.operator.as_ref();
                        if !op.ends_with('!') {
                            continue;
                        }
                        let args: Vec<PredicateArg<'_>> = pred
                            .args
                            .iter()
                            .map(|a| match a {
                                QueryPredicateArg::Capture(idx) => PredicateArg::Capture(*idx),
                                QueryPredicateArg::String(s) => PredicateArg::Str(s.as_ref()),
                            })
                            .collect();
                        let ctx = MatchContext {
                            pattern_index: pattern_idx,
                            captures: &cap_pairs,
                            source: b"",
                            src: Some(&src),
                            args: &args,
                            capture_names,
                        };
                        if let Some(d) = registry.get_directive(op) {
                            d.apply(&ctx, &mut meta);
                        } else {
                            warn_unknown_predicate_once(op);
                        }
                    }
                }
                if info.has_pre_extracted {
                    for pe in pre_extracted
                        .iter()
                        .filter(|d| d.pattern_index == pattern_idx)
                    {
                        let cap_idx = self.compiled.capture_index.get(&pe.capture_name).copied();
                        if let Some(cap_idx) = cap_idx {
                            let value = match &pe.value {
                                Some(v) => MetaValue::Str(v.clone()),
                                None => MetaValue::Bool(true),
                            };
                            meta.capture_mut(cap_idx).insert(pe.key.clone(), value);
                        }
                    }
                }
                Some(meta)
            } else {
                None
            };

            for capture in m.captures() {
                let node = capture.node;
                let start = node.start_byte();
                let end = node.end_byte();
                if start >= end || end > source_len {
                    continue;
                }
                let capture_name = capture_names[capture.index as usize].clone();

                let span_meta: HashMap<String, MetaValue> = match meta.as_ref() {
                    Some(meta)
                        if !meta.pattern.is_empty()
                            || meta.per_capture.contains_key(&capture.index) =>
                    {
                        let mut m = meta.pattern.clone();
                        if let Some(cap_meta) = meta.per_capture.get(&capture.index) {
                            for (k, v) in cap_meta {
                                m.insert(k.clone(), v.clone());
                            }
                        }
                        m
                    }
                    _ => HashMap::new(),
                };

                spans.push(HighlightSpan {
                    byte_range: start..end,
                    capture: capture_name,
                    metadata: if span_meta.is_empty() {
                        None
                    } else {
                        Some(Box::new(span_meta))
                    },
                });
            }
        }

        sort_by_start_then_depth(&mut spans);
        spans
    }
}

/// Build a byte-slice iterator for a node's range from a `ropey::Rope`.
///
/// Called inside the `QueryCursor::matches` closure for rope-based highlight
/// methods. Returns a `Vec<u8>` iterator for the node bytes. Allocating a
/// small Vec per node is fine — nodes are typically identifiers / keywords
/// (a few to a few hundred bytes), and the query cursor calls this at most
/// once per captured node per match.
pub(super) fn rope_node_chunks(
    rope: &ropey::Rope,
    start: usize,
    end: usize,
) -> impl Iterator<Item = Vec<u8>> {
    // Snap to char boundaries: a stale retained tree (reparse timed out) can
    // hand us offsets that split a multi-byte char in the current rope, and
    // `byte_slice` panics on those. Aligned nodes are unaffected (identity).
    let range = crate::rope_slice::safe_char_range(rope, start, end);
    if range.is_empty() {
        // Empty range — return an empty iterator. We box it to unify the type.
        Box::new(std::iter::empty()) as Box<dyn Iterator<Item = Vec<u8>>>
    } else {
        let bytes: Vec<u8> = rope
            .byte_slice(range)
            .chunks()
            .flat_map(|c| c.as_bytes().iter().copied())
            .collect();
        Box::new(std::iter::once(bytes))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use tree_sitter::{
        QueryCursor,
        QueryPredicateArg,
    };

    use super::super::compile::compile_query;
    use super::super::tests::{
        c_grammar_loader,
        html_grammar,
    };
    use super::*;
    use crate::predicate::PredicateRegistry;

    /// All highlighter tests need a real grammar (network clone + cc compile).
    /// Run with: `cargo test -p hjkl-bonsai -- --ignored`.
    #[test]
    #[ignore = "network + compiler"]
    fn highlights_c_keyword() {
        let (g, _tmp) = c_grammar_loader();
        let mut h = Highlighter::new(g).unwrap();
        let spans = h.highlight(b"int main() { return 0; }");
        assert!(
            spans.iter().any(|s| s.capture.starts_with("keyword")),
            "expected a keyword span; got: {spans:#?}"
        );
    }

    #[test]
    #[ignore = "network + compiler"]
    fn highlight_empty_input() {
        let (g, _tmp) = c_grammar_loader();
        let mut h = Highlighter::new(g).unwrap();
        let spans = h.highlight(b"");
        assert!(spans.is_empty());
    }

    // ── End-to-end html test ──────────────────────────────────────────────────

    /// End-to-end html test: install the real html grammar, highlight an HTML
    /// snippet with a URL attribute, and assert that:
    /// 1. `Highlighter::new` succeeds despite `(#set! @cap ...)` in the query.
    /// 2. The span covering the URL value has `metadata["url"]` set.
    #[test]
    #[ignore = "network + compiler: fetches html grammar"]
    fn html_set_directive_metadata_applied() {
        let (grammar, _tmp) = html_grammar();

        // The html highlights.scm (from nvim-treesitter html_tags) includes:
        // ((attribute (attribute_name) @_attr
        //    (quoted_attribute_value (attribute_value) @string.special.url))
        //   (#any-of? @_attr "href" "src")
        //   (#set! @string.special.url url @string.special.url))
        //
        // We inject this directly to test pre-extraction + application.
        let query_text = r#"((attribute
  (attribute_name) @_attr
  (quoted_attribute_value
    (attribute_value) @string.special.url))
  (#any-of? @_attr "href" "src")
  (#set! @string.special.url url @string.special.url))
(entity) @character.special"#;

        // Build a Grammar-like shim: use the real .so but with our test query.
        // Since Grammar::load_from_path reads queries from disk, we need to
        // verify the Highlighter's compile_query path directly via the helper.
        let language = grammar.language();
        let result = compile_query(language, query_text, "html-test");
        assert!(
            result.is_ok(),
            "compile_query must succeed: {:?}",
            result.err()
        );
        let (_query, pre_extracted) = result.unwrap();
        assert_eq!(
            pre_extracted.len(),
            1,
            "expected 1 pre-extracted directive: {pre_extracted:?}"
        );
        let pe = &pre_extracted[0];
        assert_eq!(pe.capture_name, "string.special.url");
        assert_eq!(pe.key, "url");
        assert_eq!(pe.value.as_deref(), Some("@string.special.url"));

        // Now do a real highlight with a one-shot Highlighter using the tested grammar.
        let mut h = Highlighter::new(grammar).unwrap();
        let source = b"<a href=\"https://example.com\">link</a>";
        let spans = h.highlight(source);

        // Find the span for the URL value (`https://example.com`).
        // It should carry metadata["url"].
        let url_start = source
            .windows(b"https://".len())
            .position(|w| w == b"https://")
            .expect("https:// not found in test source");
        // Match the URL value's exact range: the enclosing `@string` span
        // (the quoted value, quotes included) also *contains* `url_start`, and
        // a `contains` search finds that one first — which is how this
        // assertion used to read the priority-99 metadata off the wrong span.
        let url_range = url_start..url_start + "https://example.com".len();
        let url_span = spans
            .iter()
            .find(|s| s.byte_range == url_range)
            .unwrap_or_else(|| panic!("no span for the URL value {url_range:?}; got: {spans:#?}"));
        assert!(
            url_span.metadata().is_some_and(|m| m.contains_key("url")),
            "expected metadata[\"url\"] on the url span; metadata: {:?}",
            url_span.metadata
        );
    }

    // ── Unknown predicate: logged but not fatal ───────────────────────────────

    /// A query containing `(#bogus? @x)` must produce a span — the unknown
    /// predicate is warned about but does not veto the match.
    #[ignore = "network + compiler: fetches html grammar"]
    #[test]
    fn unknown_predicate_does_not_drop_match() {
        let (grammar, _tmp) = html_grammar();
        // Build a query with an unknown predicate attached to a simple pattern.
        let query_text = "((tag_name) @tag\n  (#bogus? @tag))";
        let language = grammar.language();
        let result = compile_query(language, query_text, "html-test");
        assert!(
            result.is_ok(),
            "compile_query must succeed: {:?}",
            result.err()
        );
        let (query, pre_extracted) = result.unwrap();
        assert!(pre_extracted.is_empty());

        // Now run the dispatcher manually.
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(language).unwrap();
        let source = b"<a href=\"x\">text</a>";
        let tree = parser.parse(source, None).unwrap();
        let capture_names: Vec<Arc<str>> = query
            .capture_names()
            .iter()
            .map(|s| Arc::from(*s))
            .collect();

        let registry = PredicateRegistry::with_builtins();
        let mut cursor = QueryCursor::new();
        let mut matches_iter = cursor.matches(&query, tree.root_node(), source.as_ref());
        let mut found_tag = false;
        while let Some(m) = matches_iter.next() {
            let cap_pairs: Vec<(u32, tree_sitter::Node<'_>)> =
                m.captures().iter().map(|c| (c.index, c.node)).collect();
            let mut skip = false;
            for pred in query.general_predicates(m.pattern_index) {
                let op = pred.operator.as_ref();
                if !op.ends_with('?') {
                    continue;
                }
                let args: Vec<PredicateArg<'_>> = pred
                    .args
                    .iter()
                    .map(|a| match a {
                        QueryPredicateArg::Capture(idx) => PredicateArg::Capture(*idx),
                        QueryPredicateArg::String(s) => PredicateArg::Str(s.as_ref()),
                    })
                    .collect();
                let ctx = MatchContext {
                    pattern_index: m.pattern_index,
                    captures: &cap_pairs,
                    source,
                    src: None,
                    args: &args,
                    capture_names: &capture_names,
                };
                match registry.get_predicate(op) {
                    Some(p) => {
                        if !p.eval(&ctx) {
                            skip = true;
                            break;
                        }
                    }
                    None => {
                        warn_unknown_predicate_once(op);
                        // Don't veto.
                    }
                }
            }
            if !skip {
                for cap in m.captures() {
                    let name = &capture_names[cap.index as usize];
                    if &**name == "tag" {
                        found_tag = true;
                    }
                }
            }
        }
        assert!(
            found_tag,
            "tag span must still be emitted despite unknown predicate"
        );
    }

    // ── Custom consumer predicate that always returns false ───────────────────

    /// Register a closure-based predicate that always returns false and assert
    /// that all matches from patterns using it are dropped.
    #[test]
    #[ignore = "network + compiler: fetches html grammar"]
    fn custom_predicate_always_false_drops_matches() {
        let (grammar, _tmp) = html_grammar();
        let query_text = "((tag_name) @tag\n  (#my-false? @tag))";
        let language = grammar.language();
        let result = compile_query(language, query_text, "html-test");
        assert!(result.is_ok());
        let (query, _) = result.unwrap();
        let capture_names: Vec<Arc<str>> = query
            .capture_names()
            .iter()
            .map(|s| Arc::from(*s))
            .collect();

        let mut registry = PredicateRegistry::with_builtins();
        registry.register_predicate(crate::predicate::predicate_fn("my-false?", |_ctx| false));

        let mut parser = tree_sitter::Parser::new();
        parser.set_language(language).unwrap();
        let source = b"<a href=\"x\">text</a>";
        let tree = parser.parse(source, None).unwrap();

        let mut cursor = QueryCursor::new();
        let mut matches_iter = cursor.matches(&query, tree.root_node(), source.as_ref());
        let mut found_tag = false;
        while let Some(m) = matches_iter.next() {
            let cap_pairs: Vec<(u32, tree_sitter::Node<'_>)> =
                m.captures().iter().map(|c| (c.index, c.node)).collect();
            let mut skip = false;
            for pred in query.general_predicates(m.pattern_index) {
                let op = pred.operator.as_ref();
                if !op.ends_with('?') {
                    continue;
                }
                let args: Vec<PredicateArg<'_>> = pred
                    .args
                    .iter()
                    .map(|a| match a {
                        QueryPredicateArg::Capture(idx) => PredicateArg::Capture(*idx),
                        QueryPredicateArg::String(s) => PredicateArg::Str(s.as_ref()),
                    })
                    .collect();
                let ctx = MatchContext {
                    pattern_index: m.pattern_index,
                    captures: &cap_pairs,
                    source,
                    src: None,
                    args: &args,
                    capture_names: &capture_names,
                };
                if let Some(p) = registry.get_predicate(op)
                    && !p.eval(&ctx)
                {
                    skip = true;
                    break;
                }
            }
            if !skip {
                for cap in m.captures() {
                    let name = &capture_names[cap.index as usize];
                    if &**name == "tag" {
                        found_tag = true;
                    }
                }
            }
        }
        assert!(
            !found_tag,
            "all matches should be dropped by always-false predicate"
        );
    }

    // ── Rope highlight variants ───────────────────────────────────────────────

    /// Smoke: `highlight_range_rope` produces identical spans to the bytes
    /// variant on a small C snippet.
    #[test]
    #[ignore = "network + compiler"]
    fn highlight_range_rope_matches_bytes_variant() {
        let (g, _tmp) = c_grammar_loader();
        let source = b"int main() { return 0; }";
        let rope = ropey::Rope::from_str(std::str::from_utf8(source).unwrap());

        let mut h_bytes = Highlighter::new(g.clone()).unwrap();
        h_bytes.parse_initial(source);
        let spans_bytes = h_bytes.highlight_range(source, 0..source.len());

        let mut h_rope = Highlighter::new(g).unwrap();
        h_rope.parse_initial_rope(&rope);
        let spans_rope = h_rope.highlight_range_rope(&rope, 0..rope.len_bytes());

        assert_eq!(
            spans_bytes, spans_rope,
            "rope variant must produce identical spans to bytes variant"
        );
    }
}
