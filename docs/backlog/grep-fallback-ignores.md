# Without ripgrep, `:grep` searches ignored files

2026-08-03

The `grep` and `findstr` backends have no notion of ignore files, so they search
what the explorer and pickers skip (`findstr` also searches `.git`). Fixing it
means listing files with `hjkl_fs::project::walk_builder` and passing them to
the backend, which is bounded by argv length and awkward for live grep.
