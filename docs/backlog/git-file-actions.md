# Git actions and views that miss or misread a file

2027-01-02

Read from the code, not run, except the blame of a neighbour, which was seen.

- The explorer cannot discard a deleted file (`Git discard failed`), and `ga` on
  one does nothing, without a message: `repo_root` canonicalizes the path, which
  fails for a file that is gone.
- `repo_root` looks for the repository from the parent of the path it is given.
  So `gc` with the explorer at the repository root says `not a git repository`,
  or uses an enclosing repository.
- The status picker takes the repository's paths as relative to the working
  directory, so from a subdirectory it opens the wrong path, and previews an
  untracked file from there too (`GitStatusPicker`).
- libgit2's blame matches the file name as a pattern (`find_origin` in
  `blame_git.c`), so a file such as `[ab].txt` can be credited with the commits
  of its neighbours.
- A name that is not UTF-8 is left out of the explorer's status
  (`explorer_status_map`), the status picker and the check for uncommitted
  changes before a checkout. Opening one under another name is in
  [command-line-faults](command-line-faults.md).
