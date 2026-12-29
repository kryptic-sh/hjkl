//! Query compilation and process-global compiled artifact caching.

use std::collections::HashMap;
use std::hash::{
    Hash,
    Hasher,
};
use std::sync::{
    Arc,
    LazyLock,
    RwLock,
};

use anyhow::Result;
use tree_sitter::Query;

use crate::query_sanitize::{
    CaptureSetDirective,
    extract_capture_set_directives,
    sanitize_highlights,
};
use crate::runtime::Grammar;

/// Per-pattern fast-path flags computed once at highlighter construction.
/// Avoids per-match cost of asking the query whether the pattern has any
/// predicates/directives/property_settings/pre_extracted — the hot loop
/// in `highlight_range` can then skip allocation + iteration entirely
/// when a pattern has none of these (the common case for most
/// highlight-only patterns).
#[derive(Default, Clone, Copy)]
pub(super) struct PatternInfo {
    pub(super) has_predicate: bool,
    pub(super) has_directive: bool,
    pub(super) has_property_setting: bool,
    pub(super) has_pre_extracted: bool,
}

impl PatternInfo {
    pub(super) fn needs_cap_pairs(&self) -> bool {
        self.has_predicate || self.has_directive
    }
    pub(super) fn needs_meta(&self) -> bool {
        self.has_directive || self.has_property_setting || self.has_pre_extracted
    }
}

/// Immutable per-grammar artifacts produced by query compilation. Shared
/// across all `Highlighter` instances that use the same grammar (identified
/// by a content hash of its name + `.so` identity + highlights.scm +
/// injections.scm).
///
/// `tree_sitter::Query` is `Send + Sync` (unsafe impls upstream), so
/// `Arc<CompiledArtifacts>` is safe to share across threads.
pub struct CompiledArtifacts {
    pub(super) query: Query,
    pub(super) injection_query: Option<Query>,
    pub(super) capture_names: Vec<Arc<str>>,
    /// name → capture index, built once at compile time so directive
    /// application is O(1) instead of scanning `capture_names` per match.
    pub(super) capture_index: HashMap<String, u32>,
    pub(super) pattern_info: Vec<PatternInfo>,
    pub(super) pre_extracted: Vec<CaptureSetDirective>,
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
pub(super) static COMPILED_CACHE: LazyLock<RwLock<ahash::AHashMap<u64, Arc<CompiledArtifacts>>>> =
    LazyLock::new(|| RwLock::new(ahash::AHashMap::new()));

/// Derive a stable u64 key for `grammar`'s compiled artifacts.
///
/// Hashes: grammar name + `.so` identity + highlights_scm content +
/// injections_scm content (if present). A grammar reload with an edited .scm —
/// or a rebuilt `.so` (a grammar rev bump with unchanged query content) — gets
/// a fresh entry; tree-sitter matches patterns by numeric symbol id with no
/// language check, so a `Query` compiled against one `.so` must never be
/// served to a highlighter holding a different one.
pub(super) fn artifact_cache_key(grammar: &Grammar) -> u64 {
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
pub(super) fn compile_artifacts(grammar: &Grammar) -> Result<CompiledArtifacts> {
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

/// Compile `highlights_scm` for `language`, applying pre-extraction of
/// capture-target `(#set! @cap ...)` directives first, then falling back to
/// the plain sanitizer if the query still fails to compile.
///
/// Returns `(compiled_query, pre_extracted_directives)`.
pub(super) fn compile_query(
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

#[cfg(test)]
mod tests {
    use super::super::Highlighter;
    use super::super::tests::c_grammar_loader;
    use super::*;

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
}
