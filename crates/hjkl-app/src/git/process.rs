//! The `git` command line, cut off from a repository named by the environment.

use std::process::Command;

/// The variables by which `git` takes its repository, or a part of it, from the
/// environment instead of from the directory it is run in. libgit2's discovery
/// by path ignores them, so leaving them would let the lookup read one
/// repository and `git` write to another. A shell that keeps a bare repository
/// exports them, and so does `git` for the editor of a commit.
///
/// What `git rev-parse --local-env-vars` lists and stays: `GIT_CONFIG_PARAMETERS`
/// and `GIT_CONFIG_COUNT` carry the user's `git -c` settings, `GIT_CONFIG` only
/// affects `git config`, and `GIT_NO_REPLACE_OBJECTS` and `GIT_REPLACE_REF_BASE`
/// are preferences about replacement objects that select no repository.
const REPOSITORY_VARS: [&str; 19] = [
    // The repository, its shared part and its working tree.
    "GIT_DIR",
    "GIT_COMMON_DIR",
    "GIT_WORK_TREE",
    "GIT_IMPLICIT_WORK_TREE",
    // Its index and objects.
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    // Its history and refs.
    "GIT_GRAFT_FILE",
    "GIT_SHALLOW_FILE",
    "GIT_NAMESPACE",
    // The subdirectory of that repository a command was started from.
    "GIT_PREFIX",
    // The object store of a push being received, which refuses ref updates.
    "GIT_QUARANTINE_PATH",
    // The storage of its refs and objects, which a URI puts elsewhere. Newer
    // git reads these and `--local-env-vars` does not list them.
    "GIT_REF_STORAGE_FORMAT",
    "GIT_REFERENCE_BACKEND",
    "GIT_DEFAULT_REF_STORAGE_FORMAT",
    "GIT_DEFAULT_REF_FORMAT",
    "GIT_OBJECT_STORAGE_FORMAT",
    "GIT_DEFAULT_OBJECT_STORAGE_FORMAT",
    // A tree to read attributes from, named in one repository: where it does
    // not resolve, `add`, `commit`, `checkout` and `stash` fail. libgit2 does
    // not read it. Not in `--local-env-vars` either.
    "GIT_ATTR_SOURCE",
];

/// A `git` command that works on the repository of the directory the caller
/// gives it.
pub(super) fn git_command() -> Command {
    let mut command = Command::new("git");
    for name in REPOSITORY_VARS {
        command.env_remove(name);
    }
    command
}
