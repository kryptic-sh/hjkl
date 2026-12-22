# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.47.0] - 2026-12-12

### Added

- `MdTheme::code_span_bg` (set with `with_code_span_bg`): an inline code span is
  then painted on that background in `code_span` instead of being drawn in
  reverse video. Leaving it `None` keeps the previous reverse-video look.

## [0.46.0] - 2026-11-13

### Changed

- ratatui without its default features (`std`, `layout-cache` and
  `underline-color` only): crossterm is no longer in the dependency tree.

## [0.45.0] - 2026-11-04

### Added

- Added changelog.

[Unreleased]: https://github.com/kryptic-sh/hjkl/compare/v0.48.0...HEAD
[0.47.0]: https://github.com/kryptic-sh/hjkl/compare/v0.46.0...v0.47.0
[0.46.0]: https://github.com/kryptic-sh/hjkl/compare/v0.45.0...v0.46.0
[0.45.0]: https://github.com/kryptic-sh/hjkl/releases/tag/v0.45.0
[unreleased]: https://github.com/kryptic-sh/hjkl/compare/v0.40.0...HEAD
