# Saving no longer guarantees a settled tree

2026-12-30

`do_save` (`app/ex_dispatch/write.rs`) is `pub(crate)` and called directly by
`app/tests/misc.rs`, so the stale-tree protection that used to sit in the save
path now depends on the caller being inside `dispatch_ex` (which settles). A
direct caller that saves after a format-on-save change would draw against a
stale tree.

Fix: make it private to the seam or document the `settle()` obligation on it and
give the tests a path that settles.
