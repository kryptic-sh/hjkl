# Swap files have no single owner

2026-12-26

A slot's swap path is claimed in memory and written at the next idle, and each
save, rename and exit decides for itself what to do with it.

- Two sessions: A saves under a name (or with a plain `:w`), B opens the file
  before A goes idle, gets no "already open" warning and edits. When A quits,
  B's swap is deleted (run). `--nvim-api` never writes swaps while idle, so
  there the gap lasts the whole session.
- After `:w {name}` or `:saveas` a buffer keeps its old swap: a scratch one
  recovers as `[No Name]`, not under the file's name. The same holds for a
  modified buffer kept with `q` at the recovery prompt, and `:recover` then
  offers the buffer's own swap, not the declined one.
- Two buffers saved under one name claim the same swap (read).
- `:file {name}` on an empty unnamed buffer: no swap until it is saved (read).
- A swap whose text equals the file is still offered: only times are compared.
- A save keeps a swap whose recovery is unanswered, but the file is then newer
  than it, so the next open takes it for stale and deletes it (read,
  `check_recovery_locked`).
- A swap write that fails, as in an unwritable swap directory, stays pending and
  keeps the event loop busy (read).
- Recovering an unnamed buffer deletes its old swap at once and writes the new
  one at the next idle: a second crash in between loses the text (read).
- Emptying an unsaved buffer leaves its old text in the scratch swap (read).
- The recovery prompt doesn't name its file, which matters when the first one
  offered isn't the focused buffer.
- In `--nvim-api` nobody can answer a pending recovery.

Give the swap one owner type: a claim writes the file at once, under its lock,
after checking that nobody else holds it; a save, a rename and an exit go
through it, and no unanswered recovery is ever removed. A takeover on save was
tried and taken out again because it claimed only in memory.
