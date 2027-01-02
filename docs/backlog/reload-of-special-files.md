# A reload can block on a pipe

2027-01-02

Read from the code, not run. `checktime_slot` reloads a clean buffer when the
time of its file moved, whatever kind of file it is. Opening a FIFO without a
writer blocks, and this is the main thread. So a pipe that is touched or written
again after it was opened, or a regular file that a pipe replaces, can freeze
the editor.

To fix: reload only a regular file by itself, and say so for anything else.
