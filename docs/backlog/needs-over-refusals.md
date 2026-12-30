# The needs gate refuses some commands vim allows

2026-12-30

`hjkl-ex::try_dispatch` now refuses a command whose declared need is unmet
before its arguments are read, so a few argument-dependent forms are refused on
a `nomodifiable` buffer where nvim 0.13 allows them:

- `:g/pat/y` and `:v/pat/y` (yank-only sub-command): nvim allows, `:g/a/d` gives
  E21; the whole `global`/`vglobal` entry is `CHANGES`. Sub-commands dispatch in
  `crates/hjkl-ex/src/global.rs` (`dispatch_sub_command`), bypassing
  `try_dispatch`, so the per-subcommand check belongs there.
- `:s///n` (report-only): nvim allows, `:s///c` gives E21; the handler collects
  without mutating when `SubstFlags::report_only`, so `substitute` could take a
  `substitute_needs(args)` like `read_needs`.
- `:normal <motion>`: nvim allows a motion, `:normal x` gives E21; keys are
  arbitrary, so this one needs the normal command's own refusal per key (the
  `mutate_edit`/engine checks already refuse per key if the gate lets it
  through).
- `:earlier`/`:later` in the blame view are refused even though vim has no
  blame; that is deliberate (the overlay is read-only).

None loses data; the fix is per-argument needs for these three commands.
