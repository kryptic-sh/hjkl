# Considered and declined

Read this before proposing one of these again. The reasons are what earlier work
recorded; an entry is the owner's call only where it says so.

- **Renumbering `depth` in `prune_root_side`.** A promoted root keeps its old
  `depth`. Only the keyframe ladder's offset moves, its spacing holds, and a
  load recomputes it (`depths_from_root`).
- **Making `retarget_current` O(1).** A `g-` to a far branch walks to the fork
  because those ancestors do change.
- **A macro that generates `Options` and `OptionsConfig`** from the option
  registry: too opaque. Tests pin the two structs instead.
- **Deleting `hjkl-editor`'s `spec` module** for lack of a caller here: the
  crate is published, and `AGENTS.md` keeps public paths.
- **Sharing `truncate_desc` (`hjkl-which-key`) and `truncate_to_width`
  (`hjkl-statusline`)** until a third caller appears.
- **Keeping only the top completions in `set_prefix`.** The popup cycles through
  every match, so the list stays fully sorted.
- **Stripping `\r` from filtered text, or keeping the program's output as is.**
  Filtered lines take the line endings of the rows they replace (the owner,
  2026-09-15).
- **A `CwdGuard`-free test suite.** The remaining users test the working
  directory itself; removing it means `App::new` taking a root. A cwd race with
  unguarded readers stays possible; none was seen in 30 runs.
- **The Wayland mock sending a null selection on `reset`.** It would change the
  mock's protocol behaviour, and the tests poll for the bytes they expect.
