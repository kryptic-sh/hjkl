# 08 — Startup speed

Asked by the owner on 2026-12-26: once the refactor (plans 03 to 07) is done,
make sure hjkl starts fast enough to feel instant. Nothing is measured yet, so
this plan starts with numbers and names no culprit.

## Phases

1. **Measure.** Time from exec to the first drawn frame, and to the first key
   handled, on a release build under `gatr perf`, with the load recorded. Cases:
   no file, a small source file, a very large file, a directory with a big tree,
   a cold and a warm file cache, a config with every feature on, and a file
   whose grammar is installed. nvim with no config on the same machine is the
   yardstick. Where the time goes comes from spans around the steps of `main`
   and `App` construction, not from guesses.
2. **Set the target.** The owner picks a budget from those numbers.
3. **Fix the largest costs first,** one slice each: move what the first frame
   does not need after it or off the main thread, and make lazy what a session
   may never use. Each slice records before and after from one interleaved run.
4. **Keep it.** A check that fails when startup regresses, on something steadier
   than wall time on a shared runner if possible (work done before the first
   frame, say), shown to go red first.

What it finds goes to a topic doc, `docs/startup.md`.
