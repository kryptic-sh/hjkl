# Test helpers run git with the inherited environment

2027-01-02

These run `git` for a temporary repository without removing the variables that
name one, so a test run with `GIT_DIR` or `GIT_INDEX_FILE` exported (a dotfiles
shell, the editor of a commit) can write to a real repository.

- `crates/hjkl-app/src/git/tests.rs`: `git`, `staged_diff`,
  `commit_with_file_real_message_commits`
- `apps/hjkl/src/app/tests/git_stash.rs`: the fixture's `git`
- `apps/hjkl/src/app/tests/mouse.rs`: the nested `git` of
  `gutter_right_click_unstaged_hunk_offers_stage`,
  `gutter_right_click_staged_hunk_offers_unstage` and
  `gutter_left_click_git_sign_shows_hunk_popup`
- `apps/hjkl/src/app/explorer/tests.rs`: `git_repo_dd_tracked_stays_red`
- `apps/hjkl/tests/nvim_api.rs`: `git`, whose `isolated_git_env` covers only the
  config

It takes the removals of `git_command` (`crates/hjkl-app/src/git/process.rs`) in
each, or one test helper per crate.
