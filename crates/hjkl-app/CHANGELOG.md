# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- `git::stash_apply` and `git::stash_drop`, which run `git stash`.

### Changed (BREAKING)

- `AppAction::StashApply`, `StashPop` and `StashDrop` carry the stash's commit
  id (`git2::Oid`) instead of its index, which names another stash once the list
  has changed. The app looks the index up just before acting.
- `git::stage_hunk`, `unstage_hunk` and `revert_hunk` refuse a hunk that is not
  UTF-8 or contains U+FFFD with the new `HunkApplyError::NotUtf8`.

### Fixed

- The `git` functions no longer act on the repository `GIT_DIR` or
  `GIT_INDEX_FILE` names instead of the one of the path. The ref and object
  storage variables of newer git and `GIT_ATTR_SOURCE` are ignored too.
- `git::stage_path`, `unstage_path` and `discard_path` act only on the file or
  directory named, whatever characters its name has, and refuse an empty path.
- `git::stage_hunk`, `unstage_hunk` and `revert_hunk` work on a file with any
  name.
- The git status preview shows the diff of the selected file only.
- `git::commit_edit_path` keeps a directory name that is not UTF-8.

## [0.48.0] - 2026-12-23

### Changed (BREAKING)

- `EditorConfig` has the new public field `glyph_mode` (`"auto"`, `"unicode"` or
  `"ascii"`, default `"auto"`), so code that builds it with a struct literal
  must set it. The bundled `config.toml` has `glyph_mode = "auto"` in its
  `[editor]` table, and the `hjkl` binary reads it for its ASCII glyph mode.

## [0.45.0] - 2026-11-04

### Changed (BREAKING)

- `git::explorer_key_for(path)` is now `explorer_key_for(path, root)`: the key
  is spelled like the explorer root it will be looked up under, the same way
  `explorer_status_map(root)` now spells its keys.

### Fixed

- `git::explorer_status_map` keys are spelled like `root` instead of like git2's
  workdir. On Windows a cwd with an 8.3 short-name component
  (`C:\Users\RUNNER~1`, common under `%TEMP%`) or in different letter case never
  matched the explorer's node paths, so every file showed no git status and a
  deleted tracked file vanished instead of staying listed as deleted.

### Changed

- The bundled config's `formatoptions` is `"tro"`, so typed text wraps at
  `textwidth` (79) by default.
- The explorer, the fuzzy file picker, the fuzzy grep picker and `:grep` all
  select files through `hjkl_fs::project`, so what the tree shows is what the
  pickers find and what `:grep` searches. In practice that means dotfiles are
  now listed AND searchable (the picker skipped them, ripgrep skipped them),
  gitignored paths stay out of all four, and `.git` is excluded everywhere. The
  explorer's `H` and `I` keys stay as session overrides on that policy rather
  than a second copy of it. `:grep`'s `grep` fallback gains
  `--exclude-dir=.git`; it cannot read gitignore rules at all.
- `explorer.open` is a startup preference rather than a mirror of the live dock.
  Toggling the explorer (`<leader>e`, `<C-w>c` on it) no longer writes the key,
  so a toggle late in a session can no longer overwrite a value the user set
  deliberately. `:set explorer.open=true` / `=false` is now the only writer; it
  applies the value immediately and persists it, and `:set explorer.open?`
  reports it.

### Added

- Added changelog.

### Fixed

- Hunk stage, unstage and revert build the `git apply` patch with `/` in the
  file path. The path came from a native relative path, `src\main.rs` on
  Windows, which `git apply` takes literally, so any file in a subdirectory
  failed there.

[Unreleased]: https://github.com/kryptic-sh/hjkl/compare/v0.50.1...HEAD
[0.48.0]: https://github.com/kryptic-sh/hjkl/compare/v0.45.0...v0.48.0
[0.45.0]: https://github.com/kryptic-sh/hjkl/releases/tag/v0.45.0
[unreleased]: https://github.com/kryptic-sh/hjkl/compare/v0.40.0...HEAD
