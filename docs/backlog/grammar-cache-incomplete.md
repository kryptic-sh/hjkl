# An incomplete download stays in the grammar cache

2027-01-02

`stage_and_publish` publishes whatever a `populate` that returned `Ok` left, and
`SourceCache::acquire` and `QuerySourceCache::acquire_source` return any
directory that exists. A clone whose `git` commands all succeeded without
writing its files there therefore stays: the grammar keeps failing with
`missing source file` (`GrammarCompiler`), or `highlights.scm not found` for a
query repository, until somebody deletes the directory.

Seen when `git` inherited `GIT_DIR` and `GIT_WORK_TREE`: the checkout went to
that work tree and the clone directory stayed empty. The environment is cleared
now (`git_command`), but a directory left that way is still there.

It takes a check of what `acquire` and `acquire_source` find, such as the
`c_files` of the spec or the query prefix, and a fresh clone when it fails.
