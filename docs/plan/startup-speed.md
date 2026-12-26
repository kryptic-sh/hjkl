# Startup speed

Asked by the owner on 2026-12-26: once the refactor ([its plan](./refactor.md))
is done, make sure hjkl starts fast enough to feel instant. The budget is 300 ms
at the longest, then 100 ms. Nothing is measured yet, so this plan starts with
numbers and names no culprit.

## Phases

1. **Measure.** Time from exec to the first drawn frame, and to the first key
   handled, on a release build under `gatr perf`, with the load recorded. Cases:
   no file, a small source file, a very large file, a directory with a big tree,
   a cold and a warm file cache, a config with every feature on, and a file
   whose grammar is installed. nvim with no config on the same machine is the
   yardstick. Where the time goes comes from spans around the steps of `main`
   and `App` construction, not from guesses.
2. **Reach 300 ms.** The owner's budget (2026-12-26) is a ceiling, not an
   average: the slowest measured case takes at most 300 ms from exec to the
   first drawn frame. A case that cannot meet it is reported to the owner, not
   dropped from the list.
3. **Then reach 100 ms.** Once every case is under 300 ms, the ceiling drops to
   100 ms, measured the same way.
4. **Keep it.** A check that fails when startup regresses, on something steadier
   than wall time on a shared runner if possible (work done before the first
   frame, say), shown to go red first.

In phases 2 and 3, fix the largest costs first, one slice each: move what the
first frame does not need after it or off the main thread, and make lazy what a
session may never use. Each slice records before and after from one interleaved
run.

What it finds goes to a topic doc, `docs/startup.md`.
