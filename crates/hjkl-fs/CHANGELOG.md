# Changelog

All notable changes to `hjkl-fs` are documented here.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and
this project adheres to
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.49.0] - 2026-12-27

### Fixed

- `move_atomic` across filesystems keeps each file's modification time, as a
  move within one does.

## [0.45.0] - 2026-11-04

### Added

- `process::pid_liveness(pid) -> Option<bool>` — the one per-platform answer to
  "is the process that wrote this record still running", now shared by the swap
  files' `writer_pid` and the config write-lock instead of being re-derived per
  crate. `None` means the platform has no probe and must never be read as dead.

### Fixed

- **The parent-directory `fsync` is no longer silently skipped on Windows.**
  `sync_parent` opened the directory with `File::open`, which Windows refuses
  without `FILE_FLAG_BACKUP_SEMANTICS`, and the failure was discarded — so
  rename durability for saves, swap files, undofiles and trash was never
  attempted there. It stays best-effort (a filesystem may refuse `fsync` on a
  directory), but the attempt now happens.

## [0.41.0] - 2026-08-04

### Added

- `project` — one definition of "which files are part of this project", so the
  explorer tree, the fuzzy file picker, the fuzzy grep picker and `:grep` stop
  each deciding for themselves. The policy is everything git would show you,
  plus dotfiles, minus `.git`: ignore-file rules honoured (`.gitignore`,
  `.ignore`, `.git/info/exclude`, the global excludesfile, and the ones in
  parent directories), hidden files listed and searched, `.git` always pruned.
  `walk_builder` serves in-process walkers, `list_dir` the lazy one-level
  listing a tree view needs, and `RG_IGNORE_ARGS` spells the same rules for
  callers that shell out to ripgrep — a test asserts the two select the same
  files rather than leaving it to a comment. Adds an `ignore` dependency, the
  crate ripgrep itself is built on.

## [0.40.0] - 2026-08-01

### Added

- `is_safe_component` — the single-path-component guard (rejects separators,
  `.`/`..`, and absolute/root prefixes) that `hjkl-anvil` and `hjkl-bonsai` each
  carried privately. Re-exported flat from the crate root alongside
  `resolve_under`.

## [0.37.0] - 2026-07-26

### Added

- `open`: `owner_only_options` / `owner_only_options_no_follow` — owner-only
  (`0600`) handles for append and streaming callers. The crate's three private
  `0600` sites now share one definition.
- `path`: `canonicalize_nearest` / `resolve_under` — confinement that an
  unresolved `..` cannot defeat, working on paths that do not exist yet. Dot
  segments are resolved even when the platform's parser classifies them as
  ordinary components, which is the case inside Windows verbatim (`\\?\`) paths.
- `dir`: `copy_dir_atomic` (staged, then swapped), `move_atomic` (rename, with a
  copy-then-delete fallback across filesystems that verifies before removing the
  source) and `remove_path_all` (unlinks a symlink rather than deleting through
  it).
- `identity`: `guard_not_swapped` — proves an open handle is still the object a
  path names, covering swaps `O_NOFOLLOW` cannot see — and `hardlink_count`.
  Windows reads both from one `GetFileInformationByHandle` call, which adds a
  Windows-only `windows-sys` dependency.

## [0.36.0] - 2026-07-26

### Added

- Initial release: the single seam for hjkl's disk I/O.
- `atomic` — temp → fsync → rename → fsync-parent writes, with `WriteOptions`
  presets for hjkl state (`0600`, always atomic) and user documents (mode
  preserved, non-atomic fallback permitted), plus `probe_writable_nofollow` for
  the `O_NOFOLLOW` write-permission check.
- `lock` — cross-process locking via `std::fs::File::lock` (Rust 1.89+) layered
  over an in-process path-keyed wait set, so concurrent hjkl instances _and_
  threads serialize. `with_lock_exclusive` spans a whole read-modify-write.
- `read` — capped reads (`read_capped`, `read_to_string_capped`) with presets
  for swap headers, undo history, buffer bodies, LSP messages and stdin.
- `dirs` — XDG paths threaded through `hjkl-xdg`, plus `ensure_private_dir` and
  the `private_cache_subdir` / `private_state_subdir` helpers.

[Unreleased]: https://github.com/kryptic-sh/hjkl/compare/v0.49.0...HEAD
[0.49.0]: https://github.com/kryptic-sh/hjkl/compare/v0.48.0...v0.49.0
