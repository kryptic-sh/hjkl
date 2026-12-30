# Tests and settings that check nothing

2026-12-23

- Assertions through a `content()` helper that appends a newline can hide a lost
  terminator; which ones do was not audited (see [testing](../testing.md)).
