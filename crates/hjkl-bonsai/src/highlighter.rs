//! Stateful syntax highlighter built on top of a runtime-loaded [`Grammar`].
//!
//! A [`Highlighter`] owns a `Parser` + compiled `Query` for one language and
//! keeps a reference to the [`Grammar`] alive (so the underlying `dlopen`-ed
//! shared library outlives any tree the parser produces).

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
use std::sync::{
    Arc,
    LazyLock,
    OnceLock,
    RwLock,
};
use std::time::Instant;

use anyhow::{
    Context,
    Result,
};
use tree_sitter::{
    ParseOptions,
    Parser,
    Query,
    QueryCursor,
    QueryPredicateArg,
    StreamingIterator as _,
};

use crate::predicate::{
    MatchContext,
    MatchMetadata,
    MetaValue,
    PredicateArg,
    PredicateRegistry,
    Source,
};
use crate::query_sanitize::{
    CaptureSetDirective,
    extract_capture_set_directives,
    sanitize_highlights,
};
use crate::runtime::Grammar;

/// Index for `@injection.language` capture.
pub(crate) const INJ_LANG_CAPTURE: &str = "injection.language";
/// Index for `@injection.content` capture.
pub(crate) const INJ_CONTENT_CAPTURE: &str = "injection.content";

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

/// A byte-range tagged with the tree-sitter capture name that applies to it,
/// plus any per-capture metadata written by directives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HighlightSpan {
    /// Byte range in the source buffer.
    pub byte_range: Range<usize>,
    /// The capture name from the highlights.scm query, e.g. `"keyword.control"`.
    ///
    /// Stored as `Arc<str>` so the per-span clone in the highlight hot loop is
    /// a refcount bump instead of a fresh heap allocation. The names are
    /// interned once at query-compile time (see [`CompiledArtifacts`]).
    pub capture: Arc<str>,
    /// Per-capture metadata written by directives such as `#set!`.
    ///
    /// `None` when no directives produced metadata for this capture (the common
    /// case) — boxed so the empty span is a null pointer (8 bytes) rather than
    /// an inline 48-byte `HashMap`. INVARIANT: an empty map is always stored as
    /// `None`, never `Some(Box::new(HashMap::new()))`, so that two logically
    /// equal spans compare equal under the derived `PartialEq`.
    pub metadata: Option<Box<HashMap<String, MetaValue>>>,
}

impl HighlightSpan {
    /// The capture name as a `&str` slice.
    pub fn capture(&self) -> &str {
        &self.capture
    }

    /// Read-only access to per-capture metadata; `None` when absent.
    pub fn metadata(&self) -> Option<&HashMap<String, MetaValue>> {
        self.metadata.as_deref()
    }
}

/// A parse error harvested from tree-sitter's ERROR / MISSING nodes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    /// Byte range of the error node (clamped to the first line).
    pub byte_range: Range<usize>,
    /// Human-readable description, e.g. `"unexpected \`foo\`"`.
    pub message: String,
}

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
const DEFAULT_PARSE_TIMEOUT_MICROS: u64 = 0;

// ---------------------------------------------------------------------------
// Child-highlighter cache
// ---------------------------------------------------------------------------

/// Sort highlight spans by `(byte_range.start asc, capture-depth desc)`.
///
/// Two captures that cover the same byte range (e.g. tree-sitter-markdown
/// emits both `@markup.link` and `@markup.link.url` on a (link_destination)
/// node) must be ordered with the more-specific one FIRST in `flat_spans`.
/// `hjkl-buffer`'s `resolve_span_style` walks spans first-equal-wins on
/// equal-length matches — so first-emitted ⇒ first-encountered ⇒ kept.
/// Putting the deeper capture first makes `@markup.link.url` win over
/// `@markup.link` instead of the source-order accident.
fn sort_by_start_then_depth(spans: &mut [HighlightSpan]) {
    spans.sort_by(|a, b| {
        a.byte_range.start.cmp(&b.byte_range.start).then_with(|| {
            // More-specific (more `.` segments) wins → comes first.
            let a_depth = a.capture.matches('.').count();
            let b_depth = b.capture.matches('.').count();
            b_depth.cmp(&a_depth)
        })
    });
}

/// FNV-1a-inspired fast hash of a byte slice.  Standard library's
/// `DefaultHasher` is good enough — all we need is collision resistance across
/// typical code-block content, not cryptographic security.
pub(crate) fn hash_bytes(b: &[u8]) -> u64 {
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
struct ChildCache {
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
    spans_by_hash: HashMap<String, HashMap<u64, Vec<HighlightSpan>>>,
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

// ---------------------------------------------------------------------------
// Parse counter (test instrumentation — compiled in all modes but hidden)
// ---------------------------------------------------------------------------

/// Thread-local counter incremented on every `parse_initial` call. Useful for
/// integration tests that assert the child-highlighter cache avoids redundant
/// parses. Not part of the public stable API.
#[doc(hidden)]
pub mod parse_counter {
    use std::cell::Cell;

    thread_local! {
        static COUNT: Cell<u64> = const { Cell::new(0) };
    }

    /// Increment the thread-local parse counter. Called from `parse_initial`.
    pub(super) fn increment() {
        COUNT.with(|c| c.set(c.get() + 1));
    }

    /// Read the current counter value.
    pub fn get() -> u64 {
        COUNT.with(|c| c.get())
    }

    /// Reset the counter to zero.
    pub fn reset() {
        COUNT.with(|c| c.set(0));
    }
}

/// Route tree-sitter's C-side `malloc/calloc/realloc/free` through mimalloc on
/// non-wasm targets.
///
/// `#[global_allocator]` only redirects Rust's `alloc::*`; tree-sitter's C core
/// keeps calling libc unless its allocator callbacks are replaced. Installing
/// mimalloc's shaves roughly 8% off a cold parse of a 100 KB source file
/// (measured on Linux/glibc, release, `Highlighter::parse_initial`).
///
/// # Safety
///
/// `ts_set_allocator` overwrites four process-global C function pointers, and
/// every tree-sitter object frees itself through whichever `free` was
/// installed when it was allocated. So:
///
/// - Call this **before any other tree-sitter API call in the process**,
///   including every `hjkl-bonsai` entry point. An object allocated by libc
///   `malloc` and later released through `mi_free` (or the reverse) corrupts
///   the heap — typically a SIGSEGV inside the allocator, far from the swap.
/// - Call it **before starting any thread that touches tree-sitter**: the
///   writes are plain, unsynchronized stores, so a concurrent tree-sitter call
///   in another thread is a data race.
///
/// The natural call site is the first statement of `main`. A second call is a
/// no-op (a `Once` guards the swap), so the contract only has to hold for the
/// first one.
///
/// This is deliberately *not* called from anywhere inside this crate: no
/// library entry point can know it is the first tree-sitter use in the
/// process, which is exactly what the contract requires.
#[cfg(not(target_family = "wasm"))]
pub unsafe fn install_mimalloc_allocator() {
    use std::ffi::c_void;
    use std::sync::Once;
    static INIT: Once = Once::new();

    unsafe extern "C" fn ts_mi_malloc(size: usize) -> *mut c_void {
        unsafe { libmimalloc_sys::mi_malloc(size) }
    }
    unsafe extern "C" fn ts_mi_calloc(nmemb: usize, size: usize) -> *mut c_void {
        // mimalloc exposes `mi_zalloc(size)` (single-arg, zeroed) but not the
        // two-arg `mi_calloc(nmemb, size)` symbol. Compute the product with
        // overflow check — C's `calloc` returns NULL on overflow.
        match nmemb.checked_mul(size) {
            Some(total) => unsafe { libmimalloc_sys::mi_zalloc(total) },
            None => std::ptr::null_mut(),
        }
    }
    unsafe extern "C" fn ts_mi_realloc(ptr: *mut c_void, size: usize) -> *mut c_void {
        unsafe { libmimalloc_sys::mi_realloc(ptr, size) }
    }
    unsafe extern "C" fn ts_mi_free(ptr: *mut c_void) {
        unsafe { libmimalloc_sys::mi_free(ptr) }
    }

    INIT.call_once(|| unsafe {
        tree_sitter::set_allocator(Some(tree_sitter::Allocator {
            malloc: ts_mi_malloc,
            calloc: ts_mi_calloc,
            realloc: ts_mi_realloc,
            free: ts_mi_free,
        }));
    });
}

/// Wasm targets keep tree-sitter's default allocator callbacks; this is a
/// no-op so callers need no `cfg` of their own.
///
/// # Safety
///
/// Nothing to uphold here — the non-wasm counterpart documents the contract.
#[cfg(target_family = "wasm")]
pub unsafe fn install_mimalloc_allocator() {}

/// Stateful syntax highlighter for a single language.
///
/// Owns a `Parser`, a compiled `Query`, and a reference-counted handle on the
/// [`Grammar`] so the underlying shared library cannot drop while a parse
/// tree is live.
/// Per-pattern fast-path flags computed once at highlighter construction.
/// Avoids per-match cost of asking the query whether the pattern has any
/// predicates/directives/property_settings/pre_extracted — the hot loop
/// in `highlight_range` can then skip allocation + iteration entirely
/// when a pattern has none of these (the common case for most
/// highlight-only patterns).
#[derive(Default, Clone, Copy)]
struct PatternInfo {
    has_predicate: bool,
    has_directive: bool,
    has_property_setting: bool,
    has_pre_extracted: bool,
}

impl PatternInfo {
    fn needs_cap_pairs(&self) -> bool {
        self.has_predicate || self.has_directive
    }
    fn needs_meta(&self) -> bool {
        self.has_directive || self.has_property_setting || self.has_pre_extracted
    }
}

// ---------------------------------------------------------------------------
// Compiled artifacts cache
// ---------------------------------------------------------------------------

/// Immutable per-grammar artifacts produced by query compilation. Shared
/// across all `Highlighter` instances that use the same grammar (identified
/// by a content hash of its name + `.so` identity + highlights.scm +
/// injections.scm).
///
/// `tree_sitter::Query` is `Send + Sync` (unsafe impls upstream), so
/// `Arc<CompiledArtifacts>` is safe to share across threads.
pub(crate) struct CompiledArtifacts {
    query: Query,
    injection_query: Option<Query>,
    capture_names: Vec<Arc<str>>,
    /// name → capture index, built once at compile time so directive
    /// application is O(1) instead of scanning `capture_names` per match.
    capture_index: HashMap<String, u32>,
    pattern_info: Vec<PatternInfo>,
    pre_extracted: Vec<CaptureSetDirective>,
}

// SAFETY: tree_sitter::Query has unsafe Send+Sync impls (see tree-sitter
// lib.rs:3902-3903). The remaining fields (Vec<Arc<str>>, HashMap<String, u32>,
// Vec<PatternInfo>, Vec<CaptureSetDirective>, Option<Query>) are all Send+Sync.
unsafe impl Send for CompiledArtifacts {}
unsafe impl Sync for CompiledArtifacts {}

/// Process-global cache: grammar content-hash → compiled artifacts Arc.
///
/// Grows with the number of distinct grammars seen; eviction is intentionally
/// omitted — N grammars is bounded by the installed grammar set (~50 typical).
static COMPILED_CACHE: LazyLock<RwLock<ahash::AHashMap<u64, Arc<CompiledArtifacts>>>> =
    LazyLock::new(|| RwLock::new(ahash::AHashMap::new()));

/// Derive a stable u64 key for `grammar`'s compiled artifacts.
///
/// Hashes: grammar name + `.so` identity + highlights_scm content +
/// injections_scm content (if present). A grammar reload with an edited .scm —
/// or a rebuilt `.so` (a grammar rev bump with unchanged query content) — gets
/// a fresh entry; tree-sitter matches patterns by numeric symbol id with no
/// language check, so a `Query` compiled against one `.so` must never be
/// served to a highlighter holding a different one.
fn artifact_cache_key(grammar: &Grammar) -> u64 {
    use ahash::AHasher;
    use std::hash::BuildHasher;
    let build = ahash::RandomState::with_seeds(1, 2, 3, 4);
    let mut h: AHasher = build.build_hasher();
    grammar.name().hash(&mut h);
    grammar.so_identity().hash(&mut h);
    grammar.highlights_scm().hash(&mut h);
    grammar.injections_scm().hash(&mut h);
    h.finish()
}

/// Build [`CompiledArtifacts`] for `grammar` by running the full query
/// compilation pipeline. Called at most once per distinct grammar per process
/// (subsequent calls get the cached Arc).
fn compile_artifacts(grammar: &Grammar) -> Result<CompiledArtifacts> {
    let (query, pre_extracted) =
        compile_query(grammar.language(), grammar.highlights_scm(), grammar.name())?;

    // Intern each capture name once as an `Arc<str>` so the per-span clone in
    // the highlight hot loop is a refcount bump, not a heap allocation.
    let capture_names: Vec<Arc<str>> = query
        .capture_names()
        .iter()
        .map(|s| Arc::from(*s))
        .collect();

    // First-occurrence wins, matching the `capture_names.position(..)` scan this
    // replaces (relevant when a capture name repeats in the names table).
    let mut capture_index: HashMap<String, u32> = HashMap::with_capacity(capture_names.len());
    for (i, n) in capture_names.iter().enumerate() {
        capture_index.entry(n.to_string()).or_insert(i as u32);
    }

    let pattern_count = query.pattern_count();
    let mut pattern_info: Vec<PatternInfo> = vec![PatternInfo::default(); pattern_count];
    for (idx, info) in pattern_info.iter_mut().enumerate() {
        let preds = query.general_predicates(idx);
        info.has_predicate = preds.iter().any(|p| p.operator.as_ref().ends_with('?'));
        info.has_directive = preds.iter().any(|p| p.operator.as_ref().ends_with('!'));
        info.has_property_setting = !query.property_settings(idx).is_empty();
    }
    for pe in &pre_extracted {
        if let Some(info) = pattern_info.get_mut(pe.pattern_index) {
            info.has_pre_extracted = true;
        }
    }

    let injection_query =
        grammar
            .injections_scm()
            .and_then(|inj| match Query::new(grammar.language(), inj) {
                Ok(q) => Some(q),
                Err(e) => {
                    tracing::warn!(
                        grammar = grammar.name(),
                        error = %e,
                        "injections.scm failed to compile — injection highlighting disabled"
                    );
                    None
                }
            });

    Ok(CompiledArtifacts {
        query,
        injection_query,
        capture_names,
        capture_index,
        pattern_info,
        pre_extracted,
    })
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

pub struct Highlighter {
    parser: Parser,
    /// Shared, immutable compilation artifacts. Cloned (Arc) from the global
    /// cache on construction — zero re-compilation when another `Highlighter`
    /// for the same grammar already exists.
    compiled: Arc<CompiledArtifacts>,
    tree: Option<tree_sitter::Tree>,
    parse_timeout_micros: u64,
    /// Predicate/directive registry used during match iteration.
    registry: Arc<PredicateRegistry>,
    /// Cached child highlighters used by `highlight_range_with_injections` /
    /// `highlight_with_injections`. Avoids rebuilding a parser + re-parsing every
    /// injected code block on every render frame. See [`ChildCache`].
    child_cache: ChildCache,
    /// Held to keep the dlopen-ed shared library alive. Field order matters
    /// (parse trees reference data inside `_grammar`'s `Library`); placing
    /// `_grammar` last guarantees it drops after `tree` and `compiled`.
    _grammar: Arc<Grammar>,
}

impl Highlighter {
    /// Create a new highlighter for `grammar`'s language using its bundled
    /// `highlights.scm`. If the grammar ships an `injections.scm`, that query
    /// is compiled too — a compilation failure is logged and skipped rather
    /// than poisoning the whole highlighter.
    ///
    /// Uses [`PredicateRegistry::with_builtins`] internally.
    pub fn new(grammar: Arc<Grammar>) -> Result<Self> {
        Self::with_registry(grammar, Arc::new(PredicateRegistry::with_builtins()))
    }

    /// Like [`Highlighter::new`] but with a caller-supplied registry, allowing
    /// consumers to extend predicates/directives beyond the builtins.
    pub fn with_registry(grammar: Arc<Grammar>, registry: Arc<PredicateRegistry>) -> Result<Self> {
        let mut parser = Parser::new();
        parser
            .set_language(grammar.language())
            .context("failed to set tree-sitter language")?;

        // Consult the global cache first; compile only on a miss.
        let key = artifact_cache_key(&grammar);
        let compiled = {
            let r = COMPILED_CACHE.read().unwrap();
            r.get(&key).cloned()
        };
        let compiled = match compiled {
            Some(c) => c,
            None => {
                let c = Arc::new(compile_artifacts(&grammar)?);
                COMPILED_CACHE.write().unwrap().insert(key, Arc::clone(&c));
                c
            }
        };

        Ok(Self {
            parser,
            compiled,
            tree: None,
            parse_timeout_micros: DEFAULT_PARSE_TIMEOUT_MICROS,
            registry,
            child_cache: ChildCache::default(),
            _grammar: grammar,
        })
    }

    /// Access the shared compiled artifacts. Used by tests to assert cache
    /// sharing via `Arc::ptr_eq`.
    #[doc(hidden)]
    #[cfg(test)]
    pub(crate) fn compiled(&self) -> &Arc<CompiledArtifacts> {
        &self.compiled
    }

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

    /// Walk the retained tree and collect ERROR / MISSING nodes whose byte
    /// range intersects `byte_range`.
    pub fn parse_errors_range(
        &mut self,
        source: &[u8],
        byte_range: Range<usize>,
    ) -> Vec<ParseError> {
        let Some(tree) = self.tree.as_ref() else {
            return Vec::new();
        };
        if !tree.root_node().has_error() {
            return Vec::new();
        }
        let mut errors = Vec::new();
        collect_parse_errors(tree.root_node(), source, &byte_range, &mut errors);
        errors
    }

    /// Read accessor for the retained tree.
    pub fn tree(&self) -> Option<&tree_sitter::Tree> {
        self.tree.as_ref()
    }

    /// Read accessor for the grammar used by this highlighter.
    pub fn grammar(&self) -> Option<&Grammar> {
        Some(&self._grammar)
    }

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

    /// Parse `source` and harvest ERROR / MISSING nodes as `ParseError`s.
    pub fn parse_errors(&mut self, source: &[u8]) -> Vec<ParseError> {
        if self.tree.is_none() {
            self.parse_initial(source);
        } else if !self.parse_incremental(source) {
            return Vec::new();
        }
        self.parse_errors_range(source, 0..source.len())
    }
}

// ---------------------------------------------------------------------------
// Rope text-provider helper
// ---------------------------------------------------------------------------

/// Build a byte-slice iterator for a node's range from a `ropey::Rope`.
///
/// Called inside the `QueryCursor::matches` closure for rope-based highlight
/// methods. Returns a `Vec<u8>` iterator for the node bytes. Allocating a
/// small Vec per node is fine — nodes are typically identifiers / keywords
/// (a few to a few hundred bytes), and the query cursor calls this at most
/// once per captured node per match.
fn rope_node_chunks(rope: &ropey::Rope, start: usize, end: usize) -> impl Iterator<Item = Vec<u8>> {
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

// ---------------------------------------------------------------------------
// Query compilation helper
// ---------------------------------------------------------------------------

/// Compile `highlights_scm` for `language`, applying pre-extraction of
/// capture-target `(#set! @cap ...)` directives first, then falling back to
/// the plain sanitizer if the query still fails to compile.
///
/// Returns `(compiled_query, pre_extracted_directives)`.
fn compile_query(
    language: &tree_sitter::Language,
    highlights_scm: &str,
    grammar_name: &str,
) -> Result<(Query, Vec<CaptureSetDirective>)> {
    // Happy path: query compiles without any surgery.
    match Query::new(language, highlights_scm) {
        Ok(q) => return Ok((q, Vec::new())),
        Err(_first_err) => {}
    }

    // Pre-extract capture-form `(#set! @cap ...)` directives and try again.
    let extract = extract_capture_set_directives(highlights_scm);
    match Query::new(language, &extract.rewritten) {
        Ok(q) => {
            if !extract.directives.is_empty() {
                tracing::debug!(
                    grammar = grammar_name,
                    count = extract.directives.len(),
                    "pre-extracted (#set! @cap ...) directives"
                );
            }
            return Ok((q, extract.directives));
        }
        Err(_second_err) => {}
    }

    // Fall back to the legacy sanitizer.
    let (sanitized, report) = sanitize_highlights(highlights_scm);
    if report.changed {
        match Query::new(language, &sanitized) {
            Ok(q) => {
                tracing::warn!(
                    grammar = grammar_name,
                    removed_lines = report.removed_lines,
                    "highlights.scm compile failed; using sanitized fallback"
                );
                return Ok((q, Vec::new()));
            }
            Err(third_err) => {
                return Err(anyhow::anyhow!(
                    "failed to compile highlights.scm query even after sanitization: {third_err}"
                ));
            }
        }
    }

    Err(anyhow::anyhow!(
        "failed to compile highlights.scm query for {grammar_name}"
    ))
}

// ---------------------------------------------------------------------------
// Error collection helper
// ---------------------------------------------------------------------------

fn collect_parse_errors(
    node: tree_sitter::Node,
    source: &[u8],
    range: &Range<usize>,
    out: &mut Vec<ParseError>,
) {
    let n_start = node.start_byte();
    let n_end = node.end_byte();
    if n_end <= range.start || n_start >= range.end {
        return;
    }
    if node.is_error() || node.is_missing() {
        let raw_end = n_end.max(n_start + 1).min(source.len());
        if raw_end > n_start {
            let line_end = source[n_start..raw_end]
                .iter()
                .position(|&b| b == b'\n')
                .map_or(raw_end, |off| n_start + off);

            let snippet = std::str::from_utf8(&source[n_start..line_end])
                .unwrap_or("")
                .trim();
            let kind = node.kind();
            let message = if node.is_missing() {
                if kind.is_empty() {
                    "missing token".to_string()
                } else {
                    format!("missing `{kind}`")
                }
            } else if snippet.is_empty() {
                "unexpected token".to_string()
            } else {
                let trimmed: String = snippet.chars().take(60).collect();
                format!("unexpected `{trimmed}`")
            };

            out.push(ParseError {
                byte_range: n_start..line_end,
                message,
            });
            return;
        }
    }

    if !node.has_error() {
        return;
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        collect_parse_errors(child, source, range, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{
        GrammarCompiler,
        GrammarLoader,
        QuerySourceCache,
        SourceCache,
    };

    fn span(start: usize, end: usize, capture: &str) -> HighlightSpan {
        HighlightSpan {
            byte_range: start..end,
            capture: Arc::from(capture),
            metadata: None,
        }
    }

    /// Regression: tree-sitter-markdown emits both `@markup.link` and
    /// `@markup.link.url` on a (link_destination) node with identical byte
    /// ranges. `hjkl-buffer`'s span resolver picks the *first* encountered
    /// span on equal-length ties, so the deeper capture must come first in
    /// `flat_spans` to win. Before this sort, source-order in the .scm file
    /// decided the winner — and markdown's @markup.link pattern is declared
    /// first, so URLs rendered the same colour as the surrounding link
    /// (label colour), losing the dim-url distinction.
    #[test]
    fn sort_puts_deeper_capture_first_on_identical_range() {
        let mut spans = vec![span(10, 30, "markup.link"), span(10, 30, "markup.link.url")];
        sort_by_start_then_depth(&mut spans);
        assert_eq!(spans[0].capture(), "markup.link.url");
        assert_eq!(spans[1].capture(), "markup.link");
    }

    /// Reverse-order regression: even when the broader capture is pushed
    /// AFTER the deeper one, the sort still places the deeper one first.
    #[test]
    fn sort_is_order_independent_on_identical_range() {
        let mut spans = vec![span(10, 30, "markup.link.url"), span(10, 30, "markup.link")];
        sort_by_start_then_depth(&mut spans);
        assert_eq!(spans[0].capture(), "markup.link.url");
        assert_eq!(spans[1].capture(), "markup.link");
    }

    /// Three-deep tie: `@markup.heading.1` must beat `@markup.heading`
    /// must beat `@markup` for the same range.
    #[test]
    fn sort_prefers_deepest_capture() {
        let mut spans = vec![
            span(0, 5, "markup"),
            span(0, 5, "markup.heading.1"),
            span(0, 5, "markup.heading"),
        ];
        sort_by_start_then_depth(&mut spans);
        assert_eq!(spans[0].capture(), "markup.heading.1");
        assert_eq!(spans[1].capture(), "markup.heading");
        assert_eq!(spans[2].capture(), "markup");
    }

    /// Sort still orders by start byte first; depth is a tie-breaker.
    #[test]
    fn sort_preserves_start_order_across_depths() {
        let mut spans = vec![
            span(20, 30, "markup"), // later start, shallow
            span(10, 30, "markup.link"),
            span(10, 30, "markup.link.url"),
        ];
        sort_by_start_then_depth(&mut spans);
        assert_eq!(spans[0].byte_range.start, 10);
        assert_eq!(spans[0].capture(), "markup.link.url");
        assert_eq!(spans[1].byte_range.start, 10);
        assert_eq!(spans[1].capture(), "markup.link");
        assert_eq!(spans[2].byte_range.start, 20);
    }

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

    fn c_grammar_loader() -> (Arc<Grammar>, tempfile::TempDir) {
        let tmp = tempfile::tempdir().unwrap();
        let sources = SourceCache::new(tmp.path().join("cache"));
        let query_sources = QuerySourceCache::new(tmp.path().join("qcache"));
        let user_dir = tmp.path().join("user");
        let loader = GrammarLoader::new(
            vec![],
            user_dir,
            sources,
            query_sources,
            GrammarCompiler::new(),
        );
        let meta = crate::test_support::pinned_manifest_meta();
        let spec = crate::test_support::c_lang_spec();

        let g = Grammar::load("c", &spec, &loader, &meta).unwrap();
        (Arc::new(g), tmp)
    }

    /// Clone, compile and install the html grammar into a throwaway user dir,
    /// then load it — the same route [`GrammarLoader`] takes for a real user.
    ///
    /// Reading the html grammar out of the caller's `$XDG_DATA_HOME` instead
    /// (what these tests used to do) makes the result depend on what that
    /// machine happens to have installed: a grammar installed before the
    /// installer stopped sanitizing queries (`install_into_user_dir`) still has
    /// its `(#set! @cap ...)` directives stripped and stays that way until its
    /// pinned rev moves, and a cold runner has no html at all — where the old
    /// helper returned `None` and the test passed by skipping itself.
    fn html_grammar() -> (Arc<Grammar>, tempfile::TempDir) {
        let tmp = tempfile::tempdir().unwrap();
        let sources = SourceCache::new(tmp.path().join("cache"));
        let query_sources = QuerySourceCache::new(tmp.path().join("qcache"));
        let user_dir = tmp.path().join("user");
        let loader = GrammarLoader::new(
            vec![],
            user_dir,
            sources,
            query_sources,
            GrammarCompiler::new(),
        );
        let registry = crate::runtime::GrammarRegistry::embedded().expect("embedded manifest");
        let meta = registry.meta().clone();
        let spec = registry.by_name("html").expect("html in embedded manifest");

        let g = Grammar::load("html", spec, &loader, &meta).expect("load html grammar");
        (Arc::new(g), tmp)
    }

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
    fn parse_errors_clean_source() {
        let (g, _tmp) = c_grammar_loader();
        let mut h = Highlighter::new(g).unwrap();
        let errors = h.parse_errors(b"int main() {}");
        assert!(errors.is_empty(), "unexpected parse errors: {errors:#?}");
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

    // ── Compiled artifacts cache sharing ─────────────────────────────────────

    /// Two `Highlighter` instances built from the same `Arc<Grammar>` must
    /// share the same `Arc<CompiledArtifacts>` — no second `Query::new_raw` /
    /// `ts_query__analyze_patterns` call.
    #[test]
    #[ignore = "network + compiler: needs a real grammar"]
    fn compiled_artifacts_shared_across_instances() {
        let (g, _tmp) = c_grammar_loader();
        let h1 = Highlighter::new(g.clone()).unwrap();
        let h2 = Highlighter::new(g).unwrap();
        assert!(
            Arc::ptr_eq(h1.compiled(), h2.compiled()),
            "both Highlighter instances must share the same Arc<CompiledArtifacts>"
        );
    }

    /// Regression: `artifact_cache_key` used to hash only name + query
    /// content, so two same-named grammars built from DIFFERENT `.so` files
    /// (a grammar rev bump with unchanged queries) shared one compiled `Query`
    /// — tree-sitter matches patterns by numeric symbol id with no language
    /// check, so spans could change arbitrarily with no error. The key must
    /// include the `.so` identity.
    ///
    /// `Grammar` can't be fabricated without a real dlopen-able library, so we
    /// build two via the `from_parts` shim over the process's own image
    /// (`Library::this()`) with a null language — the key function never
    /// touches the language, only name / identity / query strings.
    #[test]
    #[cfg(unix)] // uses libloading::os::unix::Library::this()
    fn artifact_cache_key_differs_across_so_identities() {
        unsafe extern "C" fn null_language() -> *const () {
            std::ptr::null()
        }
        let mk = |so_identity: &str| -> Grammar {
            let lib: libloading::Library = libloading::os::unix::Library::this().into();
            let lang_fn = unsafe { tree_sitter_language::LanguageFn::from_raw(null_language) };
            let language = tree_sitter::Language::from(lang_fn);
            // SAFETY: `lib` outlives `language` (both owned by the Grammar),
            // and the language is never used by `artifact_cache_key`.
            unsafe {
                Grammar::from_parts(
                    "same-name",
                    lib,
                    language,
                    "(x) @x",
                    None::<&str>,
                    so_identity,
                )
            }
        };

        let g_old = mk("so-a.so:1234:1000");
        let g_new = mk("so-b.so:5678:2000");
        assert_ne!(
            artifact_cache_key(&g_old),
            artifact_cache_key(&g_new),
            "identical name+queries but different .so identity must not share a cache key"
        );

        // Same identity + same content → same key (cache sharing preserved).
        let g_again = mk("so-a.so:1234:1000");
        assert_eq!(
            artifact_cache_key(&g_old),
            artifact_cache_key(&g_again),
            "same .so identity and content must share a cache key"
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
