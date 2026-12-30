# What `:lopen` and the diagnostics picker should be named

2026-12-30

`docs/plan/command-seam.md` C4 merges the dispatch arms and both registries into
one table and makes each location-list command mean what vim means by it. Today
`lnext`, `lprev`, `lfirst`, `llast` and `lopen` are host commands that walk LSP
diagnostics or open the diagnostics picker, while `:lgrep` fills the location
list — so after `:lgrep`, `:lnext` moves through diagnostics and `:lprev`
through the location list (the C4 known bug).

Under vim semantics `:lopen` opens the location list, and `open_diag_picker`
(`ex_dispatch.rs`) then has no ex-command entry point at all: its only caller is
the host `:lopen` (plus tests).

Options:

1. Drop `open_diag_picker` and its tests (`apps/hjkl/src/app/tests/lsp.rs`
   around `:972` and `:999`); diagnostics stay reachable with `]d`/`[d` and
   `:lopen` on a list filled by `:ldiagnostics`.
2. Keep the picker under a new hjkl-only command name that the table declares
   (propose the name; it must not shadow a vim command or its abbreviation).
3. Leave `:lopen` opening the picker and give the location-list open another
   name (breaks vim parity — not recommended).

C4a (the table and the string arms) does not depend on this answer; C4b does.
