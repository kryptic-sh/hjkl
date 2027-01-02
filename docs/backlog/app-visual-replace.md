# Visual `r` in the app replaces at the cursor, not the selection

2027-01-02

`r` in a Visual mode is bound to `BeginPendingReplace`, and the app commits it
with `replace_char_at`, which replaces `count` characters from the cursor
whatever the mode. The engine's `handle_replace` calls `visual_replace_char` or
`replace_block_char` instead. Read from `commit_pending_cmd`, not run.

To fix: make the same choice by mode in the app's commit, or leave Visual `r` to
the engine.
