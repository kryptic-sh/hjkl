//! Language injection query execution and child highlighter caching.

use std::borrow::Cow;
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
use crate::predicate::Source;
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

/// Resolve the `(lang_idx, content_idx)` capture indices from `inj_query`.
///
/// `@injection.content` is required (the injection has to know WHICH bytes to
/// recurse into). `@injection.language` is optional — many grammars (HTML's
/// style/script, Markdown's html_block, etc.) use a pattern-level
/// `(#set! injection.language "foo")` directive instead of a capture, in which
/// case the language name is read from `Query::property_settings` per match.
fn injection_capture_indices(inj_query: &Query) -> Option<(Option<u32>, u32)> {
    let lang_idx = inj_query
        .capture_names()
        .iter()
        .position(|n| *n == INJ_LANG_CAPTURE)
        .map(|i| i as u32);
    let content_idx = inj_query
        .capture_names()
        .iter()
        .position(|n| *n == INJ_CONTENT_CAPTURE)? as u32;
    Some((lang_idx, content_idx))
}

/// Extract `(language_name, content_range)` from a single injection query
/// match, checking `@injection.language` capture first and falling back to a
/// pattern-level `(#set! injection.language "foo")` directive.
fn extract_injection_match(
    inj_query: &Query,
    m: &tree_sitter::QueryMatch<'_, '_>,
    lang_idx: Option<u32>,
    content_idx: u32,
    src: &Source<'_>,
) -> Option<(String, Range<usize>)> {
    let source_len = src.len_bytes();
    // Each match may have @injection.content + optional @injection.language
    // captures, in any order. Alternatively (and commonly), the pattern uses a
    // `(#set! injection.language "foo")` directive — picked up by the
    // property_settings fallback below.
    let mut lang_name: Option<String> = None;
    let mut content_range: Option<Range<usize>> = None;

    for cap in m.captures() {
        if Some(cap.index) == lang_idx {
            let s = cap.node.start_byte();
            let e = cap.node.end_byte();
            if s < e
                && e <= source_len
                && let Some(t) = src.text_slice(s, e)
            {
                // Language name is always short (≤ 64 bytes per spec); for
                // ropes `text_slice` snaps in case a stale tree split a
                // multi-byte char.
                lang_name = Some(t.trim().to_string());
            }
        } else if cap.index == content_idx {
            let s = cap.node.start_byte();
            let e = cap.node.end_byte();
            if s < e && e <= source_len {
                content_range = Some(match src {
                    Source::Bytes(_) => s..e,
                    // Snap to char boundaries so the later `byte_slice`
                    // of this range can't split a multi-byte char.
                    Source::Rope(rope) => crate::rope_slice::safe_char_range(rope, s, e),
                });
            }
        }
    }

    // Fallback: pattern-level `(#set! injection.language "foo")` directive.
    // Tree-sitter exposes these via property_settings().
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

    Some((lang_name?, content_range?))
}

/// Walk `matches`, collecting validated `(language_name, byte_range)` pairs
/// (optionally filtered to those intersecting `viewport`).
fn collect_injection_matches<T, I>(
    inj_query: &Query,
    mut matches: tree_sitter::QueryMatches<'_, '_, '_, T, I>,
    lang_idx: Option<u32>,
    content_idx: u32,
    src: &Source<'_>,
    viewport: Option<&Range<usize>>,
) -> Vec<(String, Range<usize>)>
where
    T: tree_sitter::TextProvider<I>,
    I: AsRef<[u8]>,
{
    let mut injections: Vec<(String, Range<usize>)> = Vec::new();
    while let Some(m) = matches.next() {
        let Some((name, range)) = extract_injection_match(inj_query, m, lang_idx, content_idx, src)
        else {
            continue;
        };
        if let Some(vp) = viewport
            && (range.start >= vp.end || range.end <= vp.start)
        {
            continue;
        }
        push_injection(&mut injections, name, range);
    }
    injections
}

/// Translate `spans` by `+offset`, optionally clipping to `clip_range`
/// (dropping empty clipped spans), and append to `out`.
fn push_child_spans(
    out: &mut Vec<HighlightSpan>,
    spans: &[HighlightSpan],
    offset: usize,
    clip_range: Option<&Range<usize>>,
) {
    for span in spans {
        let abs_start = span.byte_range.start + offset;
        let abs_end = span.byte_range.end + offset;
        let range = match clip_range {
            Some(clip) => {
                // Clip to viewport.
                let clipped_start = abs_start.max(clip.start);
                let clipped_end = abs_end.min(clip.end);
                if clipped_start >= clipped_end {
                    continue;
                }
                clipped_start..clipped_end
            }
            None => abs_start..abs_end,
        };
        out.push(HighlightSpan {
            byte_range: range,
            capture: span.capture.clone(),
            metadata: span.metadata.clone(),
        });
    }
}

/// Merge parent and child spans: keep parent spans that do NOT fall entirely
/// within an injected range, append child spans, and sort by `(start, depth
/// desc)`.
fn merge_injection_spans(
    parent_spans: Vec<HighlightSpan>,
    child_spans: Vec<HighlightSpan>,
    injected_ranges: &[Range<usize>],
) -> Vec<HighlightSpan> {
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
        let src = Source::Bytes(source);
        let injections = self.collect_injections(&src, None);
        if injections.is_empty() {
            return parent_spans;
        }

        let (child_spans, injected_ranges) =
            self.run_child_injections(&src, &injections, None, &mut resolve);
        merge_injection_spans(parent_spans, child_spans, &injected_ranges)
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

        let src = Source::Bytes(source);
        let injections = self.collect_injections(&src, Some(&byte_range));
        if injections.is_empty() {
            return parent_spans;
        }

        let (child_spans, injected_ranges) =
            self.run_child_injections(&src, &injections, Some(&byte_range), &mut resolve);
        let child_count = child_spans.len();
        let merged = merge_injection_spans(parent_spans, child_spans, &injected_ranges);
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

        let src = Source::Rope(rope);
        let injections = self.collect_injections(&src, Some(&byte_range));
        if injections.is_empty() {
            return parent_spans;
        }

        let (child_spans, injected_ranges) =
            self.run_child_injections(&src, &injections, Some(&byte_range), &mut resolve);
        let child_count = child_spans.len();
        let merged = merge_injection_spans(parent_spans, child_spans, &injected_ranges);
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

    /// Walk `injections.scm` over `src` (optionally scoped to `viewport`)
    /// and return validated `(language_name, byte_range)` pairs.
    fn collect_injections(
        &self,
        src: &Source<'_>,
        viewport: Option<&Range<usize>>,
    ) -> Vec<(String, Range<usize>)> {
        let Some(inj_query) = self.compiled.injection_query.as_ref() else {
            return Vec::new();
        };
        let Some((lang_idx, content_idx)) = injection_capture_indices(inj_query) else {
            // No content capture at all — nothing to inject.
            return Vec::new();
        };
        let Some(tree) = self.tree.as_ref() else {
            return Vec::new();
        };

        let mut cursor = QueryCursor::new();
        if let Some(vp) = viewport {
            cursor.set_byte_range(vp.clone());
        }

        match src {
            Source::Bytes(source) => {
                let matches = cursor.matches(inj_query, tree.root_node(), *source);
                collect_injection_matches(inj_query, matches, lang_idx, content_idx, src, viewport)
            }
            Source::Rope(rope) => {
                // Tree-sitter needs source text to evaluate injection
                // predicates; for files with no injections in viewport the
                // caller returns parent_spans without materialising full
                // slices.
                let total_bytes = rope.len_bytes();
                let matches =
                    cursor.matches(inj_query, tree.root_node(), |node: tree_sitter::Node| {
                        let s = node.start_byte();
                        let e = node.end_byte().min(total_bytes);
                        if s >= e {
                            rope_node_chunks(rope, 0, 0)
                        } else {
                            rope_node_chunks(rope, s, e)
                        }
                    });
                collect_injection_matches(inj_query, matches, lang_idx, content_idx, src, viewport)
            }
        }
    }

    /// Highlight each collected injection, updating `child_cache` and pruning
    /// stale entries afterwards. Returns `(child_spans, injected_ranges)`.
    fn run_child_injections<F>(
        &mut self,
        src: &Source<'_>,
        injections: &[(String, Range<usize>)],
        clip_range: Option<&Range<usize>>,
        resolve: &mut F,
    ) -> (Vec<HighlightSpan>, Vec<Range<usize>>)
    where
        F: FnMut(&str) -> Option<Arc<Grammar>>,
    {
        // Per-lang highlighter cache + per-content-hash span cache (one HTML
        // doc with many `<style>` blocks shares the css Highlighter but each
        // block has its own spans entry — no re-parse on scroll).
        let cache_langs: HashSet<String> =
            injections.iter().map(|(lang, _)| lang.clone()).collect();
        let mut cache_hashes: HashSet<u64> = HashSet::with_capacity(injections.len());

        let mut child_spans: Vec<HighlightSpan> = Vec::new();
        let mut injected_ranges: Vec<Range<usize>> = Vec::new();

        for (lang_name, content_range) in injections {
            let slice: Cow<'_, [u8]> = match src {
                Source::Bytes(source) => Cow::Borrowed(&source[content_range.clone()]),
                // Materialise the injection slice. Injections are small (≤ one
                // function body), so per-injection Vec<u8> is cheap.
                Source::Rope(rope) => Cow::Owned(
                    rope.byte_slice(content_range.clone())
                        .chunks()
                        .flat_map(|c| c.as_bytes().iter().copied())
                        .collect(),
                ),
            };
            let content_hash = hash_bytes(&slice);
            cache_hashes.insert(content_hash);

            if let Some(spans) =
                self.resolve_injection_spans(lang_name, &slice, content_hash, resolve)
            {
                push_child_spans(&mut child_spans, spans, content_range.start, clip_range);
                injected_ranges.push(content_range.clone());
            }
        }

        self.child_cache.evict_stale(&cache_langs, &cache_hashes);
        (child_spans, injected_ranges)
    }

    /// Return cached spans for `(lang_name, content_hash)` or compute, cache,
    /// and return them via a cached/newly-resolved child highlighter. Returns
    /// `None` if no grammar could be resolved or constructed.
    fn resolve_injection_spans<F>(
        &mut self,
        lang_name: &str,
        slice: &[u8],
        content_hash: u64,
        resolve: &mut F,
    ) -> Option<&[HighlightSpan]>
    where
        F: FnMut(&str) -> Option<Arc<Grammar>>,
    {
        if self
            .child_cache
            .get_spans(lang_name, content_hash)
            .is_none()
        {
            let spans = if let Some(cached) = self.child_cache.get_highlighter(lang_name) {
                cached.highlighter.parse_initial(slice);
                cached.source_hash = content_hash;
                cached.highlighter.highlight_range(slice, 0..slice.len())
            } else {
                let child_grammar = resolve(lang_name)?;
                let mut new_hl = Self::new(child_grammar).ok()?;
                new_hl.parse_initial(slice);
                let spans = new_hl.highlight_range(slice, 0..slice.len());
                self.child_cache
                    .insert_highlighter(lang_name.to_string(), new_hl, content_hash);
                spans
            };
            self.child_cache
                .insert_spans(lang_name, content_hash, spans);
        }
        self.child_cache.get_spans(lang_name, content_hash)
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
