# YAML `run:` blocks are not folded or highlighted

2026-08-02

`tree-sitter-yaml` ships no `injections.scm`, so a workflow's `run: |` script
gets no bash highlighting and no folds: on `ci.yml`, hjkl has 152 folds where
neovim has 173 (2026-08-03). `GrammarLoader::build_and_install` takes injections
only from the grammar's own repository, on purpose.

Options: bundle injection queries the way `folds.scm` is bundled, falling back
to them when a grammar ships none (changes highlighting too); or keep the gap.

The old entry called predicate evaluation a blocker, and that is wrong for the
text predicates: tree-sitter 0.27's `QueryCursor::matches`, which
`injection_regions` uses, applies `#eq?`, `#match?` and `#any-of?` itself, so
nvim-treesitter's `run:` gate would work. Only nvim's own predicates
(`#lua-match?` and the like) are not applied.

Recommendation (not an answer): bundle them: the query matching already applies
the predicates the `run:` gate needs, and `folds.scm` is bundled the same way
(`builtin_folds`).
