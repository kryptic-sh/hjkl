# The weekly benches fail, and no release reads the Cron run

2026-08-01

- "criterion vs main baseline" in `cron.yml` failed in every weekly run looked
  at from 2026-11-30 to 2026-12-21 (latest: run 50817380271). The benches
  compile, then `unused_dependencies`, denied by `build.warnings`, stops it: a
  bench build of `apps/hjkl` uses none of `nvim-rs`, `portable-pty` and `vt1k`.
  So no benchmark has been compared with `main` since. Allow the lint for the
  bench command only, or move the tests that need them into their own crate.
- Miri, fuzz, deny and the benches run weekly, and a release checks none of
  them; only the workflow's header comment says so. Move the cheap ones into the
  release gate, or add a step that reads the last Cron result.
