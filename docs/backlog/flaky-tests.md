# Tests that have failed once for no found reason

2026-07-31

- macOS: `recovery_restores_undo_tree_after_crash` (PTY) failed three tries in
  run 39283039626; the retained branch was missing after recovery. Suspect the
  undo tree in the post-undo swap differing from memory at the kill.
- Windows: `headless_unknown_command_sets_exit_1` got `PermissionDenied`
  creating its temp file (run 40483857405); the next run passed. If it recurs,
  retry in the helper.
- Linux: `o_create_multilevel_expands_new_dir` and
  `set_explorer_open_persists_to_real_config_file` (PTY) failed three tries on a
  loaded machine (2027-01-02); both passed alone and in the next full run.
- Other PTY flakes may remain.
