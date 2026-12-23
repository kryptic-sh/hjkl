# File, watcher and install I/O: fragile spots

2026-08-10

- `hjkl-config` reads config files without a size cap.
- `hjkl-fs` `release_in_process` does not check the releasing thread, so a
  `FileLock` moved across threads can release the claim twice; the
  shared-to-exclusive upgrade is only `debug_assert`ed.
- `hjkl-fs-watch` pairs a `RenameTo` with the latest pending `RenameFrom`, so
  interleaved renames can mispair (not on Linux).
- `hjkl-lsp` never reaps the pending entry of an unanswered request.
- Anvil: a tool named `foo.bak` would collide with `foo`'s backup path (only
  through the public API).
- `hjkl-fs-watch` `upsert` lets a later touch of the old name overwrite a
  pending rename (within its best-effort contract).
- An Anvil install with no pinned or recorded hash trusts the first download: it
  extracts it (up to 2 GiB), and the installed server is then run.
