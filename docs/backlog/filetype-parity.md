# Filetype detection differs from neovim

2026-08-18

Each needs a decision:

- **Pattern-based filename detection.** nvim 0.12.4 has 124 literal-string
  pattern rows for grammars hjkl has. Supporting them needs a pattern engine, so
  `regex` as a new dependency of `hjkl-lang`; a hand-written Lua-pattern matcher
  would be the wrong layer.
- **Extensions owned by another grammar:** `cshtml`, `csproj`, `cu`, `cuh`,
  `directory`, `fsproj`, `gpr`, `hdl`, `ino`, `mli`, `pde`, `ql`, `qll`, `sl`,
  `vbproj`, `wast`, `zed`. Some of hjkl's owners are the more specific grammar.
  Is visible filetype parity or the current grammar the contract?
- **zsh, csh and tcsh** keep their names but use the bash grammar and server.
  Exact highlighting needs pinned grammars for them.
- **Hashbang languages with no grammar:** Raku, Expect, Pike, bc, sed, WML,
  CFEngine, RouterOS, Icon, Rexx, execline, bpftrace.

Options: for each, match neovim or leave it as it is.

Recommendation (not an answer): add `regex` to `hjkl-lang` (already in its build
through `hjkl-bonsai`), keep the current grammar names, and leave new shell and
hashbang grammars until a file type is asked for.
