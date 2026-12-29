//! Language injection query execution and child highlighter caching.

use std::collections::{
    HashMap,
    HashSet,
};
use std::hash::{
    DefaultHasher,
    Hash,
    Hasher,
};
use std::ops::Range;
use std::sync::Arc;

use tree_sitter::{
    Query,
    QueryCursor,
    StreamingIterator as _,
};

use super::Highlighter;
use super::query::rope_node_chunks;
use super::spans::{
    HighlightSpan,
    sort_by_start_then_depth,
};
use crate::runtime::Grammar;

/// Index for `@injection.language` capture.
pub const INJ_LANG_CAPTURE: &str = "injection.language";
/// Index for `@injection.content` capture.
pub const INJ_CONTENT_CAPTURE: &str = "injection.content";

/// FNV-1a-inspired fast hash of a byte slice.  Standard library's
/// `DefaultHasher` is good enough — all we need is collision resistance across
/// typical code-block content, not cryptographic security.
pub fn hash_bytes(b: &[u8]) -> u64 {
    let mut h = DefaultHasher::new();
    b.hash(&mut h);
    h.finish()
}

/// One cached child highlighter, together with the content hash that was used
/// to build the parse tree so we can detect content drift even when the byte
/// range is identical (e.g. the user replaces one code block with another of
/// the same length).
struct CachedChild {
    highlighter: Highlighter,
    /// FNV hash of the slice that was last parsed (matches the latest
    /// `spans_by_hash` entry the highlighter was used to produce). Only kept
    /// to short-circuit `parse_initial` when re-rendering the same slice
    /// twice in a row.
    source_hash: u64,
}

/// Cache of child `Highlighter` instances, keyed by **language name only**.
///
/// Keying by `(language, content_range_start, content_range_end)` was the
/// original design but it invalidates on every keystroke inside an injected
/// region — typing one char in an HTML `<style>` block shifts the end byte,
/// blowing the cache + triggering a full `Highlighter::new` (which calls
/// the expensive `compile_query` on the child's `highlights.scm`) every
/// char. That was the dominant per-keystroke cost on injected files
/// (~10-50 ms / char on HTML + CSS), measured under the plan-B sync
/// query path.
///
/// Lang-only keying lets the same `Highlighter` (and its compiled query)
/// survive across edits — only the cheap `parse_initial` on the slice
/// re-runs.
///
/// Eviction policy: after each call the cache is pruned to only the
/// languages that appeared in the *current* injection set, bounded by
/// how many distinct languages a single document can embed (typically 1-3).
#[derive(Default)]
pub(super) struct ChildCache {
    /// One Highlighter per language (compile_query is the expensive part —
    /// retained across content changes).
    map: HashMap<String, CachedChild>,
    /// Span cache keyed by `(language, content_hash)`. Multiple `<style>`
    /// blocks (HTML + N CSS chunks) all share the per-lang highlighter but
    /// get their own spans entry, so scrolling past a 19-chunk doc doesn't
    /// redo the CSS query 19 times per tick.
    ///
    /// Keying by content hash ALONE is unsound: two injections with
    /// byte-identical content but different languages (e.g. two fenced code
    /// blocks in the same markdown doc, one ```js and one ```python, both
    /// containing `x = 1`) hash to the same `content_hash`. A hash-only key
    /// would let the second lookup silently reuse the first block's
    /// wrong-language spans. Nesting by language name first keeps each
    /// language's hash space independent.
    pub(super) spans_by_hash: HashMap<String, HashMap<u64, Vec<HighlightSpan>>>,
}

impl ChildCache {
    fn get_highlighter(&mut self, lang: &str) -> Option<&mut CachedChild> {
        self.map.get_mut(lang)
    }

    fn get_spans(&self, lang: &str, content_hash: u64) -> Option<&[HighlightSpan]> {
        self.spans_by_hash
            .get(lang)?
            .get(&content_hash)
            .map(Vec::as_slice)
    }

    fn insert_spans(&mut self, lang: &str, content_hash: u64, spans: Vec<HighlightSpan>) {
        self.spans_by_hash
            .entry(lang.to_string())
            .or_default()
            .insert(content_hash, spans);
    }

    /// Insert a freshly built `Highlighter` for `lang`.
    fn insert_highlighter(&mut self, lang: String, hl: Highlighter, content_hash: u64) {
        self.map.insert(
            lang,
            CachedChild {
                highlighter: hl,
                source_hash: content_hash,
            },
        );
    }

    /// Remove highlighter entries for unused langs + span entries for unused
    /// content hashes. Bounds memory at the working set this render touched.
    /// Consistent with the `(lang, hash)` key: langs not in `keep_langs` lose
    /// their whole inner map, and surviving langs are pruned to only the
    /// hashes still referenced this render.
    fn evict_stale(&mut self, keep_langs: &HashSet<String>, keep_hashes: &HashSet<u64>) {
        self.map.retain(|k, _| keep_langs.contains(k));
        self.spans_by_hash.retain(|lang, hashes| {
            let keep = keep_langs.contains(lang);
            if keep {
                hashes.retain(|h, _| keep_hashes.contains(h));
            }
            keep
        });
    }
}

/// `true` when `name` is a plausible injection language name: non-empty,
/// ≤ 64 bytes, ASCII alphanumerics / `-` / `_` only. Tree-sitter language
/// names are ASCII, so anything else is captured text, not a language.
fn valid_injection_lang(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Push `(name, range)` onto `injections` when `name` passes
/// [`valid_injection_lang`].
fn push_injection(injections: &mut Vec<(String, Range<usize>)>, name: String, range: Range<usize>) {
    if valid_injection_lang(&name) {
        injections.push((name, range));
    }
}

impl Highlighter {
    /// Read accessor for this grammar's compiled `injections.scm` query, or
    /// `None` when the grammar ships none / it failed to compile.
    ///
    /// Exposed so [`crate::folds::extract_fold_ranges_rope_with_injections`]
    /// can find injected regions using the SAME compiled query the highlighter
    /// uses — compiled once per grammar into the shared compiled artifacts,
    /// never twice.
    pub fn injection_query(&self) -> Option<&Query> {
        self.compiled.injection_query.as_ref()
    }

    /// Parse `source`, run the highlights query, and recursively highlight any
    /// injected language ranges declared in `injections.scm`.
    ///
    /// `resolve` is called with a language name string (e.g. `"rust"`) and
    /// should return a loaded `Grammar` for that language, or `None` to skip
    /// the injection. The closure is invoked once per injected language name
    /// found in the source — callers should memoize if repeated lookups are
    /// expensive.
    ///
    /// ## Merge semantics (v1)
    ///
    /// Child spans (from injected language parsers) are collected and their
    /// byte offsets translated back into parent-buffer coordinates. For
    /// rendering, child spans win inside the injected range: parent spans that
    /// fall entirely within an injected range are dropped; parent spans that
    /// partially overlap are kept as-is (rare in practice — a parser node
    /// seldom straddles a code-fence boundary). The result is sorted by
    /// `byte_range.start`.
    ///
    /// When `injections.scm` is absent or produces no matches, this method
    /// behaves identically to [`Highlighter::highlight`].
    pub fn highlight_with_injections<F>(
        &mut self,
        source: &[u8],
        mut resolve: F,
    ) -> Vec<HighlightSpan>
    where
        F: FnMut(&str) -> Option<Arc<Grammar>>,
    {
        // Parse / re-parse the parent buffer first.
        if self.tree.is_none() {
            self.parse_initial(source);
        } else if !self.parse_incremental(source) {
            return Vec::new();
        }

        let parent_spans = self.highlight_range(source, 0..source.len());

        let Some(inj_query) = self.compiled.injection_query.as_ref() else {
            return parent_spans;
        };

        // Find the capture indices. `@injection.content` is required (the
        // injection has to know WHICH bytes to recurse into). `@injection.language`
        // is optional — many grammars (HTML's style/script, Markdown's html_block,
        // etc.) use a pattern-level `(#set! injection.language "foo")` directive
        // instead of a capture, in which case the language name is read from
        // `Query::property_settings` per match below.
        let lang_idx = inj_query
            .capture_names()
            .iter()
            .position(|n| *n == INJ_LANG_CAPTURE)
            .map(|i| i as u32);
        let Some(content_idx) = inj_query
            .capture_names()
            .iter()
            .position(|n| *n == INJ_CONTENT_CAPTURE)
        else {
            // No content capture at all — nothing to inject.
            return parent_spans;
        };
        let content_idx = content_idx as u32;

        let Some(tree) = self.tree.as_ref() else {
            return parent_spans;
        };

        // Walk injection query matches, collecting (language_name, byte_range) pairs.
        let mut injections: Vec<(String, Range<usize>)> = Vec::new();
        {
            let mut cursor = QueryCursor::new();
            let mut matches = cursor.matches(inj_query, tree.root_node(), source);

            while let Some(m) = matches.next() {
                // Each match may have @injection.content + optional
                // @injection.language captures, in any order. Alternatively
                // (and commonly), the pattern uses a
                // `(#set! injection.language "foo")` directive — picked up
                // by the property_settings fallback below.
                let mut lang_name: Option<String> = None;
                let mut content_range: Option<Range<usize>> = None;

                for cap in m.captures() {
                    if Some(cap.index) == lang_idx {
                        let s = cap.node.start_byte();
                        let e = cap.node.end_byte();
                        if s < e
                            && e <= source.len()
                            && let Ok(t) = std::str::from_utf8(&source[s..e])
                        {
                            lang_name = Some(t.trim().to_string());
                        }
                    } else if cap.index == content_idx {
                        let s = cap.node.start_byte();
                        let e = cap.node.end_byte();
                        if s < e && e <= source.len() {
                            content_range = Some(s..e);
                        }
                    }
                }

                // Fallback: pattern-level `(#set! injection.language "foo")`
                // directive. Tree-sitter exposes these via property_settings().
                if lang_name.is_none() {
                    for prop in inj_query.property_settings(m.pattern_index) {
                        if prop.key.as_ref() == INJ_LANG_CAPTURE
                            && let Some(v) = prop.value.as_deref()
                        {
                            lang_name = Some(v.trim().to_string());
                            break;
                        }
                    }
                }

                if let (Some(name), Some(range)) = (lang_name, content_range) {
                    push_injection(&mut injections, name, range);
                }
            }
        }

        if injections.is_empty() {
            return parent_spans;
        }

        // Per-lang highlighter cache + per-content-hash span cache (one HTML
        // doc with many `<style>` blocks shares the css Highlighter but each
        // block has its own spans entry — no re-parse on scroll).
        let cache_langs: HashSet<String> =
            injections.iter().map(|(lang, _)| lang.clone()).collect();
        let mut cache_hashes: HashSet<u64> = HashSet::with_capacity(injections.len());

        let mut child_spans: Vec<HighlightSpan> = Vec::new();
        let mut injected_ranges: Vec<Range<usize>> = Vec::new();

        for (lang_name, content_range) in &injections {
            let slice = &source[content_range.clone()];
            let content_hash = hash_bytes(slice);
            let offset = content_range.start;
            cache_hashes.insert(content_hash);

            // Span cache hit — skip parse + highlight entirely.
            if let Some(cached) = self.child_cache.get_spans(lang_name, content_hash) {
                for span in cached {
                    child_spans.push(HighlightSpan {
                        byte_range: (span.byte_range.start + offset)
                            ..(span.byte_range.end + offset),
                        capture: span.capture.clone(),
                        metadata: span.metadata.clone(),
                    });
                }
                injected_ranges.push(content_range.clone());
                continue;
            }

            let spans = if let Some(cached) = self.child_cache.get_highlighter(lang_name) {
                cached.highlighter.parse_initial(slice);
                cached.source_hash = content_hash;
                cached.highlighter.highlight_range(slice, 0..slice.len())
            } else {
                let Some(child_grammar) = resolve(lang_name) else {
                    continue;
                };
                let Ok(mut new_hl) = Self::new(child_grammar) else {
                    continue;
                };
                new_hl.parse_initial(slice);
                let spans = new_hl.highlight_range(slice, 0..slice.len());
                self.child_cache
                    .insert_highlighter(lang_name.clone(), new_hl, content_hash);
                spans
            };

            for span in &spans {
                child_spans.push(HighlightSpan {
                    byte_range: (span.byte_range.start + offset)..(span.byte_range.end + offset),
                    capture: span.capture.clone(),
                    metadata: span.metadata.clone(),
                });
            }
            self.child_cache
                .insert_spans(lang_name, content_hash, spans);
            injected_ranges.push(content_range.clone());
        }

        self.child_cache.evict_stale(&cache_langs, &cache_hashes);

        // Merge: keep parent spans that do NOT fall entirely within an injected range.
        // Spans that partially overlap are kept (rare edge case — see doc comment).
        let mut merged: Vec<HighlightSpan> = parent_spans
            .into_iter()
            .filter(|span| {
                !injected_ranges
                    .iter()
                    .any(|ir| span.byte_range.start >= ir.start && span.byte_range.end <= ir.end)
            })
            .collect();

        merged.extend(child_spans);
        sort_by_start_then_depth(&mut merged);
        merged
    }

    /// Run the highlights query and injection-query walk scoped to
    /// `byte_range`, without re-parsing. The caller is responsible for
    /// driving `parse_incremental` before calling this method; the
    /// retained tree must already reflect `source`.
    ///
    /// ## Algorithm
    ///
    /// 1. Get parent spans via [`Highlighter::highlight_range`] over `byte_range`.
    /// 2. Walk the injection query with its `QueryCursor` byte range set to
    ///    `byte_range`, so injections outside the viewport trigger no work.
    /// 3. For each injection match whose content range intersects the viewport,
    ///    slice `&source[content_range]`, parse with the child grammar's parser,
    ///    run that grammar's highlights query over the slice, translate spans
    ///    `+content_range.start`, then clip translated child spans to
    ///    `byte_range` (dropping empty spans after clip).
    /// 4. Merge: parent spans entirely within an injected range are dropped;
    ///    child spans replace them. Same v1 semantics as
    ///    [`Highlighter::highlight_with_injections`].
    ///
    /// When `injections.scm` is absent or produces no matches inside the
    /// viewport, this behaves identically to
    /// [`Highlighter::highlight_range`].
    pub fn highlight_range_with_injections<F>(
        &mut self,
        source: &[u8],
        byte_range: Range<usize>,
        mut resolve: F,
    ) -> Vec<HighlightSpan>
    where
        F: FnMut(&str) -> Option<Arc<Grammar>>,
    {
        let t_parent = std::time::Instant::now();
        let parent_spans = self.highlight_range(source, byte_range.clone());
        let parent_us = t_parent.elapsed().as_micros();
        let parent_count = parent_spans.len();
        let t_inj = std::time::Instant::now();

        let Some(inj_query) = self.compiled.injection_query.as_ref() else {
            return parent_spans;
        };

        // `@injection.content` required; `@injection.language` optional
        // (often supplied by `(#set! injection.language "foo")` directive).
        // See the matching block in `highlight_with_injections` for full
        // resolution policy notes.
        let lang_idx = inj_query
            .capture_names()
            .iter()
            .position(|n| *n == INJ_LANG_CAPTURE)
            .map(|i| i as u32);
        let Some(content_idx) = inj_query
            .capture_names()
            .iter()
            .position(|n| *n == INJ_CONTENT_CAPTURE)
        else {
            return parent_spans;
        };
        let content_idx = content_idx as u32;

        let Some(tree) = self.tree.as_ref() else {
            return parent_spans;
        };

        // Walk injection matches restricted to the viewport byte range.
        let mut injections: Vec<(String, Range<usize>)> = Vec::new();
        {
            let mut cursor = QueryCursor::new();
            cursor.set_byte_range(byte_range.clone());
            let mut matches = cursor.matches(inj_query, tree.root_node(), source);

            while let Some(m) = matches.next() {
                // Mirrors the full-buffer walker; see comments there for the
                // injection.language resolution policy (capture form first,
                // then `(#set! injection.language "foo")` pattern directive).
                let mut lang_name: Option<String> = None;
                let mut content_range: Option<Range<usize>> = None;

                for cap in m.captures() {
                    if Some(cap.index) == lang_idx {
                        let s = cap.node.start_byte();
                        let e = cap.node.end_byte();
                        if s < e
                            && e <= source.len()
                            && let Ok(t) = std::str::from_utf8(&source[s..e])
                        {
                            lang_name = Some(t.trim().to_string());
                        }
                    } else if cap.index == content_idx {
                        let s = cap.node.start_byte();
                        let e = cap.node.end_byte();
                        if s < e && e <= source.len() {
                            content_range = Some(s..e);
                        }
                    }
                }

                if lang_name.is_none() {
                    for prop in inj_query.property_settings(m.pattern_index) {
                        if prop.key.as_ref() == INJ_LANG_CAPTURE
                            && let Some(v) = prop.value.as_deref()
                        {
                            lang_name = Some(v.trim().to_string());
                            break;
                        }
                    }
                }

                if let (Some(name), Some(range)) = (lang_name, content_range) {
                    // Only include injections that intersect the viewport.
                    if range.start >= byte_range.end || range.end <= byte_range.start {
                        continue;
                    }
                    push_injection(&mut injections, name, range);
                }
            }
        }

        if injections.is_empty() {
            return parent_spans;
        }

        // Per-lang highlighter cache + per-content-hash span cache.
        let cache_langs: HashSet<String> =
            injections.iter().map(|(lang, _)| lang.clone()).collect();
        let mut cache_hashes: HashSet<u64> = HashSet::with_capacity(injections.len());

        let mut child_spans: Vec<HighlightSpan> = Vec::new();
        let mut injected_ranges: Vec<Range<usize>> = Vec::new();

        for (lang_name, content_range) in &injections {
            let slice = &source[content_range.clone()];
            let content_hash = hash_bytes(slice);
            let offset = content_range.start;
            cache_hashes.insert(content_hash);

            let cached_spans_opt: Option<Vec<HighlightSpan>> = self
                .child_cache
                .get_spans(lang_name, content_hash)
                .map(<[HighlightSpan]>::to_vec);
            let spans = if let Some(s) = cached_spans_opt {
                s
            } else if let Some(cached) = self.child_cache.get_highlighter(lang_name) {
                cached.highlighter.parse_initial(slice);
                cached.source_hash = content_hash;
                let s = cached.highlighter.highlight_range(slice, 0..slice.len());
                self.child_cache
                    .insert_spans(lang_name, content_hash, s.clone());
                s
            } else {
                let Some(child_grammar) = resolve(lang_name) else {
                    continue;
                };
                let Ok(mut new_hl) = Self::new(child_grammar) else {
                    continue;
                };
                new_hl.parse_initial(slice);
                let s = new_hl.highlight_range(slice, 0..slice.len());
                self.child_cache
                    .insert_highlighter(lang_name.clone(), new_hl, content_hash);
                self.child_cache
                    .insert_spans(lang_name, content_hash, s.clone());
                s
            };

            for span in spans {
                let abs_start = span.byte_range.start + offset;
                let abs_end = span.byte_range.end + offset;
                // Clip to viewport.
                let clipped_start = abs_start.max(byte_range.start);
                let clipped_end = abs_end.min(byte_range.end);
                if clipped_start >= clipped_end {
                    continue;
                }
                child_spans.push(HighlightSpan {
                    byte_range: clipped_start..clipped_end,
                    capture: span.capture,
                    metadata: span.metadata,
                });
            }
            injected_ranges.push(content_range.clone());
        }

        self.child_cache.evict_stale(&cache_langs, &cache_hashes);

        // Merge: keep parent spans not entirely inside an injected range.
        let mut merged: Vec<HighlightSpan> = parent_spans
            .into_iter()
            .filter(|span| {
                !injected_ranges
                    .iter()
                    .any(|ir| span.byte_range.start >= ir.start && span.byte_range.end <= ir.end)
            })
            .collect();

        let child_count = child_spans.len();
        merged.extend(child_spans);
        sort_by_start_then_depth(&mut merged);
        let inj_us = t_inj.elapsed().as_micros();
        tracing::debug!(
            target: "hjkl::profile",
            parent_us,
            inj_us,
            parent_count,
            inj_count = injections.len(),
            child_count,
            "highlight_range_with_injections"
        );
        merged
    }

    /// Like [`Highlighter::highlight_range_with_injections`] but reads source
    /// text from a `ropey::Rope`. No full-document `String` is allocated for
    /// the parent language; injected language slices are materialised
    /// per-injection (typically ≪ 100 KB each).
    ///
    /// The caller must drive `parse_initial_rope` / `parse_incremental_rope`
    /// before calling this method.
    pub fn highlight_range_with_injections_rope<F>(
        &mut self,
        rope: &ropey::Rope,
        byte_range: Range<usize>,
        mut resolve: F,
    ) -> Vec<HighlightSpan>
    where
        F: FnMut(&str) -> Option<Arc<Grammar>>,
    {
        let t_parent = std::time::Instant::now();
        let parent_spans = self.highlight_range_rope(rope, byte_range.clone());
        let parent_us = t_parent.elapsed().as_micros();
        let parent_count = parent_spans.len();
        let t_inj = std::time::Instant::now();

        let Some(inj_query) = self.compiled.injection_query.as_ref() else {
            return parent_spans;
        };

        let lang_idx = inj_query
            .capture_names()
            .iter()
            .position(|n| *n == INJ_LANG_CAPTURE)
            .map(|i| i as u32);
        let Some(content_idx) = inj_query
            .capture_names()
            .iter()
            .position(|n| *n == INJ_CONTENT_CAPTURE)
        else {
            return parent_spans;
        };
        let content_idx = content_idx as u32;

        let Some(tree) = self.tree.as_ref() else {
            return parent_spans;
        };

        let source_len = rope.len_bytes();

        // Walk injection matches restricted to the viewport byte range.
        // Tree-sitter needs source text to evaluate injection predicates;
        // materialise the full rope as bytes only when injections exist and
        // only once per call. For most files (no injections in viewport) we
        // return parent_spans early without allocating.
        let mut injections: Vec<(String, Range<usize>)> = Vec::new();
        {
            let mut cursor = QueryCursor::new();
            cursor.set_byte_range(byte_range.clone());
            let total_bytes = source_len;
            let mut matches =
                cursor.matches(inj_query, tree.root_node(), |node: tree_sitter::Node| {
                    let s = node.start_byte();
                    let e = node.end_byte().min(total_bytes);
                    if s >= e {
                        rope_node_chunks(rope, 0, 0)
                    } else {
                        rope_node_chunks(rope, s, e)
                    }
                });

            while let Some(m) = matches.next() {
                let mut lang_name: Option<String> = None;
                let mut content_range: Option<Range<usize>> = None;

                for cap in m.captures() {
                    if Some(cap.index) == lang_idx {
                        let s = cap.node.start_byte();
                        let e = cap.node.end_byte();
                        if s < e && e <= source_len {
                            // Language name is always short (≤ 64 bytes per spec).
                            // Snap in case a stale tree split a multi-byte char.
                            let name = rope
                                .byte_slice(crate::rope_slice::safe_char_range(rope, s, e))
                                .to_string();
                            let name = name.trim().to_string();
                            lang_name = Some(name);
                        }
                    } else if cap.index == content_idx {
                        let s = cap.node.start_byte();
                        let e = cap.node.end_byte();
                        if s < e && e <= source_len {
                            // Snap to char boundaries so the later `byte_slice`
                            // of this range can't split a multi-byte char.
                            content_range = Some(crate::rope_slice::safe_char_range(rope, s, e));
                        }
                    }
                }

                if lang_name.is_none() {
                    for prop in inj_query.property_settings(m.pattern_index) {
                        if prop.key.as_ref() == INJ_LANG_CAPTURE
                            && let Some(v) = prop.value.as_deref()
                        {
                            lang_name = Some(v.trim().to_string());
                            break;
                        }
                    }
                }

                if let (Some(name), Some(range)) = (lang_name, content_range) {
                    if range.start >= byte_range.end || range.end <= byte_range.start {
                        continue;
                    }
                    push_injection(&mut injections, name, range);
                }
            }
        }

        if injections.is_empty() {
            return parent_spans;
        }

        let cache_langs: HashSet<String> =
            injections.iter().map(|(lang, _)| lang.clone()).collect();
        let mut cache_hashes: HashSet<u64> = HashSet::with_capacity(injections.len());

        let mut child_spans: Vec<HighlightSpan> = Vec::new();
        let mut injected_ranges: Vec<Range<usize>> = Vec::new();

        for (lang_name, content_range) in &injections {
            // Materialise the injection slice. Injections are small (≤ one
            // function body), so per-injection Vec<u8> is cheap.
            let slice: Vec<u8> = rope
                .byte_slice(content_range.clone())
                .chunks()
                .flat_map(|c| c.as_bytes().iter().copied())
                .collect();
            let content_hash = hash_bytes(&slice);
            let offset = content_range.start;
            cache_hashes.insert(content_hash);

            let cached_spans_opt: Option<Vec<HighlightSpan>> = self
                .child_cache
                .get_spans(lang_name, content_hash)
                .map(<[HighlightSpan]>::to_vec);
            let spans = if let Some(s) = cached_spans_opt {
                s
            } else if let Some(cached) = self.child_cache.get_highlighter(lang_name) {
                cached.highlighter.parse_initial(&slice);
                cached.source_hash = content_hash;
                let s = cached.highlighter.highlight_range(&slice, 0..slice.len());
                self.child_cache
                    .insert_spans(lang_name, content_hash, s.clone());
                s
            } else {
                let Some(child_grammar) = resolve(lang_name) else {
                    continue;
                };
                let Ok(mut new_hl) = Self::new(child_grammar) else {
                    continue;
                };
                new_hl.parse_initial(&slice);
                let s = new_hl.highlight_range(&slice, 0..slice.len());
                self.child_cache
                    .insert_highlighter(lang_name.clone(), new_hl, content_hash);
                self.child_cache
                    .insert_spans(lang_name, content_hash, s.clone());
                s
            };

            for span in spans {
                let abs_start = span.byte_range.start + offset;
                let abs_end = span.byte_range.end + offset;
                let clipped_start = abs_start.max(byte_range.start);
                let clipped_end = abs_end.min(byte_range.end);
                if clipped_start >= clipped_end {
                    continue;
                }
                child_spans.push(HighlightSpan {
                    byte_range: clipped_start..clipped_end,
                    capture: span.capture,
                    metadata: span.metadata,
                });
            }
            injected_ranges.push(content_range.clone());
        }

        self.child_cache.evict_stale(&cache_langs, &cache_hashes);

        let mut merged: Vec<HighlightSpan> = parent_spans
            .into_iter()
            .filter(|span| {
                !injected_ranges
                    .iter()
                    .any(|ir| span.byte_range.start >= ir.start && span.byte_range.end <= ir.end)
            })
            .collect();

        let child_count = child_spans.len();
        merged.extend(child_spans);
        sort_by_start_then_depth(&mut merged);
        let inj_us = t_inj.elapsed().as_micros();
        tracing::debug!(
            target: "hjkl::profile",
            parent_us,
            inj_us,
            parent_count,
            inj_count = injections.len(),
            child_count,
            "highlight_range_with_injections_rope"
        );
        merged
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{
        c_grammar_loader,
        span,
    };
    use super::*;

    // ── ChildCache: injection span cache must be keyed by (lang, hash) ────────

    /// Regression: `ChildCache::spans_by_hash` used to be keyed by content
    /// hash alone. A markdown file with two identical-content fenced code
    /// blocks — one ```js, one ```python — hashes to the SAME `content_hash`
    /// for both blocks even though the languages differ. Keying by hash alone
    /// means the second block's lookup silently reuses the FIRST block's
    /// (wrong-language) spans instead of resolving its own. Keying by
    /// `(language, content_hash)` keeps them distinct even when the
    /// underlying text collides.
    #[test]
    fn child_cache_spans_keyed_by_lang_and_hash_not_hash_alone() {
        let mut cache = ChildCache::default();
        let content_hash = hash_bytes(b"x = 1");

        let js_spans = vec![span(0, 1, "variable.js")];
        let py_spans = vec![span(0, 1, "variable.python")];

        cache.insert_spans("javascript", content_hash, js_spans.clone());
        cache.insert_spans("python", content_hash, py_spans.clone());

        assert_eq!(
            cache.get_spans("javascript", content_hash),
            Some(js_spans.as_slice()),
            "javascript entry must survive the python insert with the same content hash"
        );
        assert_eq!(
            cache.get_spans("python", content_hash),
            Some(py_spans.as_slice()),
            "python entry must be its own cache slot, not reuse javascript's spans"
        );
    }

    /// Smoke: `highlight_range_with_injections_rope` produces identical spans
    /// to the bytes variant on a small C snippet (no injections in C).
    #[test]
    #[ignore = "network + compiler"]
    fn highlight_range_with_injections_rope_matches_bytes_variant() {
        let (g, _tmp) = c_grammar_loader();
        let source = b"int x = 42; /* TODO: fix */";
        let rope = ropey::Rope::from_str(std::str::from_utf8(source).unwrap());

        let mut h_bytes = Highlighter::new(g.clone()).unwrap();
        h_bytes.parse_initial(source);
        let spans_bytes =
            h_bytes.highlight_range_with_injections(source, 0..source.len(), |_| None);

        let mut h_rope = Highlighter::new(g).unwrap();
        h_rope.parse_initial_rope(&rope);
        let spans_rope =
            h_rope.highlight_range_with_injections_rope(&rope, 0..rope.len_bytes(), |_| None);

        assert_eq!(
            spans_bytes, spans_rope,
            "rope injection variant must produce identical spans to bytes variant"
        );
    }
}
