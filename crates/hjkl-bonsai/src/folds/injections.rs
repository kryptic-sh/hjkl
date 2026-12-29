//! Injected-language fold extraction and content-keyed caches.

use std::collections::{
    BTreeMap,
    HashMap,
};
use std::hash::{
    DefaultHasher,
    Hasher,
};
use std::ops::Range;
use std::sync::Arc;

use tree_sitter::{
    Query,
    QueryCursor,
    StreamingIterator as _,
};

use super::{
    builtin_folds,
    collect_folds_into,
};
use crate::highlighter::{
    INJ_CONTENT_CAPTURE,
    INJ_LANG_CAPTURE,
};
use crate::runtime::Grammar;

/// Full-document text materialisation for the fold query pass, reused across
/// reparses whose content is unchanged.
///
/// `QueryCursor::matches` needs a `TextProvider` over contiguous bytes, and a
/// rope cannot provide one directly, so the fold pass materialises the whole
/// document as one `String`. The materialisation is cached keyed by a content
/// hash: the fold pass runs per reparse, but the text only changes when the
/// buffer changes, so a reparse that did not edit the text (a viewport-only
/// re-render, or an edit elsewhere that the reparse left byte-identical)
/// skips the rebuild entirely. Keying on content rather than rope identity
/// also means two ropes with identical text share the materialisation.
#[derive(Default)]
struct TextCache {
    /// Content hash of the text currently in `text`.
    hash: Option<u64>,
    /// Last materialised full-document text.
    text: String,
}

impl TextCache {
    /// The rope's text as contiguous bytes, materialising only when the
    /// content changed since the last call.
    fn materialise(&mut self, rope: &ropey::Rope) -> &[u8] {
        let hash = hash_rope(rope);
        if self.hash != Some(hash) {
            self.text = rope.to_string();
            self.hash = Some(hash);
            text_materialization_counter::increment();
        }
        self.text.as_bytes()
    }
}

/// Content hash of the rope's bytes — chunk-boundary independent, so two
/// ropes with identical text hash alike regardless of their internal chunk
/// layout. FNV-style is unnecessary; `DefaultHasher` (as in
/// [`crate::highlighter::hash_bytes`]) is plenty for a cache key.
fn hash_rope(rope: &ropey::Rope) -> u64 {
    let mut h = DefaultHasher::new();
    for chunk in rope.chunks() {
        h.write(chunk.as_bytes());
    }
    h.finish()
}

/// Thread-local count of full-document text materialisations in the fold
/// pass (i.e. memo misses). Test instrumentation, like
/// [`injected_parse_counter`]: it is the only way to tell a cached-text reuse
/// from a recompute, since both produce identical fold ranges. Compiled in
/// all modes, hidden from the docs.
#[doc(hidden)]
pub mod text_materialization_counter {
    use std::cell::Cell;

    thread_local! {
        static COUNT: Cell<u64> = const { Cell::new(0) };
    }

    pub(super) fn increment() {
        COUNT.with(|c| c.set(c.get() + 1));
    }

    /// Read the current counter value.
    pub fn get() -> u64 {
        COUNT.with(Cell::get)
    }

    /// Reset the counter to zero.
    pub fn reset() {
        COUNT.with(|c| c.set(0));
    }
}

/// Per-buffer memo of the folds an injected region produced, keyed by
/// `(language, content hash)` and holding **region-relative** rows.
///
/// Fold extraction runs once per reparse, i.e. once per edit. Without this,
/// every edit re-parses every injected region in the document — for a Rust
/// file, whose `injections.scm` injects Rust into each multi-line macro body,
/// that measured as a doubling of the whole fold pass (37.5 ms → 77.0 ms on
/// `hjkl-engine/src/editor.rs`) for two extra folds. Keying on the content
/// hash means an edit only re-parses the ONE region it touched; keying on the
/// content rather than the byte range means text that merely moved (rows
/// inserted above it) still hits.
///
/// After each extraction the map is pruned to the keys that extraction
/// actually used, so it cannot outgrow the document's live injection set.
///
/// The cache also holds the full-document text materialisation ([`TextCache`])
/// so the fold pass does not rebuild the document `String` on every reparse.
#[derive(Default)]
pub struct InjectedFoldCache {
    entries: HashMap<(String, u64), Vec<(usize, usize)>>,
    /// Full-document text materialisation, reused while the content is
    /// unchanged.
    text: TextCache,
}

impl InjectedFoldCache {
    /// Number of memoised regions. Test/instrumentation hook.
    #[doc(hidden)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// True when nothing is memoised.
    #[doc(hidden)]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Thread-local count of injected regions actually PARSED (i.e. memo misses).
///
/// Test instrumentation, like [`crate::parse_counter`]: it is the only way to
/// tell a memo hit from a silent recompute, since both produce identical fold
/// ranges. Compiled in all modes, hidden from the docs.
#[doc(hidden)]
pub mod injected_parse_counter {
    use std::cell::Cell;

    thread_local! {
        static COUNT: Cell<u64> = const { Cell::new(0) };
    }

    pub(super) fn increment() {
        COUNT.with(|c| c.set(c.get() + 1));
    }

    /// Read the current counter value.
    pub fn get() -> u64 {
        COUNT.with(Cell::get)
    }

    /// Reset the counter to zero.
    pub fn reset() {
        COUNT.with(|c| c.set(0));
    }
}

/// [`extract_fold_ranges_rope`](super::extract_fold_ranges_rope) plus folds from every injected region.
///
/// For each region `injection_query` reports (a ` ```rust ` block in markdown,
/// a `run: |` shell script in a workflow YAML), the region's own grammar is
/// resolved through `resolve`, the region text is parsed with it, THAT
/// language's fold query runs over the region, and the resulting rows are
/// shifted into the host document's coordinates before being merged with the
/// host's own folds.
///
/// Degradation is per-region and silent, matching "no folds for this
/// language": a region whose language has no bundled fold query is skipped
/// **before** `resolve` is called (so an uninstalled grammar is never fetched
/// just to find out we could not have folded it), and a region whose grammar
/// `resolve` cannot produce is skipped too. Neither aborts the host's folds.
///
/// Merging is the same `by_start` map the host path uses, so a host fold and
/// an injected fold that share a start row collapse to the widest of the two.
/// That is deliberate and matches what the consumer can represent:
/// `View::set_auto_folds` keys folds by start row as well, so a second fold on
/// the same row would be dropped downstream regardless
/// (`docs/neovim-parity.md`).
///
/// Only ONE level of injection is descended — an injection inside an injected
/// region (bash inside YAML inside a markdown fence) is not folded.
///
/// **Cost**, once per reparse and never per frame: one extra query pass over
/// the host tree to find the regions, plus — for each region that is not
/// already in `cache` — one parse of that region's bytes. See
/// [`InjectedFoldCache`] for the measured numbers. The full-document text the
/// query reads is materialised once per CONTENT change, not once per reparse
/// ([`TextCache`]).
pub fn extract_fold_ranges_rope_with_injections<F>(
    tree: &tree_sitter::Tree,
    grammar: &Grammar,
    rope: &ropey::Rope,
    injection_query: Option<&Query>,
    cache: &mut InjectedFoldCache,
    mut resolve: F,
) -> Vec<(usize, usize)>
where
    F: FnMut(&str) -> Option<Arc<Grammar>>,
{
    // `QueryCursor::matches` needs a `TextProvider`; for a rope that means one
    // contiguous materialisation. Reused across reparses whose content is
    // unchanged (`TextCache`), so the full-document `String` is not rebuilt
    // per edit. The same buffer is reused for the injection query and every
    // region slice below.
    let InjectedFoldCache { entries, text } = cache;
    let source = text.materialise(rope);

    let mut by_start: BTreeMap<usize, usize> = BTreeMap::new();
    collect_folds_into(&mut by_start, tree, grammar, source, 0);

    let Some(inj_query) = injection_query else {
        return by_start.into_iter().collect();
    };

    // One parser + grammar handle per injected language, reused across that
    // language's regions. The `Arc<Grammar>` must be kept alive alongside the
    // parser: it owns the dlopen'd shared library the parser's `Language`
    // points into.
    let mut parsers: HashMap<String, (Arc<Grammar>, tree_sitter::Parser)> = HashMap::new();

    // Keys this extraction actually used — everything else is evicted below.
    let mut live: std::collections::HashSet<(String, u64)> = std::collections::HashSet::new();

    for (lang, range) in injection_regions(tree, inj_query, source) {
        // Two cheap gates before anything expensive runs.
        //
        // A single-row region cannot produce a fold at all — `collect_folds_into`
        // drops every capture whose `end_row <= start_row`. Skipping those here
        // is not an optimisation of a rare case: Rust injects itself into every
        // `macro_invocation`'s token tree, so a normal Rust file has hundreds of
        // one-line `println!(…)` / `vec![…]` regions, and parsing each one cost
        // more than the whole host extraction (measured: 37.5 ms → 77.0 ms on
        // `hjkl-engine/src/editor.rs`, for two extra folds).
        if rope.byte_to_line(range.start) == rope.byte_to_line(range.end.saturating_sub(1)) {
            continue;
        }
        // No bundled fold query for this language means the region can produce
        // nothing either, so do not pay `resolve` (which may clone + compile a
        // grammar) for it.
        if builtin_folds(&lang).is_none() {
            continue;
        }
        let sub = &source[range.clone()];
        let key = (lang, crate::highlighter::hash_bytes(sub));
        // Region-relative row 0 is this host row. THIS is what puts an
        // injected fold in the host document's coordinates — the cached rows
        // below are region-relative, so the same block of code memoised once
        // still lands correctly after rows are inserted above it.
        let row_offset = rope.byte_to_line(range.start);

        if !entries.contains_key(&key) {
            let entry = match parsers.get_mut(&key.0) {
                Some(e) => e,
                None => {
                    let Some(child) = resolve(&key.0) else {
                        continue;
                    };
                    let mut parser = tree_sitter::Parser::new();
                    if parser.set_language(child.language()).is_err() {
                        continue;
                    }
                    parsers.entry(key.0.clone()).or_insert((child, parser))
                }
            };
            let (child, parser) = (&entry.0, &mut entry.1);
            injected_parse_counter::increment();
            let Some(sub_tree) = parser.parse(sub, None) else {
                continue;
            };
            let mut region_folds: BTreeMap<usize, usize> = BTreeMap::new();
            collect_folds_into(&mut region_folds, &sub_tree, child, sub, 0);
            entries.insert(key.clone(), region_folds.into_iter().collect());
        }

        // Unwrap-free: just inserted above when it was missing.
        if let Some(region_folds) = entries.get(&key) {
            for &(s, e) in region_folds {
                let (s, e) = (s + row_offset, e + row_offset);
                by_start
                    .entry(s)
                    .and_modify(|prev| {
                        if e > *prev {
                            *prev = e;
                        }
                    })
                    .or_insert(e);
            }
            live.insert(key);
        }
    }

    // Bound the memo at this document's live injection set.
    entries.retain(|k, _| live.contains(k));

    by_start.into_iter().collect()
}

// ---------------------------------------------------------------------------
// Injected regions
// ---------------------------------------------------------------------------

/// Discover every injected region in `tree` as `(language, byte_range)`.
///
/// Mirrors the region discovery in
/// [`Highlighter::highlight_range_with_injections_rope`][hl], with two
/// differences: it runs over the WHOLE document (folds are not viewport
/// bounded), and it applies `(#offset! @injection.content …)`, which the
/// highlight path ignores. That directive is load-bearing here — a YAML
/// `run: |` block scalar's node starts ON the `|`, and nvim-treesitter's YAML
/// injections shift the content start one column right to drop it. Feeding
/// the `|` to the bash parser makes the whole script one ERROR node with no
/// folds inside it.
///
/// [hl]: crate::Highlighter::highlight_range_with_injections_rope
fn injection_regions(
    tree: &tree_sitter::Tree,
    inj_query: &Query,
    source: &[u8],
) -> Vec<(String, Range<usize>)> {
    let names = inj_query.capture_names();
    let lang_idx = names
        .iter()
        .position(|n| *n == INJ_LANG_CAPTURE)
        .map(|i| i as u32);
    let Some(content_idx) = names.iter().position(|n| *n == INJ_CONTENT_CAPTURE) else {
        return Vec::new();
    };
    let content_idx = content_idx as u32;

    let mut out: Vec<(String, Range<usize>)> = Vec::new();
    let mut cursor = QueryCursor::new();
    let mut matches = cursor.matches(inj_query, tree.root_node(), source);

    while let Some(m) = matches.next() {
        let mut lang_name: Option<String> = None;
        let mut content_range: Option<Range<usize>> = None;

        for cap in m.captures() {
            if Some(cap.index) == lang_idx {
                let (s, e) = (cap.node.start_byte(), cap.node.end_byte());
                if s < e && e <= source.len() {
                    lang_name = std::str::from_utf8(&source[s..e])
                        .ok()
                        .map(|s| s.trim().to_string());
                }
            } else if cap.index == content_idx {
                let (s, e) = (cap.node.start_byte(), cap.node.end_byte());
                if s < e && e <= source.len() {
                    content_range = Some(s..e);
                }
            }
        }

        // Pattern-level `(#set! injection.language "foo")`.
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

        let (Some(name), Some(range)) = (lang_name, content_range) else {
            continue;
        };
        if name.is_empty()
            || name.len() > 64
            || !name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            continue;
        }
        let range = apply_offset_directive(inj_query, m.pattern_index, content_idx, source, range);
        if range.start < range.end {
            out.push((name, range));
        }
    }
    out
}

/// Apply `(#offset! @injection.content srow scol erow ecol)` to `range`.
///
/// The four arguments are row/column DELTAS on the capture's start and end
/// positions, in tree-sitter's own units (columns are byte columns). Returns
/// `range` unchanged when the pattern carries no `#offset!` for this capture,
/// when the argument list is not the expected shape, or when applying it would
/// invert or escape the range.
fn apply_offset_directive(
    query: &Query,
    pattern_index: usize,
    capture_idx: u32,
    source: &[u8],
    range: Range<usize>,
) -> Range<usize> {
    use tree_sitter::QueryPredicateArg;

    for pred in query.general_predicates(pattern_index) {
        if &*pred.operator != "offset!" {
            continue;
        }
        let mut args = pred.args.iter();
        match args.next() {
            Some(QueryPredicateArg::Capture(c)) if *c == capture_idx => {}
            _ => continue,
        }
        let deltas: Vec<i64> = args
            .filter_map(|a| match a {
                QueryPredicateArg::String(s) => s.parse::<i64>().ok(),
                _ => None,
            })
            .collect();
        let [srow, scol, erow, ecol] = deltas[..] else {
            continue;
        };
        let start = shift_byte(source, range.start, srow, scol);
        let end = shift_byte(source, range.end, erow, ecol);
        if start < end {
            return start..end;
        }
        return range;
    }
    range
}

/// Move `byte` by `drow` lines and `dcol` byte-columns within `source`.
///
/// Rows move by scanning for newlines; the column delta is then applied to the
/// resulting offset. The result is clamped into `0..=source.len()` and nudged
/// forward to the next UTF-8 char boundary so the caller can slice with it.
fn shift_byte(source: &[u8], byte: usize, drow: i64, dcol: i64) -> usize {
    let mut pos = byte.min(source.len());
    // Row deltas: forward to the byte after the next newline, backward to the
    // byte after the previous one.
    for _ in 0..drow.unsigned_abs() {
        if drow > 0 {
            match source[pos..].iter().position(|&b| b == b'\n') {
                Some(off) => pos += off + 1,
                None => {
                    pos = source.len();
                    break;
                }
            }
        } else {
            // Step back over the newline that ends the previous row, then to
            // the start of that row.
            let before = &source[..pos.saturating_sub(1)];
            match before.iter().rposition(|&b| b == b'\n') {
                Some(off) => pos = off + 1,
                None => {
                    pos = 0;
                    break;
                }
            }
        }
    }
    pos = if dcol >= 0 {
        pos.saturating_add(dcol as usize).min(source.len())
    } else {
        pos.saturating_sub(dcol.unsigned_abs() as usize)
    };
    // Never land inside a multi-byte char.
    while pos < source.len() && (source[pos] & 0xC0) == 0x80 {
        pos += 1;
    }
    pos
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    // ── shift_byte (the `#offset!` primitive) ───────────────────────────

    #[test]
    fn shift_byte_applies_a_column_delta() {
        // "ab\ncd\n": +1 from the start of row 1 lands on `d`.
        let src = b"ab\ncd\n";
        assert_eq!(shift_byte(src, 3, 0, 1), 4);
        assert_eq!(shift_byte(src, 3, 0, -1), 2);
    }

    #[test]
    fn shift_byte_applies_a_row_delta() {
        let src = b"ab\ncd\nef\n";
        // From the start of row 0, +1 row is the start of row 1 (`c` at 3).
        assert_eq!(shift_byte(src, 0, 1, 0), 3);
        assert_eq!(shift_byte(src, 0, 2, 0), 6);
        // Back from row 2 to row 1, and combined with a column delta.
        assert_eq!(shift_byte(src, 6, -1, 0), 3);
        assert_eq!(shift_byte(src, 6, -1, 1), 4);
    }

    #[test]
    fn shift_byte_clamps_at_both_ends() {
        let src = b"ab\ncd\n";
        assert_eq!(shift_byte(src, 3, 9, 0), src.len(), "past EOF clamps");
        assert_eq!(shift_byte(src, 3, -9, 0), 0, "before BOF clamps");
        assert_eq!(shift_byte(src, 5, 0, 99), src.len());
        assert_eq!(shift_byte(src, 1, 0, -99), 0);
    }

    /// A column delta must never leave the offset inside a multi-byte char —
    /// the caller slices `source[range]` with it.
    #[test]
    fn shift_byte_never_lands_inside_a_multibyte_char() {
        let src = "aé\n".as_bytes(); // a=1 byte, é=2 bytes at 1..3
        assert_eq!(
            shift_byte(src, 1, 0, 1),
            3,
            "skips past é rather than into it"
        );
        assert!(std::str::from_utf8(&src[shift_byte(src, 1, 0, 1)..]).is_ok());
    }

    /// `injection_regions` must report the fenced block's content, and must
    /// apply `(#offset! @injection.content …)` when the pattern carries one.
    ///
    /// Nothing in the currently installed query set uses `#offset!` on
    /// `@injection.content` (javascript's is on a different capture), so
    /// without this test the offset branch would never run — and the day a
    /// grammar repo adds one (nvim-treesitter's YAML query offsets the `|` of
    /// a `run: |` block scalar out of the injected text) it would be feeding
    /// the child parser a leading delimiter with nothing to notice it.
    #[test]
    #[ignore = "network + compiler: clones tree-sitter-markdown then builds it"]
    fn injection_regions_apply_the_offset_directive() {
        use crate::runtime::{
            GrammarLoader,
            GrammarRegistry,
        };

        let registry = GrammarRegistry::embedded().expect("embedded registry");
        let loader = GrammarLoader::user_default(registry.meta()).expect("user loader");
        let spec = registry.by_name("markdown").expect("markdown in manifest");
        let grammar = crate::runtime::Grammar::load("markdown", spec, &loader, registry.meta())
            .expect("load markdown grammar");

        // Byte 8 is the `f` of `fn` — right after "```rust\n".
        let source = b"```rust\nfn f() {}\n```\n";
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(grammar.language()).unwrap();
        let tree = parser.parse(source, None).unwrap();

        let base = r#"(fenced_code_block (code_fence_content) @injection.content
                        (#set! injection.language "rust"))"#;
        let offset = r#"(fenced_code_block (code_fence_content) @injection.content
                        (#set! injection.language "rust")
                        (#offset! @injection.content 0 1 0 0))"#;
        let plain = Query::new(grammar.language(), base).expect("compile plain query");
        let regions = injection_regions(&tree, &plain, source);
        assert_eq!(regions.len(), 1, "one fenced block, got {regions:?}");
        assert_eq!(regions[0].0, "rust");
        assert_eq!(regions[0].1.start, 8, "content starts after the info line");

        let with_offset = Query::new(grammar.language(), offset).expect("compile offset query");
        let shifted = injection_regions(&tree, &with_offset, source);
        assert_eq!(shifted.len(), 1);
        assert_eq!(
            shifted[0].1.start,
            regions[0].1.start + 1,
            "a `0 1 0 0` offset must move the content start one column right"
        );
        assert_eq!(
            shifted[0].1.end, regions[0].1.end,
            "a zero end-delta must leave the end alone"
        );
    }

    // ── Full-document text cache (grammar-free — run in the normal lane) ─────

    /// The fold pass materialises the whole document as one `String` per
    /// reparse (`QueryCursor::matches` needs contiguous bytes; a rope can't
    /// provide them directly). That materialisation is cached keyed by
    /// content, so a second call with an unchanged rope must NOT rebuild it:
    /// the counter distinguishes a cached reuse from a recompute, and the
    /// bytes must be identical across the two calls.
    ///
    /// The full `extract_fold_ranges_rope_with_injections` entry point can't
    /// be driven here without a real grammar + tree (network + compiler —
    /// those tests are `#[ignore]`d), so this exercises the exact
    /// materialisation path that function uses, through the same
    /// `InjectedFoldCache`.
    #[test]
    fn fold_text_cache_materialises_once_for_unchanged_rope() {
        let rope = ropey::Rope::from_str("fn a() {\n    1\n}\nfn b() {\n    2\n}\n");
        let mut cache = InjectedFoldCache::default();

        text_materialization_counter::reset();
        let first = cache.text.materialise(&rope).to_vec();
        let second = cache.text.materialise(&rope).to_vec();

        assert_eq!(first, second, "unchanged rope must yield identical text");
        assert_eq!(
            text_materialization_counter::get(),
            1,
            "two calls with an unchanged rope must materialise the text exactly once"
        );
    }

    /// The cache must invalidate on content change: a mutated rope forces a
    /// fresh materialisation with the new bytes. Without this, a hash check
    /// that never fires (or a cache that never updates) would pass the
    /// unchanged-rope test above while serving stale text forever.
    #[test]
    fn fold_text_cache_invalidates_on_content_change() {
        let mut rope = ropey::Rope::from_str("fn a() {\n    1\n}\n");
        let mut cache = InjectedFoldCache::default();

        text_materialization_counter::reset();
        let first = cache.text.materialise(&rope).to_vec();

        rope.insert(0, "// leading comment\n");
        let second = cache.text.materialise(&rope).to_vec();

        assert_ne!(first, second, "changed rope must yield changed text");
        assert_eq!(
            text_materialization_counter::get(),
            2,
            "a content change must re-materialise"
        );
    }
}
