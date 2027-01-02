# Git picker actions that can hit the wrong thing

2027-01-02

Read from the code, not run (`picker_glue/git.rs`, `picker_git/stash.rs`).

- Alt+D in the stash picker drops a stash without asking, by its index when the
  list was read. A stash made or dropped elsewhere since then shifts the
  indices, so another stash is lost; only its commit, while git keeps it, brings
  it back. Alt+P (pop) and Enter (apply) go by index too. It takes the commit id
  in the row, a look at whether the stash at that index still has it, and a
  question before a drop.
- `do_stash_apply` and `do_stash_pop` call every error a conflict.
- `do_fetch_remote` fetches on the UI thread without credential callbacks: the
  editor stands still, and a remote that asks for a login likely fails.
