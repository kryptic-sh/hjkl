# Grammar loading does not recover

2026-08-02

- A failed load is never retried: `SyntaxLayer::poll_pending_loads` drops it, so
  one transient failure leaves plain text until the file is reopened. This one
  needs a decision; the rest do not.
- A grammar installed before the query sanitiser was removed keeps its stripped
  `.scm` until its pinned revision moves (`is_user_install_fresh` compares
  revisions and ABI only). No back-compat before 1.0 argues for leaving it.
- `QuerySourceCache::resolve_highlights` uses a pid-suffixed staging file with
  no lock; it is safe only because its callers hold the per-grammar install
  lock.
- `publish_path` returns `Ok` when the rename fails and the destination exists,
  so on Windows a grammar DLL another instance has loaded stays at the old
  revision with no error (read, not run).

Options for the failed load: retry automatically, or show a message that says to
`:e`.

Recommendation (not an answer): the message: an automatic retry needs a rule for
a permanently broken manifest entry, and reopening the file already retries.
