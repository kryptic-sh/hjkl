//! Tree-sitter fold extraction.
//!
//! Bundles `folds.scm` queries for supported languages and exposes
//! [`extract_fold_ranges`] / [`extract_fold_ranges_rope`] on [`Highlighter`]
//! to compute `(start_row, end_row)` pairs for auto-folding.
//!
//! ## Design
//!
//! - Queries are bundled via `include_str!`, keyed by grammar name.
//! - The compiled `Query` is cached in a process-global map keyed by
//!   grammar name (cheap — at most N entries for bundled grammars).
//! - Fold extraction runs over the FULL tree (not viewport-bounded), once
//!   per reparse — one query pass, no per-frame cost.
//! - Only nodes spanning more than one row produce folds; single-row nodes
//!   are silently skipped.
//! - Vim convention: `start_row` is the visible "header" line;
//!   `start_row+1..=end_row` are hidden when the fold is closed.
//! - Injected languages fold too, via
//!   [`extract_fold_ranges_rope_with_injections`]: each region the host's
//!   `injections.scm` reports is parsed with its own grammar and folded with
//!   that language's query, and the rows are offset into the host document.
//!   Regions are memoised by content ([`InjectedFoldCache`]) so an edit
//!   re-parses only the region it touched.

mod injections;
mod marker;

use std::collections::{
    BTreeMap,
    HashMap,
};
use std::sync::{
    LazyLock,
    RwLock,
};

use tree_sitter::{
    Query,
    QueryCursor,
    StreamingIterator as _,
};

pub use injections::{
    InjectedFoldCache,
    extract_fold_ranges_rope_with_injections,
    injected_parse_counter,
    text_materialization_counter,
};
pub use marker::{
    DEFAULT_FOLD_MARKER_CLOSE,
    DEFAULT_FOLD_MARKER_OPEN,
    DEFAULT_REGION_MARKER_CLOSE,
    DEFAULT_REGION_MARKER_OPEN,
    extract_marker_fold_ranges_rope,
    extract_marker_fold_ranges_rope_multi,
};

use crate::runtime::Grammar;

// ---------------------------------------------------------------------------
// Bundled query content
// ---------------------------------------------------------------------------

/// Return the bundled `folds.scm` source for `lang`, or `None` when we
/// don't ship one.
pub fn builtin_folds(lang: &str) -> Option<&'static str> {
    match lang {
        "rust" => Some(include_str!("../../queries/folds/rust.scm")),
        "python" => Some(include_str!("../../queries/folds/python.scm")),
        "javascript" => Some(include_str!("../../queries/folds/javascript.scm")),
        "typescript" => Some(include_str!("../../queries/folds/typescript.scm")),
        "go" => Some(include_str!("../../queries/folds/go.scm")),
        "c" => Some(include_str!("../../queries/folds/c.scm")),
        "cpp" => Some(include_str!("../../queries/folds/cpp.scm")),
        "json" => Some(include_str!("../../queries/folds/json.scm")),
        "bash" => Some(include_str!("../../queries/folds/bash.scm")),
        "lua" => Some(include_str!("../../queries/folds/lua.scm")),
        "java" => Some(include_str!("../../queries/folds/java.scm")),
        "html" => Some(include_str!("../../queries/folds/html.scm")),
        "css" => Some(include_str!("../../queries/folds/css.scm")),
        "scss" => Some(include_str!("../../queries/folds/scss.scm")),
        "yaml" => Some(include_str!("../../queries/folds/yaml.scm")),
        "toml" => Some(include_str!("../../queries/folds/toml.scm")),
        "ruby" => Some(include_str!("../../queries/folds/ruby.scm")),
        "php" => Some(include_str!("../../queries/folds/php.scm")),
        // `bonsai.toml` carries BOTH `[language.c-sharp]` (helix queries) and
        // `[language.c_sharp]` (nvim-treesitter queries) for the same grammar,
        // and `GrammarRegistry` resolves an extension to the alphabetically
        // first entry — so `.cs` loads under the name `c-sharp`. Keying only
        // `c_sharp` here left every C# buffer with zero folds.
        "c_sharp" | "c-sharp" => Some(include_str!("../../queries/folds/c_sharp.scm")),
        "markdown" => Some(include_str!("../../queries/folds/markdown.scm")),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Compiled-query cache
// ---------------------------------------------------------------------------

/// Cache of compiled fold queries keyed by grammar name.
///
/// `None` = no bundled query for this grammar (or compilation failed).
static FOLD_QUERY_CACHE: LazyLock<RwLock<HashMap<String, Option<CompiledFolds>>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

/// Compiled fold query + the index of the `@fold` capture.
struct CompiledFolds {
    query: Query,
    fold_idx: u32,
    /// Per pattern index: does it carry `(#trim! @fold)`? See
    /// [`fold_end_row`] for what trimming does and why it is opt-in.
    trim_patterns: Box<[bool]>,
}

// SAFETY: tree_sitter::Query has unsafe Send+Sync impls.
unsafe impl Send for CompiledFolds {}
unsafe impl Sync for CompiledFolds {}

/// Get-or-compile the fold query for `grammar`. Returns `None` when no
/// bundled query exists for this grammar or compilation fails.
fn get_or_compile(grammar: &Grammar) -> Option<()> {
    // Fast read path.
    {
        let r = FOLD_QUERY_CACHE.read().unwrap();
        if r.contains_key(grammar.name()) {
            return r.get(grammar.name()).and_then(|v| v.as_ref()).map(|_| ());
        }
    }
    // Slow compile path — only reaches here on the first call per grammar.
    let src = builtin_folds(grammar.name())?;
    let compiled = match Query::new(grammar.language(), src) {
        Ok(q) => {
            let names = q.capture_names();
            let fold_idx = names.iter().position(|n| *n == "fold").map(|i| i as u32);
            match fold_idx {
                Some(fi) => {
                    // `(#trim! @fold)` is a directive, so tree-sitter reports
                    // it as a general predicate rather than applying it.
                    // Record which patterns asked for it; `fold_end_row` does
                    // the trimming for matches of those patterns only.
                    let trim_patterns: Box<[bool]> = (0..q.pattern_count())
                        .map(|pi| {
                            q.general_predicates(pi).iter().any(|p| {
                                &*p.operator == "trim!"
                                    && p.args.iter().any(|a| {
                                        matches!(a, tree_sitter::QueryPredicateArg::Capture(c) if *c == fi)
                                    })
                            })
                        })
                        .collect();
                    Some(CompiledFolds {
                        query: q,
                        fold_idx: fi,
                        trim_patterns,
                    })
                }
                None => {
                    tracing::warn!(
                        grammar = grammar.name(),
                        "folds.scm missing @fold capture — fold extraction disabled"
                    );
                    None
                }
            }
        }
        Err(e) => {
            tracing::warn!(
                grammar = grammar.name(),
                error = %e,
                "folds.scm failed to compile — fold extraction disabled"
            );
            None
        }
    };

    let present = compiled.is_some();
    FOLD_QUERY_CACHE
        .write()
        .unwrap()
        .insert(grammar.name().to_string(), compiled);
    if present { Some(()) } else { None }
}

// ---------------------------------------------------------------------------
// Fold range end adjustment
// ---------------------------------------------------------------------------

/// Last row a fold should hide, given the captured node's end position.
///
/// A node's `end_position` is exclusive, so two adjustments are needed before
/// it names a row to hide. Both only bite on grammars whose blocks are
/// delimited by line structure rather than a closing token — markdown is the
/// visible case; C-like grammars end their nodes ON the `}` and come through
/// unchanged.
///
/// - **End at column 0 covers nothing on that row.** The node stopped at the
///   previous row's newline. tree-sitter-markdown's `(section)` ends at the
///   start of the NEXT heading, so without this every section fold hid the
///   following section's heading line, and the last one ran one row past the
///   end of the buffer.
/// - **Trailing blank rows are trimmed when `trim` is set**, which the caller
///   takes from `(#trim! @fold)` on the matched pattern. Markdown's query
///   asks for it, so a section ending with a blank line before the next
///   heading folds to its last line of text and the blank separator stays
///   visible. Queries that do NOT ask keep the blank rows, matching vim: a
///   TOML table folds through the blank line before the next `[table]`.
///
/// `is_blank(row)` reports whether that row is empty or all whitespace.
/// Trimming stops at `start_row`, which is never trimmed away — the caller
/// still drops the fold when the result is not past `start_row`.
fn fold_end_row(
    start_row: usize,
    end_row: usize,
    end_col: usize,
    trim: bool,
    is_blank: impl Fn(usize) -> bool,
) -> usize {
    let mut end = if end_col == 0 && end_row > 0 {
        end_row - 1
    } else {
        end_row
    };
    if trim {
        while end > start_row && is_blank(end) {
            end -= 1;
        }
    }
    end
}

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// Compute fold ranges from the full parse tree using a bundled `folds.scm`.
///
/// Returns a sorted `Vec<(start_row, end_row)>` (both inclusive, 0-based).
/// Only nodes spanning more than one row are included. Deduplicated by
/// `start_row` — when two captures share a start row, the larger span wins.
///
/// Returns an empty vec when:
/// - No bundled folds.scm for this grammar.
/// - Compilation failed.
/// - `tree` is `None`.
///
/// **Bounded**: one `QueryCursor` pass over the full tree — O(N nodes).
/// No recursion, no unbounded loops.
pub fn extract_fold_ranges(
    tree: &tree_sitter::Tree,
    grammar: &Grammar,
    source: &[u8],
) -> Vec<(usize, usize)> {
    let mut by_start: BTreeMap<usize, usize> = BTreeMap::new();
    collect_folds_into(&mut by_start, tree, grammar, source, 0);
    by_start.into_iter().collect()
}

/// Run `grammar`'s bundled fold query over `tree` (parsed from `source`) and
/// merge the results into `by_start`, shifting every row by `row_offset`.
///
/// `row_offset` is what makes injected regions land in the host document's
/// coordinates: a region that begins on host row 42 passes `row_offset = 42`,
/// so a fold at region-relative row 3 is recorded at host row 45.
///
/// Everything else — the `end_col == 0` rule and `(#trim! @fold)`'s blank-row
/// walk — is evaluated in `source`'s OWN coordinates, which for an injected
/// region means the injected text's rows and columns. That is deliberate:
/// column 0 of a region row is column 0 of the corresponding host row for
/// every row after the first (a region is a contiguous byte slice, so each of
/// its rows past the first starts exactly where the host's row starts), and
/// no multi-row fold can END on region row 0.
///
/// Rows are deduplicated by start row, largest span winning — see
/// [`extract_fold_ranges`].
pub(super) fn collect_folds_into(
    by_start: &mut BTreeMap<usize, usize>,
    tree: &tree_sitter::Tree,
    grammar: &Grammar,
    source: &[u8],
    row_offset: usize,
) {
    if get_or_compile(grammar).is_none() {
        return;
    }

    let cache = FOLD_QUERY_CACHE.read().unwrap();
    let Some(compiled) = cache.get(grammar.name()).and_then(|v| v.as_ref()) else {
        return;
    };

    let mut cursor = QueryCursor::new();
    // Run over the entire tree — no byte_range restriction.
    let root = tree.root_node();
    let mut matches = cursor.matches(&compiled.query, root, source);

    // Row → is-blank lookup for `fold_end_row`. One pass over the source,
    // same order of cost as the query itself, and only on reparse.
    let blank_rows: Vec<bool> = source
        .split(|&b| b == b'\n')
        .map(|line| match std::str::from_utf8(line) {
            Ok(s) => s.chars().all(char::is_whitespace),
            Err(_) => line.iter().all(u8::is_ascii_whitespace),
        })
        .collect();
    let is_blank = |row: usize| blank_rows.get(row).copied().unwrap_or(true);

    let fold_idx = compiled.fold_idx;

    while let Some(m) = matches.next() {
        let trim = compiled
            .trim_patterns
            .get(m.pattern_index)
            .copied()
            .unwrap_or(false);
        for cap in m.captures() {
            if cap.index != fold_idx {
                continue;
            }
            let node = cap.node;
            let start_row = node.start_position().row;
            let end_row = fold_end_row(
                start_row,
                node.end_position().row,
                node.end_position().column,
                trim,
                is_blank,
            );
            // Skip single-line nodes — no meaningful fold.
            if end_row <= start_row {
                continue;
            }
            let (start_row, end_row) = (start_row + row_offset, end_row + row_offset);
            by_start
                .entry(start_row)
                .and_modify(|e| {
                    if end_row > *e {
                        *e = end_row;
                    }
                })
                .or_insert(end_row);
        }
    }
}

/// Rope-backed variant of [`extract_fold_ranges`].
///
/// Same semantics as `extract_fold_ranges`, and — like it — folds only the
/// TOP-LEVEL tree with the top-level grammar. Use
/// [`extract_fold_ranges_rope_with_injections`] to also fold embedded
/// languages.
pub fn extract_fold_ranges_rope(
    tree: &tree_sitter::Tree,
    grammar: &Grammar,
    rope: &ropey::Rope,
) -> Vec<(usize, usize)> {
    let mut cache = InjectedFoldCache::default();
    extract_fold_ranges_rope_with_injections(tree, grammar, rope, None, &mut cache, |_| None)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    // ── fold_end_row ────────────────────────────────────────────────────

    /// A node ending at column 0 covers nothing on that row. Markdown's
    /// `(section)` ends at the start of the NEXT heading, so without this
    /// every section fold hid the following heading line.
    #[test]
    fn fold_end_row_drops_a_row_the_node_only_touches_at_column_0() {
        let never_blank = |_| false;
        assert_eq!(fold_end_row(4, 14, 0, false, never_blank), 13);
        // Ending mid-row (a `}` at column 0 is still column 0; a `}` indented
        // is not) keeps the row — that is the C-like case.
        assert_eq!(fold_end_row(4, 14, 1, false, never_blank), 14);
        assert_eq!(fold_end_row(4, 14, 12, false, never_blank), 14);
    }

    /// Trailing blank rows come off only when the pattern asked for it with
    /// `(#trim! @fold)`. Markdown asks; TOML does not, and vim folds a TOML
    /// table through the blank line before the next `[table]`.
    #[test]
    fn fold_end_row_trims_trailing_blanks_only_when_asked() {
        // rows 12 and 13 blank, 11 is text.
        let blank = |row: usize| row == 12 || row == 13;
        assert_eq!(fold_end_row(4, 14, 0, true, blank), 11, "trim requested");
        assert_eq!(fold_end_row(4, 14, 0, false, blank), 13, "no trim");
    }

    /// Trimming never eats the fold's own header row: a section whose body is
    /// entirely blank collapses to `start == end`, which the callers drop.
    #[test]
    fn fold_end_row_trim_stops_at_the_start_row() {
        let all_blank = |_| true;
        assert_eq!(fold_end_row(7, 10, 0, true, all_blank), 7);
    }

    /// Row 0 has no previous row to fall back to.
    #[test]
    fn fold_end_row_handles_row_zero() {
        assert_eq!(fold_end_row(0, 0, 0, true, |_| false), 0);
    }

    #[test]
    fn builtin_folds_rust_is_some() {
        assert!(
            builtin_folds("rust").is_some(),
            "bundled rust folds.scm must exist"
        );
    }

    #[test]
    fn builtin_folds_unknown_is_none() {
        assert!(builtin_folds("nope_unknown_lang_xyz").is_none());
    }

    /// Every bundled fold query must be REACHABLE from a file extension.
    ///
    /// `builtin_folds` is keyed by the name `GrammarRegistry` resolved the
    /// buffer's extension to — not by the file name of the `.scm`. When two
    /// manifest entries claim the same extension the registry keeps the
    /// alphabetically first, so a query keyed on the other name is dead: `.cs`
    /// resolves to `c-sharp`, and `folds/c_sharp.scm` was keyed only on
    /// `c_sharp`, leaving every C# buffer with zero folds and nothing to
    /// notice it. This walks the real embedded manifest, so a future manifest
    /// entry that steals an extension reds the build instead.
    ///
    /// Needs no grammar or network — the registry is a parse of `bonsai.toml`.
    #[test]
    fn every_bundled_fold_query_is_reachable_by_extension() {
        use crate::runtime::GrammarRegistry;

        let registry = GrammarRegistry::embedded().expect("embedded registry");
        let mut dead = Vec::new();
        for (name, spec) in registry.manifest().iter() {
            if builtin_folds(name).is_none() {
                continue;
            }
            // At least one of this language's own extensions must resolve to a
            // name that still has a fold query.
            let reachable = spec.extensions.iter().any(|ext| {
                registry
                    .name_for_ext(ext)
                    .is_some_and(|resolved| builtin_folds(resolved).is_some())
            });
            if !reachable {
                let stolen: Vec<_> = spec
                    .extensions
                    .iter()
                    .map(|e| (e.clone(), registry.name_for_ext(e).unwrap_or("<none>")))
                    .collect();
                dead.push(format!("{name}: {stolen:?}"));
            }
        }
        assert!(
            dead.is_empty(),
            "bundled fold queries unreachable from any extension \
             (ext -> the language the registry actually resolves it to): {dead:?}"
        );
    }

    /// Verify that the bundled rust folds.scm compiles against the tree-sitter
    /// Rust language grammar and that a simple multi-line `fn` yields at least
    /// one fold range. Requires the tree-sitter-rust grammar to be available
    /// at runtime (network + compiler on first run). Gated `#[ignore]` like
    /// every other grammar-loading test in the workspace — the plain
    /// `--workspace` CI run excludes it; the "Grammar tests" step of CI's
    /// per-OS check jobs runs it via `cargo nextest run --run-ignored only`.
    #[test]
    #[ignore = "network + compiler: clones tree-sitter-rust then builds it"]
    fn rust_fold_query_extracts_fn_range() {
        use crate::runtime::{
            GrammarLoader,
            GrammarRegistry,
        };
        use std::sync::Arc;

        // This test mirrors the end-to-end grammar load pattern.
        let registry = GrammarRegistry::embedded().expect("embedded registry");
        let loader = GrammarLoader::user_default(registry.meta()).expect("user loader");
        let spec = registry.by_name("rust").expect("rust in manifest");
        let grammar = Arc::new(
            crate::runtime::Grammar::load("rust", spec, &loader, registry.meta())
                .expect("load rust grammar"),
        );

        // A multi-line Rust function — should yield a fold over rows 0..=3.
        let source = b"fn hello() {\n    let x = 1;\n    x\n}\n";
        let mut parser = tree_sitter::Parser::new();
        parser
            .set_language(grammar.language())
            .expect("set language");
        let tree = parser.parse(source, None).expect("parse");

        let ranges = extract_fold_ranges(&tree, &grammar, source);
        // The `fn hello()` block spans rows 0..=3 (inclusive).
        // There may also be a (block) child match — we check that at least one
        // range covers (0, 3).
        assert!(
            ranges.iter().any(|&(s, e)| s == 0 && e == 3),
            "expected fold (0, 3) for a 4-line fn, got: {ranges:?}"
        );
    }

    /// Idempotency: calling extract_fold_ranges twice on the same tree must
    /// produce the same result (no global mutation, no state leakage).
    #[test]
    #[ignore = "network + compiler: clones tree-sitter-rust then builds it"]
    fn rust_fold_extraction_is_idempotent() {
        use crate::runtime::{
            GrammarLoader,
            GrammarRegistry,
        };
        use std::sync::Arc;

        let registry = GrammarRegistry::embedded().expect("embedded registry");
        let loader = GrammarLoader::user_default(registry.meta()).expect("user loader");
        let spec = registry.by_name("rust").expect("rust in manifest");
        let grammar = Arc::new(
            crate::runtime::Grammar::load("rust", spec, &loader, registry.meta())
                .expect("load rust grammar"),
        );

        let source = b"fn a() {\n    1\n}\nfn b() {\n    2\n}\n";
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(grammar.language()).unwrap();
        let tree = parser.parse(source, None).unwrap();

        let r1 = extract_fold_ranges(&tree, &grammar, source);
        let r2 = extract_fold_ranges(&tree, &grammar, source);
        assert_eq!(r1, r2, "fold extraction must be idempotent");
    }

    /// Every bundled `folds.scm` MUST compile against its real grammar.
    ///
    /// `tree_sitter::Query::new` is all-or-nothing: a single invalid node type
    /// fails the ENTIRE query, silently disabling folds for that language (this
    /// is the `type_alias` bug that shipped once). `get_or_compile` swallows the
    /// error and returns `None`, so the only way to catch a bad query is to
    /// compile it against the real grammar — which needs network + a C compiler.
    /// Runs in CI's "Grammar tests" step via `--run-ignored only`.
    #[test]
    #[ignore = "network + compiler: clones each grammar then builds it"]
    fn all_bundled_fold_queries_compile() {
        use crate::runtime::{
            GrammarLoader,
            GrammarRegistry,
        };

        let langs = [
            "rust",
            "python",
            "javascript",
            "typescript",
            "go",
            "c",
            "cpp",
            "json",
            "bash",
            "lua",
            "java",
            "html",
            "css",
            "scss",
            "yaml",
            "toml",
            "ruby",
            "php",
            "c_sharp",
            // The name `.cs` actually resolves to — see
            // `every_bundled_fold_query_is_reachable_by_extension`.
            "c-sharp",
            "markdown",
        ];

        let registry = GrammarRegistry::embedded().expect("embedded registry");
        let loader = GrammarLoader::user_default(registry.meta()).expect("user loader");

        for lang in langs {
            let src =
                builtin_folds(lang).unwrap_or_else(|| panic!("builtin_folds missing for `{lang}`"));
            let spec = registry
                .by_name(lang)
                .unwrap_or_else(|| panic!("`{lang}` not in manifest"));
            // Grammar load clones + compiles over the network; CI runners flake
            // on the git fetch (shared-cache races, transient "os error 2"). That
            // is an infra failure, NOT a query bug — skip the grammar rather than
            // red the build. The query-correctness assertion below still runs for
            // every grammar that DID load, which is the point: catch an invalid
            // node type (the `type_alias` class of bug).
            let grammar = match crate::runtime::Grammar::load(lang, spec, &loader, registry.meta())
            {
                Ok(g) => g,
                Err(e) => {
                    eprintln!("skip `{lang}` — grammar load failed (infra, not query): {e}");
                    continue;
                }
            };
            // The real assertion: the query compiles. A bad node type errors here.
            let q = tree_sitter::Query::new(grammar.language(), src);
            assert!(
                q.is_ok(),
                "folds/{lang}.scm failed to compile: {:?}",
                q.err()
            );
            // And it actually defines a @fold capture.
            let q = q.unwrap();
            assert!(
                q.capture_names().contains(&"fold"),
                "folds/{lang}.scm has no @fold capture"
            );
        }
    }
}
