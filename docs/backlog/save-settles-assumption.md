# Saving no longer guarantees a settled tree

2026-12-30

`do_save` and `save_slot` (`app/ex_dispatch.rs`) are `pub(crate)` and called
directly by several tests, so the stale-tree protection that used to sit in the
save path now depends on the caller being inside `dispatch_ex` (which settles).
A direct caller that saves after a format-on-save change would draw against a
stale tree.

Fix: make them private to the seam (the plan's C5) or document the `settle()`
obligation on them and give the tests a path that settles.
