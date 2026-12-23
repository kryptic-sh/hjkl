# Tests and settings that check nothing

2026-12-23

- `format_status_line`, `format_status_line_full` and `format_write_message`
  (`apps/hjkl/src/render.rs`) are `#[cfg(test)]` copies; the `status_line_*`
  tests call them, not the real status bar.
- The PTY harness sets `HJKL_LOG=off`, which nothing reads (`init_tracing` reads
  `RUST_LOG`).
- `tests/wayland_sway.rs` skips when `sway` is missing, and no workflow installs
  it, so no CI run exercises a real compositor.
- Assertions through a `content()` helper that appends a newline can hide a lost
  terminator; which ones do was not audited (see [testing](../testing.md)).
