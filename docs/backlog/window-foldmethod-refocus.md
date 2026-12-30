# Per-window `foldmethod` re-derives shared folds on focus

2026-12-30

The fold memo is per slot but `'foldmethod'` is window-local. With two windows
on one buffer set to different fold methods, focusing each window re-runs the
fold pass for its method and overwrites the shared buffer's folds. Check what
vim does with a window-local foldmethod on a shared buffer, then decide whether
the memo belongs to the window or the buffer's folds are allowed to follow the
focused window.
