# `-n` recovers a scratch buffer and deletes its only copy

2027-01-02

With `-n`, startup still runs the orphan scan: `finish_opening` calls
`recover_orphan_scratch_buffers` whether or not swap files are disabled.
`recover_one_orphan_locked` then opens the text in an unnamed buffer and, since
`swapfile_enabled` is off, removes the old swap without writing a new one. The
text is only in memory, so another crash loses it, which the function's own doc
says cannot happen. Found by reading the code; not reproduced.

Fix: either leave orphan swaps alone under `-n` (skip the scan), or recover the
text and keep the old swap until the buffer is saved or discarded. Check what
neovim does with `-n` first. Needs a test that recovers with swap files disabled
and finds the text still on disk.
