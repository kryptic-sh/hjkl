# Scratch reset leaves the settle generations behind

2026-12-30

`reset_slot_to_scratch` (`app/buffer_ops.rs`) replaces `slot.view` with a fresh
`View` (generations back at zero) but keeps `settled_gen`, `settled_fold_gen`
and `last_lsp_dirty_gen` from the old buffer. Today this costs one spurious
settle; in principle a generation collision could skip a real edit's settle or
LSP notify.

Fix: reset the three fields when the view is replaced, and assert it in the
existing scratch reset test.
