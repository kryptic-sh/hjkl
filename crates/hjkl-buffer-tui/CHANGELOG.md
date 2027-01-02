# Changelog

All notable changes to this project will be documented in this file. The format
is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/). This
project adheres to [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Fixed

- Control characters in hints, blame titles, conceals, signs and listchars are
  shown as symbols.

## [0.46.0] - 2026-11-13

### Changed

- ratatui without its default features (`std`, `layout-cache` and
  `underline-color` only): crossterm is no longer in the dependency tree.

## [0.41.0] - 2026-08-04

### Fixed

- A Visual-block selection over a line with a tab or a wide character paints the
  screen columns the block covers, through `Selection::row_span_on`, instead of
  the same character columns on every row.
- The `cursorcolumn` bar lands on the cursor's cell on lines with CJK, emoji or
  combining marks. It routes through `hjkl_buffer::char_col_to_visual_col`,
  which now measures with `unicode-width` like `paint_row` does; previously the
  two disagreed by one cell per wide char.

## [0.40.0] - 2026-08-01

### Breaking

- `BufferView` gained a required `cursor_column: Option<usize>` field. It is the
  counterpart of `cursor_line_row`: a host with per-window cursors must pass the
  window's column, because `BufferView.buffer` is the shared buffer whose cursor
  is a different object. `None` keeps the old behaviour (read the buffer's own
  cursor), which is correct for a single-cursor host.

### Fixed

- `cursorcolumn` painted column 0 rather than the cursor's column, for any host
  whose real cursor lives outside `BufferView.buffer` — see the new field above.
  The pass also used the cursor's CHAR column directly as a screen offset, so a
  tab earlier in the line shifted the bar one cell left per tab; it now goes
  through `char_col_to_visual_col`, the same expansion `paint_row` applies.

### Security

- Control characters in rendered buffer text are neutralized: C0/C1 controls and
  DEL now map to visible single-width glyphs (the Unicode Control Pictures
  block) instead of being written to the terminal verbatim. Previously a file
  containing raw escape sequences (OSC 52 clipboard writes, title spoofing, and
  other terminal control) could act on the host terminal merely by being
  displayed. The replacement glyphs are single-width, matching the width already
  assigned to control characters, so no column or cursor math changes.

## [0.25.0] - 2026-05-18

### Added

- Initial release. Extracted from `hjkl-buffer` 0.25.0 (the ratatui Widget impl
  previously lived behind `hjkl-buffer`'s `ratatui` feature gate, dropped as
  part of #162).

[Unreleased]: https://github.com/kryptic-sh/hjkl/compare/v0.50.1...HEAD
[0.46.0]: https://github.com/kryptic-sh/hjkl/compare/v0.41.0...v0.46.0
[0.41.0]: https://github.com/kryptic-sh/hjkl/compare/v0.40.0...v0.41.0
[0.40.0]: https://github.com/kryptic-sh/hjkl/compare/v0.25.0...v0.40.0
[0.25.0]: https://github.com/kryptic-sh/hjkl-buffer-tui/releases/tag/v0.25.0
