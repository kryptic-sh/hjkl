# Land the reviewed stack, and decide on a release

2027-01-02

Waiting for the owner: release when the stack is on `main` and green, and before
the renames that change settings (N1 to N5 in
[the refactor](../plan/refactor.md))? That order gets the fixes out without
breaking anybody's config.

`workspace-edit-checks` (6c8e56fe) holds everything reviewed and not landed:
fixes for opening files, git actions, the explorer, the `:` line, keys inside a
chord, clean quits, missed changes on disk and language server edits, and the
last moves and cuts of the editor. `main` at 7e9d5b4b is the last commit whose
full CI was green.

- CI run 53290992766 and Nix run 53290996454 cover `ac20-open-explorer-render`
  (d8120b77), a part of the stack. They had not finished.
- CI run 53283055476 covers `hint-text` (6ed7d6f0), an earlier part. Its tests
  passed on all three systems; the release builds had not finished.
- Nothing after `hint-text` has passed a compile yet, since this work was tested
  in CI only. Expect small compile or lint errors, above all in new tests.
- To land: rebase `workspace-edit-checks` onto `main`, run `ci.yml` and
  `nix.yml` on it, fast-forward.
- Most of the new tests have not been seen to fail without their fix. Take each
  fix out on a branch and let CI show it.
- The compat oracle has not run with the pinned neovim since the change to keys
  inside a chord: its new corpus was recorded with 0.13.0. Run `cron.yml`.
- Then delete the branches that the stack replaced, local and remote:
  `a4-render` to `a17-nvim-access`, `ac1a-nvim-buffer` to `ac22-render-mouse`,
  and the ones named for a fix.
