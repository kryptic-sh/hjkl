# Changelog

All notable changes to this project will be documented in this file. The format
is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/). This
project adheres to [Semantic Versioning](https://semver.org/) once it reaches
0.1.0; the 0.0.x series is a churn phase where breaking changes may land on
patch bumps.

## [Unreleased]

### Added

- `:saveas!` / `:sav!`.
- `expand_command_args`: `expand_args` for the argument of a named command,
  where `:read` keeps a file name that starts with `!` a file (`./!…`).
- `fits_command_line`: whether a name can be put on an ex line.

### Changed (BREAKING)

- `ExEffect::SaveAndRename` has a new field, `force`: `true` for `:saveas!`. A
  host must refuse to replace another existing file when it is `false`.

### Fixed

- `:read` file completions that start with `!` are offered as `./!…`.
- Names that hold `|` or a line break are no longer offered as completions.

## [0.50.1] - 2026-12-31

### Added

- `Needs`, `needs_of`, `read_needs`, `shell_filter_needs`,
  `SHELL_COMMANDS_DISABLED`: the builtins declare whether they need a shell or a
  modifiable buffer, and `try_dispatch` refuses before running a handler whose
  need is not met (same error text as the old per-handler guards).
- `BarRule`, `bar_rule` and `split_commands`: a vim-style `|` splitter for a
  command line, with the rest-taking commands (`!`, `global`, `normal`,
  `read !`, `substitute`'s delimited argument, …) kept whole.
- `ExpandRule` and `expand_rule`: which commands expand `%`/`#`/`<cword>` in
  their arguments (default `None`; file, shell and quickfix-file commands
  `Args`). `split_name_args` is re-exported for callers that need the same word
  boundary.

### Fixed

- `:undo` and `:redo` refuse on a `nomodifiable` buffer and in the blame view,
  as vim refuses them (`:earlier`/`:later` still travel on `nomodifiable` and
  refuse only in blame).

## [0.50.0] - 2026-12-30

### Added

- `ResolvedCommand`, `complete_with_lookup` and
  `complete_command_meta_with_lookup`: completion through a caller-supplied
  lookup. `complete` and `complete_command_meta` now delegate to them and keep
  their signatures.

## [0.49.0] - 2026-12-27

### Changed (BREAKING)

- `ExEffect::Save` is now `Save { force }`, and `ExEffect::SaveAs(path)` is now
  `SaveAs { path, force }`: `force` carries the `!` to the host.

### Fixed

- `:wall!`, `:wa!`, `:write!` and `:w!` are registered; `:w!`, `:w!path` and
  `:%w!` answered E492.
- `:xi` and `:xit` resolve, as `:x`.
- `:wqal` and `:xal` resolve, as `:wqall` and `:xall`.

### Security

- `:r` caps the size of the file it reads while the confined filesystem policy
  is active.

## [0.45.0] - 2026-11-04

### Fixed

- `~` in path completion and a bare `:cd` fall back to the profile directory
  when `HOME` is unset, as it normally is on Windows; `~` expanded to nothing
  and `:cd` went to `.`. Path completion also splits on `\` and expands `~\` on
  Windows.
- `%:p` on Windows is a plain absolute path (`C:\…`), not the verbatim
  `\\?\C:\…` form `canonicalize` returns there, which cmd.exe and many tools
  reject.
- `<cfile>` takes `\` and the drive `:` on Windows, as vim's Windows `isfname`
  does, so `C:\src\main.rs` is one filename rather than its last fragment.
- `:!cmd`, `:[range]!cmd` and `:r !cmd` run through cmd.exe on Windows instead
  of a hardcoded `sh -c`, which does not exist on a stock Windows `PATH`, so
  every shell-out failed with "program not found".
- `:[range]!cmd` no longer leaves a `\r` on each replaced row when the tool
  emits CRLF (everything run through cmd.exe) into LF rows; CRLF rows keep their
  CR. A filter that prints nothing now deletes the range, as in vim, instead of
  leaving one blank row.

## [0.40.0] - 2026-08-01

### Fixed

- Parsing a `'<mark>` range address no longer panics on a multibyte mark
  character (e.g. `:'é`); the address is sliced at the mark's real byte boundary
  instead of a hard-coded 2-byte offset.

## [0.5.1] - 2026-05-18

### Fixed

- `global.rs` and `builtins.rs` callers updated to use `unwrap_or_default()`
  instead of `unwrap_or("")` and to pass `&line` where `&str` is required after
  `Buffer::line` changed to return `Option<String>` in hjkl-buffer 0.8.1.

## [0.5.0] - 2026-05-17

## [0.4.1] - 2026-05-17

### Added

- Backfilled 58 unit tests across `builtins.rs` handlers (#107): quit, quit!,
  write, wall, edit, edit!, bdelete, bdelete!, bwipeout, bwipeout!, wq, wq!,
  wqall, qall, qall!, nohlsearch, undo, redo, registers, marks, jumps, changes,
  delete, sort (all flags), substitute (simple, /g, /i, range, bad-pattern),
  read (file, missing file, `!cmd` success, nonzero exit, stderr, empty cmd),
  set (smoke), and `register_builtins` registry smoke.

## [0.4.0] - 2026-05-17

### Changed

- Bumped pinned `hjkl-engine` `0.10` → `0.11` (#99 cascade).

## [0.3.0] - 2026-05-17

### Changed

- Bumped pinned `hjkl-engine` `0.9` → `0.10` (#96 cascade).

## [0.2.1] - 2026-05-17

### Removed

- Dropped unused `thiserror` dep (flagged by `cargo machete`; no public API
  change).

## [0.2.0] - 2026-05-16

### Changed

- Bumped hjkl-engine dep 0.8 → 0.9 and hjkl-buffer 0.6 → 0.7. No ex-cmd public
  API changes; bump required because 0.x caret-minor pins are
  semver-incompatible.

## [0.1.0] - 2026-05-15

### Added

- Initial release. Extracted from the umbrella `kryptic-sh/hjkl` repository as
  part of the Phase 1–8 ex-command extraction arc.
- `Registry<H>` / `HostRegistry<Ctx>` extensible command registries with
  canonical names, aliases, and `ArgKind` metadata.
- `try_dispatch` resolving a command string against the editor registry and
  returning an `ExEffect`.
- `complete` / `complete_arg` Tab-completion engine dispatching to path,
  setting, buffer, register, and mark completion based on declared `ArgKind`.
- `all_setting_names()` flat list of `:set` option names + aliases for host
  completion sources.
- `parse_range` Vim-compatible line-range parser (`%`, `.`, `$`, `'a`, …).
- Built-in handlers for `:w[rite]`, `:wq`, `:q[uit]`, `:e[dit]`, `:r[ead]`,
  `:b[uffer]`, `:bd[elete]`, `:bw[ipeout]`, `:s[ubstitute]`, `:g[lobal]`,
  `:v[global]`, `:set`, `:nohlsearch`, `:noh`, `:reg[isters]`, `:marks`,
  `:delm[arks]`, `:cd`, `:pwd`, `:fold*`, `:%`, `:#`, `:<cword>` expansion +
  filename modifiers.

[Unreleased]: https://github.com/kryptic-sh/hjkl/compare/v0.50.1...HEAD
[0.50.1]: https://github.com/kryptic-sh/hjkl/compare/v0.50.0...v0.50.1
[0.50.0]: https://github.com/kryptic-sh/hjkl/compare/v0.49.0...v0.50.0
[0.49.0]: https://github.com/kryptic-sh/hjkl/compare/v0.48.0...v0.49.0
[0.45.0]: https://github.com/kryptic-sh/hjkl/compare/v0.40.0...v0.45.0
[0.40.0]: https://github.com/kryptic-sh/hjkl/compare/v0.5.1...v0.40.0
[0.5.1]: https://github.com/kryptic-sh/hjkl-ex/compare/v0.5.0...v0.5.1
[0.5.0]: https://github.com/kryptic-sh/hjkl-ex/compare/v0.4.1...v0.5.0
[0.4.1]: https://github.com/kryptic-sh/hjkl-ex/compare/v0.4.0...v0.4.1
[0.4.0]: https://github.com/kryptic-sh/hjkl-ex/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/kryptic-sh/hjkl-ex/compare/v0.2.1...v0.3.0
[0.2.1]: https://github.com/kryptic-sh/hjkl-ex/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/kryptic-sh/hjkl-ex/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/kryptic-sh/hjkl-ex/releases/tag/v0.1.0
