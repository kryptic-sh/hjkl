//! Stateful syntax highlighter built on top of a runtime-loaded [`Grammar`].
//!
//! A [`Highlighter`] owns a `Parser` + compiled `Query` for one language and
//! keeps a reference to the [`Grammar`] alive (so the underlying `dlopen`-ed
//! shared library outlives any tree the parser produces).

mod allocator;
mod compile;
mod errors;
mod injections;
mod parse;
/// Thread-local counter incremented on every `parse_initial` call. Useful for
/// integration tests that assert the child-highlighter cache avoids redundant
/// parses. Not part of the public stable API.
#[doc(hidden)]
pub mod parse_counter;
mod query;
mod spans;

use std::sync::Arc;

use anyhow::{
    Context,
    Result,
};
use tree_sitter::Parser;

use crate::predicate::PredicateRegistry;
use crate::runtime::Grammar;
pub use allocator::install_mimalloc_allocator;
pub(crate) use compile::CompiledArtifacts;
use compile::{
    COMPILED_CACHE,
    artifact_cache_key,
    compile_artifacts,
};
pub use errors::ParseError;
use injections::ChildCache;
pub(crate) use injections::{
    INJ_CONTENT_CAPTURE,
    INJ_LANG_CAPTURE,
    hash_bytes,
};
use parse::DEFAULT_PARSE_TIMEOUT_MICROS;
pub use parse::Syntax;
pub use spans::HighlightSpan;

/// Stateful syntax highlighter for a single language.
///
/// Owns a `Parser`, a compiled `Query`, and a reference-counted handle on the
/// [`Grammar`] so the underlying shared library cannot drop while a parse
/// tree is live.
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

    /// Read accessor for the grammar used by this highlighter.
    pub fn grammar(&self) -> Option<&Grammar> {
        Some(&self._grammar)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::HighlightSpan;
    use crate::runtime::{
        Grammar,
        GrammarCompiler,
        GrammarLoader,
        QuerySourceCache,
        SourceCache,
    };

    pub(super) fn span(start: usize, end: usize, capture: &str) -> HighlightSpan {
        HighlightSpan {
            byte_range: start..end,
            capture: Arc::from(capture),
            metadata: None,
        }
    }

    pub(super) fn c_grammar_loader() -> (Arc<Grammar>, tempfile::TempDir) {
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
    pub(super) fn html_grammar() -> (Arc<Grammar>, tempfile::TempDir) {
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
}
