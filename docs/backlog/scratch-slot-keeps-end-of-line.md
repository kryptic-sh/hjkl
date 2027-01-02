# An emptied last buffer keeps the old file's end-of-line state

2027-01-02

Found by reading. `reset_slot_to_scratch` (`apps/hjkl/src/app/buffer_ops.rs`)
resets the slot's other file state but not `eol`, so a scratch buffer that
replaces a `noendofline` file is saved by that file's rule. Fix: reset `eol` to
its default there, with a test that saves the scratch text.
