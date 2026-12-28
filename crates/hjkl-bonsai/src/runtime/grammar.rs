//! Runtime-loaded grammar bundle: parser library + queries.
//!
//! On non-Wasm targets this combines a [`tree_sitter::Language`] (resolved from
//! a runtime-loaded shared library) with the `.scm` query strings the
//! highlighter needs. Field order matters there: `tree_sitter::Language`
//! references data inside `_lib`, so `_lib` must outlive it. Rust drops fields
//! top-down, so `_lib` stays last.
//!
//! Runtime grammar loading is unsupported on Wasm: Wasm cannot `dlopen` the
//! native shared libraries that provide `tree_sitter_<lang>()`.
//!
//! ⚠️ **Security:** loading a grammar `dlopen`s a shared library and calls its
//! `tree_sitter_<lang>()` entry point — i.e. it runs **native code from a
//! `.so`** in-process, unsandboxed. When paired with the on-demand loader that
//! `.so` was just downloaded and compiled from a remote repo. Only load
//! grammars you trust; see the crate-root docs for the full trust model.

#[cfg(not(target_family = "wasm"))]
use anyhow::Context;
use anyhow::Result;
#[cfg(not(target_family = "wasm"))]
use libloading::Library;
use tree_sitter::Language;
#[cfg(not(target_family = "wasm"))]
use tree_sitter_language::LanguageFn;

use super::loader::GrammarLoader;
use super::manifest::{
    LangSpec,
    ManifestMeta,
};

/// A loaded tree-sitter grammar — parser shared library + highlights query.
pub struct Grammar {
    name: String,
    language: Language,
    highlights_scm: String,
    /// Language-injection query sourced from `<name>.injections.scm` next to
    /// `<name>.scm`. `None` when the grammar does not ship one (normal — most
    /// grammars don't define injections).
    injections_scm: Option<String>,
    /// Identity of the `.so` this grammar was loaded from — `path:len:mtime`
    /// (or the bare path when metadata is unavailable). Two same-named
    /// grammars built from different `.so` files get distinct identities, so
    /// the compiled-artifacts cache never serves a `Query` built against one
    /// library to a highlighter holding another.
    so_identity: String,
    /// Kept alive so `language`'s underlying pointer stays valid. Must be
    /// the LAST field so its `Drop` runs after `language`'s.
    #[cfg(not(target_family = "wasm"))]
    _lib: Library,
}

impl Grammar {
    /// Canonical language name (matches the manifest key).
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Tree-sitter language handle ready to install on a `Parser`.
    pub fn language(&self) -> &Language {
        &self.language
    }

    /// `highlights.scm` source.
    pub fn highlights_scm(&self) -> &str {
        &self.highlights_scm
    }

    /// `injections.scm` source, if this grammar ships one. Grammars that do
    /// not define language injections return `None`.
    pub fn injections_scm(&self) -> Option<&str> {
        self.injections_scm.as_deref()
    }

    /// Identity of the `.so` this grammar was loaded from — the library path
    /// plus its file size and mtime, so a replaced library (a grammar rev bump
    /// with unchanged query content) reads as a different grammar. Used to key
    /// the compiled-artifacts cache.
    pub fn so_identity(&self) -> &str {
        &self.so_identity
    }

    /// Load a grammar by name. The [`GrammarLoader`] handles parser
    /// resolution (system → user → on-demand clone+compile+install).
    /// The highlights query is read from `<so_parent>/<name>.scm`.
    /// The injections query is read from `<so_parent>/<name>.injections.scm`
    /// when present (absent = no injections, not an error).
    ///
    /// ⚠️ **Security:** on a cache miss the loader **downloads and compiles
    /// remote code**, and this function then `dlopen`s and runs the resulting
    /// `.so` in-process. Only call this for trusted grammar names. To load
    /// strictly from already-installed artifacts, resolve the path yourself
    /// via [`GrammarLoader::lookup_only`] and use [`Self::load_from_path`].
    #[cfg(not(target_family = "wasm"))]
    pub fn load(
        name: &str,
        spec: &LangSpec,
        loader: &GrammarLoader,
        meta: &ManifestMeta,
    ) -> Result<Self> {
        let so = loader
            .load(name, spec, meta)
            .with_context(|| format!("resolve grammar {name}"))?;
        let lib =
            unsafe { Library::new(&so) }.with_context(|| format!("dlopen {}", so.display()))?;

        let symbol = format!("tree_sitter_{}", symbol_name(name));
        // Safety: tree-sitter grammars expose `tree_sitter_<lang>()` as
        // `unsafe extern "C" fn() -> *const TSLanguage`. We just resolve the
        // symbol; LanguageFn::from_raw documents the call-site invariants.
        let raw: unsafe extern "C" fn() -> *const () = unsafe {
            *lib.get(symbol.as_bytes())
                .with_context(|| format!("missing symbol `{symbol}` in {}", so.display()))?
        };
        let lang_fn = unsafe { LanguageFn::from_raw(raw) };
        let language = Language::from(lang_fn);

        let parent = so
            .parent()
            .with_context(|| format!("grammar {} has no parent dir", so.display()))?;
        let highlights_path = parent.join(format!("{name}.scm"));
        let highlights_scm = std::fs::read_to_string(&highlights_path).with_context(|| {
            format!(
                "read highlights query for {name} at {}",
                highlights_path.display()
            )
        })?;

        // Injections are optional — NotFound maps to None, other IO errors propagate.
        let injections_path = parent.join(format!("{name}.injections.scm"));
        let injections_scm = match std::fs::read_to_string(&injections_path) {
            Ok(s) => Some(s),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => {
                return Err(e).with_context(|| {
                    format!(
                        "read injections query for {name} at {}",
                        injections_path.display()
                    )
                });
            }
        };

        let so_identity = so_identity_of(&so);
        Ok(Self {
            name: name.to_string(),
            language,
            highlights_scm,
            injections_scm,
            so_identity,
            _lib: lib,
        })
    }

    /// Runtime grammar loading is unsupported on Wasm because Wasm cannot
    /// dynamically load native grammar shared libraries.
    #[cfg(target_family = "wasm")]
    pub fn load(
        name: &str,
        _spec: &LangSpec,
        _loader: &GrammarLoader,
        _meta: &ManifestMeta,
    ) -> Result<Self> {
        anyhow::bail!("runtime grammar loading is unsupported on wasm targets ({name})")
    }

    /// Load a grammar from an already-resolved shared library path.
    ///
    /// This is the fast path used by `complete_load` after the async loader
    /// finishes a clone+compile: by the time this is called the `.so`,
    /// `<name>.scm`, and optional `<name>.injections.scm` are already on disk
    /// next to each other, so we skip the `GrammarLoader` chain entirely and
    /// go straight to `dlopen` + query reads.
    ///
    /// ⚠️ **Security:** `dlopen`s and runs native code from `so` in-process.
    /// The caller is responsible for having obtained `so` from a trusted
    /// source (a vetted system dir, or a build of a trusted grammar).
    #[cfg(not(target_family = "wasm"))]
    pub fn load_from_path(name: &str, so: &std::path::Path) -> Result<Self> {
        let lib =
            unsafe { Library::new(so) }.with_context(|| format!("dlopen {}", so.display()))?;

        let symbol = format!("tree_sitter_{}", symbol_name(name));
        let raw: unsafe extern "C" fn() -> *const () = unsafe {
            *lib.get(symbol.as_bytes())
                .with_context(|| format!("missing symbol `{symbol}` in {}", so.display()))?
        };
        let lang_fn = unsafe { LanguageFn::from_raw(raw) };
        let language = Language::from(lang_fn);

        let parent = so
            .parent()
            .with_context(|| format!("grammar {} has no parent dir", so.display()))?;
        let highlights_path = parent.join(format!("{name}.scm"));
        let highlights_scm = std::fs::read_to_string(&highlights_path).with_context(|| {
            format!(
                "read highlights query for {name} at {}",
                highlights_path.display()
            )
        })?;

        let injections_path = parent.join(format!("{name}.injections.scm"));
        let injections_scm = match std::fs::read_to_string(&injections_path) {
            Ok(s) => Some(s),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => {
                return Err(e).with_context(|| {
                    format!(
                        "read injections query for {name} at {}",
                        injections_path.display()
                    )
                });
            }
        };

        let so_identity = so_identity_of(so);
        Ok(Self {
            name: name.to_string(),
            language,
            highlights_scm,
            injections_scm,
            so_identity,
            _lib: lib,
        })
    }

    /// Runtime grammar loading is unsupported on Wasm because Wasm cannot
    /// dynamically load native grammar shared libraries.
    #[cfg(target_family = "wasm")]
    pub fn load_from_path(name: &str, _so: &std::path::Path) -> Result<Self> {
        anyhow::bail!("runtime grammar loading is unsupported on wasm targets ({name})")
    }

    /// Construct a [`Grammar`] from already-resolved pieces. Useful for
    /// tests or callers that have a custom parser source.
    ///
    /// `so_identity` identifies the shared library the `language` came from
    /// (see [`Self::so_identity`]) — it keys the compiled-artifacts cache, so
    /// it must differ between distinct `.so` files that share a name. Pass
    /// the caller's own identity string when no path/metadata is at hand.
    ///
    /// # Safety
    ///
    /// `language` must be the value returned by `lib`'s
    /// `tree_sitter_<name>()` symbol (or otherwise reference data owned by
    /// `lib`). `lib` must remain alive until this `Grammar` is dropped —
    /// the type enforces that internally, but the *caller* must guarantee
    /// the `language`/`lib` pairing is correct.
    #[cfg(not(target_family = "wasm"))]
    pub unsafe fn from_parts(
        name: impl Into<String>,
        lib: Library,
        language: Language,
        highlights_scm: impl Into<String>,
        injections_scm: Option<impl Into<String>>,
        so_identity: impl Into<String>,
    ) -> Self {
        Self {
            name: name.into(),
            language,
            highlights_scm: highlights_scm.into(),
            injections_scm: injections_scm.map(|s| s.into()),
            so_identity: so_identity.into(),
            _lib: lib,
        }
    }
}

/// Identity for a loaded `.so`: its path plus file size and mtime, so a
/// replaced library (a grammar rev bump with unchanged query content) reads as
/// a different grammar. Falls back to the bare path when metadata is
/// unavailable — still strictly better than nothing, since the path alone
/// distinguishes same-named grammars installed in different directories.
#[cfg(not(target_family = "wasm"))]
fn so_identity_of(so: &std::path::Path) -> String {
    match std::fs::metadata(so) {
        Ok(md) => {
            let mtime = md
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_nanos());
            format!("{}:{}:{}", so.display(), md.len(), mtime)
        }
        Err(_) => so.display().to_string(),
    }
}

/// tree-sitter's C symbols use underscores, never hyphens — hyphens are
/// invalid C identifiers. The convention is `c_sharp` (manifest name)
/// already matches, but defensive normalization handles future entries.
#[cfg(not(target_family = "wasm"))]
fn symbol_name(name: &str) -> String {
    name.replace('-', "_")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(not(target_family = "wasm"))]
    fn symbol_name_normalizes_hyphens() {
        assert_eq!(symbol_name("rust"), "rust");
        assert_eq!(symbol_name("c-sharp"), "c_sharp");
        assert_eq!(symbol_name("html-erb"), "html_erb");
    }

    #[test]
    #[ignore = "network + compiler: clones tree-sitter-c + helix queries, builds, installs, dlopens"]
    fn load_real_grammar_end_to_end() {
        use super::super::compile::GrammarCompiler;
        use super::super::source::{
            QuerySourceCache,
            SourceCache,
        };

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

        let grammar = Grammar::load("c", &spec, &loader, &meta).unwrap();
        assert_eq!(grammar.name(), "c");
        let q = tree_sitter::Query::new(grammar.language(), grammar.highlights_scm());
        assert!(q.is_ok(), "highlights.scm failed to compile: {:?}", q.err());
    }
}
