# A stash apply that failed halfway cannot be retried

2027-01-02

`git stash apply` that refuses because a local change to a tracked file is in
the way can still restore the stash's untracked files (seen with git 2.98). The
restored file then blocks the next apply or pop with "already exists, no
checkout", until the user removes it. It is git's own behaviour; changing it
would take removing what the failed apply wrote.
