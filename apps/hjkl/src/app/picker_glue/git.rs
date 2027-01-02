//! Git actions: the pickers over git data and what their rows do.

use std::path::{
    Path,
    PathBuf,
};

use git2::{
    BranchType,
    ErrorCode,
    ObjectType,
};
use hjkl_buffer::View;
use hjkl_engine::{
    BufferEdit,
    Options,
    Settings,
};

use crate::app::git_confirm::GitConfirm;
use crate::app::{
    App,
    BufferSlot,
};
use crate::syntax::BufferId;

impl App {
    /// Open the git-log commit picker.
    pub(crate) fn open_git_log_picker(&mut self) {
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let source = Box::new(crate::picker_git::GitLogPicker::new(cwd));
        self.picker = Some(crate::picker::Picker::new(source));
    }

    /// Open the git-branch picker.
    pub(crate) fn open_git_branch_picker(&mut self) {
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let source = Box::new(crate::picker_git::GitBranchPicker::new(cwd));
        self.picker = Some(crate::picker::Picker::new(source));
    }

    /// Open the git file-history picker for the current buffer's path.
    ///
    /// The `file` need in `run.rs` refuses an unreadable buffer name before
    /// this runs; the action seam is the only caller.
    fn open_git_file_history_picker(&mut self) {
        let Some(filename) = self.slot_read_path(self.focused_slot_idx()) else {
            self.bus.error("git: current buffer has no path");
            return;
        };

        // Resolve relative path inside the repo workdir.
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let abs = if filename.is_absolute() {
            filename
        } else {
            cwd.join(&filename)
        };

        // Discover repo to obtain workdir.
        let Ok(repo) = git2::Repository::discover(&abs) else {
            self.bus.error("git: not in a git repo");
            return;
        };

        let workdir = match repo.workdir() {
            Some(w) => w.to_path_buf(),
            None => {
                self.bus.error("git: bare repo — no workdir");
                return;
            }
        };

        // Compare canonical forms: the buffer name and git2's workdir can name
        // the same directory differently — a `\\?\` verbatim tempdir path
        // against a plain drive path on Windows, or a symlinked path on unix —
        // and stripping the raw spellings then refuses a file inside the repo.
        let abs_cmp = hjkl_fs::canonicalize_nearest(&abs);
        let workdir_cmp = hjkl_fs::canonicalize_nearest(&workdir);

        let rel_path = match abs_cmp.strip_prefix(&workdir_cmp) {
            Ok(r) => r.to_path_buf(),
            Err(_) => {
                self.bus
                    .error("git: current buffer is outside the repo workdir");
                return;
            }
        };

        let source = Box::new(crate::picker_git::GitFileHistoryPicker::new(
            workdir, rel_path,
        ));
        self.picker = Some(crate::picker::Picker::new(source));
    }

    /// Open the git-tags picker.
    pub(crate) fn open_git_tags_picker(&mut self) {
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let source = Box::new(crate::picker_git::GitTagsPicker::new(cwd));
        self.picker = Some(crate::picker::Picker::new(source));
    }

    /// Open the git-remotes picker.
    pub(crate) fn open_git_remotes_picker(&mut self) {
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let source = Box::new(crate::picker_git::GitRemotesPicker::new(cwd));
        self.picker = Some(crate::picker::Picker::new(source));
    }

    /// Open the git-stash picker.
    pub(crate) fn open_git_stash_picker(&mut self) {
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let source = Box::new(crate::picker_git::GitStashPicker::new(cwd));
        self.picker = Some(crate::picker::Picker::new(source));
    }

    /// Open the git-status fuzzy picker.
    pub(crate) fn open_git_status_picker(&mut self) {
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let source = Box::new(crate::picker_git::GitStatusPicker::new(cwd));
        self.picker = Some(crate::picker::Picker::new(source));
    }

    pub(crate) fn do_checkout_branch(&mut self, name: &str) {
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let Ok(repo) = git2::Repository::discover(&cwd) else {
            self.bus.error("git: not in a repo");
            return;
        };

        // Try local first, then remote.
        let local_result = repo.find_branch(name, BranchType::Local);
        let (branch, is_remote) = match local_result {
            Ok(b) => (b, false),
            Err(ref e) if e.code() == ErrorCode::NotFound => {
                match repo.find_branch(name, BranchType::Remote) {
                    Ok(b) => (b, true),
                    Err(_) => {
                        self.bus.error(format!("git: branch '{name}' not found"));
                        return;
                    }
                }
            }
            Err(e) => {
                self.bus.error(format!("git: {e}"));
                return;
            }
        };

        let target_obj = match branch.get().peel(git2::ObjectType::Commit) {
            Ok(o) => o,
            Err(e) => {
                self.bus.error(format!("git: {e}"));
                return;
            }
        };
        let target_oid = target_obj.id();

        let tree = match branch.get().peel_to_tree() {
            Ok(t) => t,
            Err(e) => {
                self.bus.error(format!("git: {e}"));
                return;
            }
        };

        // Pre-flight: paths that switching would touch (diff HEAD tree vs target tree)
        // intersected with dirty paths in workdir/index. Refuse with friendly list
        // instead of letting libgit2's safe() return opaque Conflict (-13).
        let head_tree = repo.head().ok().and_then(|h| h.peel_to_tree().ok());
        let touched: std::collections::HashSet<String> = match head_tree.as_ref() {
            Some(ht) => match repo.diff_tree_to_tree(Some(ht), Some(&tree), None) {
                Ok(diff) => {
                    let mut set = std::collections::HashSet::new();
                    diff.foreach(
                        &mut |delta, _| {
                            if let Some(p) = delta.new_file().path().and_then(|p| p.to_str()) {
                                set.insert(p.to_string());
                            }
                            if let Some(p) = delta.old_file().path().and_then(|p| p.to_str()) {
                                set.insert(p.to_string());
                            }
                            true
                        },
                        None,
                        None,
                        None,
                    )
                    .ok();
                    set
                }
                Err(_) => std::collections::HashSet::new(),
            },
            None => std::collections::HashSet::new(),
        };

        let mut so = git2::StatusOptions::new();
        so.include_untracked(false).include_ignored(false);
        let dirty: Vec<String> = match repo.statuses(Some(&mut so)) {
            Ok(statuses) => statuses
                .iter()
                .filter(|s| !s.status().is_empty())
                .filter_map(|s| s.path().ok().map(|p| p.to_string()))
                .filter(|p| touched.contains(p))
                .collect(),
            Err(_) => Vec::new(),
        };

        if !dirty.is_empty() {
            let preview: Vec<&str> = dirty.iter().take(3).map(String::as_str).collect();
            let suffix = if dirty.len() > 3 {
                format!(", +{} more", dirty.len() - 3)
            } else {
                String::new()
            };
            self.bus.warn(format!(
                "git: uncommitted changes in {}{} — stash or commit first",
                preview.join(", "),
                suffix,
            ));
            return;
        }

        let mut cb = git2::build::CheckoutBuilder::new();
        cb.safe();
        if let Err(e) = repo.checkout_tree(tree.as_object(), Some(&mut cb)) {
            self.bus.error(format!("git: checkout failed: {e}"));
            return;
        }

        if is_remote {
            // Detached HEAD for remote branch checkouts.
            if let Err(e) = repo.set_head_detached(target_oid) {
                self.bus.error(format!("git: {e}"));
                return;
            }
        } else {
            let refname = format!("refs/heads/{name}");
            if let Err(e) = repo.set_head(&refname) {
                self.bus.error(format!("git: {e}"));
                return;
            }
        }

        self.bus.info(format!("checked out {name}"));
        // Reload non-dirty buffers whose disk file changed during checkout.
        self.checktime_all();
    }

    pub(crate) fn do_checkout_tag(&mut self, name: &str) {
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let Ok(repo) = git2::Repository::discover(&cwd) else {
            self.bus.error("git: not in a repo");
            return;
        };

        let refname = format!("refs/tags/{name}");
        let Ok(tag_ref) = repo.find_reference(&refname) else {
            self.bus.error(format!("git: tag '{name}' not found"));
            return;
        };

        let target_obj = match tag_ref.peel(ObjectType::Commit) {
            Ok(o) => o,
            Err(e) => {
                self.bus.error(format!("git: {e}"));
                return;
            }
        };
        let target_oid = target_obj.id();

        let tree = match target_obj.peel_to_tree() {
            Ok(t) => t,
            Err(e) => {
                self.bus.error(format!("git: {e}"));
                return;
            }
        };

        // Pre-flight conflict check: same pattern as do_checkout_branch.
        let head_tree = repo.head().ok().and_then(|h| h.peel_to_tree().ok());
        let touched: std::collections::HashSet<String> = match head_tree.as_ref() {
            Some(ht) => match repo.diff_tree_to_tree(Some(ht), Some(&tree), None) {
                Ok(diff) => {
                    let mut set = std::collections::HashSet::new();
                    diff.foreach(
                        &mut |delta, _| {
                            if let Some(p) = delta.new_file().path().and_then(|p| p.to_str()) {
                                set.insert(p.to_string());
                            }
                            if let Some(p) = delta.old_file().path().and_then(|p| p.to_str()) {
                                set.insert(p.to_string());
                            }
                            true
                        },
                        None,
                        None,
                        None,
                    )
                    .ok();
                    set
                }
                Err(_) => std::collections::HashSet::new(),
            },
            None => std::collections::HashSet::new(),
        };

        let mut so = git2::StatusOptions::new();
        so.include_untracked(false).include_ignored(false);
        let dirty: Vec<String> = match repo.statuses(Some(&mut so)) {
            Ok(statuses) => statuses
                .iter()
                .filter(|s| !s.status().is_empty())
                .filter_map(|s| s.path().ok().map(|p| p.to_string()))
                .filter(|p| touched.contains(p))
                .collect(),
            Err(_) => Vec::new(),
        };

        if !dirty.is_empty() {
            let preview: Vec<&str> = dirty.iter().take(3).map(String::as_str).collect();
            let suffix = if dirty.len() > 3 {
                format!(", +{} more", dirty.len() - 3)
            } else {
                String::new()
            };
            self.bus.warn(format!(
                "git: uncommitted changes in {}{} — stash or commit first",
                preview.join(", "),
                suffix,
            ));
            return;
        }

        let mut cb = git2::build::CheckoutBuilder::new();
        cb.safe();
        if let Err(e) = repo.checkout_tree(tree.as_object(), Some(&mut cb)) {
            self.bus.error(format!("git: checkout failed: {e}"));
            return;
        }

        if let Err(e) = repo.set_head_detached(target_oid) {
            self.bus.error(format!("git: {e}"));
            return;
        }

        self.bus
            .info(format!("checked out tag {name} (detached HEAD)"));
        self.checktime_all();
    }

    pub(crate) fn do_fetch_remote(&mut self, name: &str) {
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let Ok(repo) = git2::Repository::discover(&cwd) else {
            self.bus.error("git: not in a repo");
            return;
        };

        let Ok(mut remote) = repo.find_remote(name) else {
            self.bus.error(format!("git: remote '{name}' not found"));
            return;
        };

        match remote.fetch(&[] as &[&str], None, None) {
            Ok(()) => {
                self.bus.info(format!("fetched {name}"));
            }
            Err(e) => {
                self.bus.error(format!("git: fetch {name} failed — {e}"));
            }
        }
    }

    pub(crate) fn do_stash_apply(&mut self, oid: git2::Oid) {
        let Some((repo, idx, _)) = self.locate_stash(oid) else {
            return;
        };
        if self.run_stash_apply(&repo, oid, "apply") {
            self.bus.info(format!("applied stash@{{{idx}}}"));
        }
    }

    /// Apply the stash, then drop it only if git applied all of it.
    pub(crate) fn do_stash_pop(&mut self, oid: git2::Oid) {
        let Some((repo, idx, _)) = self.locate_stash(oid) else {
            return;
        };
        if !self.run_stash_apply(&repo, oid, "pop") {
            return;
        }
        // Looked up again: the list may have moved while git ran. As in
        // `do_stash_drop`, the moment up to the drop cannot be closed.
        let dropped = match find_stash(&repo, oid) {
            Ok(Some((now, _))) => hjkl_app::git::stash_drop(git_dir_of(&repo), now)
                .map_err(|stderr| why_failed(&stderr)),
            Ok(None) => Ok(()),
            Err(e) => Err(e.to_string()),
        };
        match dropped {
            Ok(()) => {
                self.bus.info(format!("popped stash@{{{idx}}}"));
            }
            Err(why) => {
                self.bus
                    .error(format!("git: stash applied, but not dropped — {why}"));
            }
        }
    }

    /// Run `git stash apply` for `oid` and report a failure as one of `verb`.
    /// `true` when git applied it.
    fn run_stash_apply(&mut self, repo: &git2::Repository, oid: git2::Oid, verb: &str) -> bool {
        let were_unmerged = has_unmerged(repo);
        let outcome = hjkl_app::git::stash_apply(git_dir_of(repo), oid);
        // A failed apply can have written files too. Reloads are reported
        // first, so that the stash's message is the one left showing.
        self.checktime_all();
        let Err(stderr) = outcome else {
            return true;
        };
        // git exits with an error for a conflict and for a refusal alike.
        let conflicted = !were_unmerged && has_unmerged(repo);
        self.bus.error(stash_failure(verb, conflicted, &stderr));
        false
    }

    /// Ask before [`Self::do_stash_drop`], naming the stash by its message.
    pub(crate) fn confirm_stash_drop(&mut self, oid: git2::Oid) {
        let Some((_, _, message)) = self.locate_stash(oid) else {
            return;
        };
        self.git_confirm = Some(GitConfirm::DropStash { oid, message });
    }

    pub(crate) fn do_stash_drop(&mut self, oid: git2::Oid) {
        let Some((repo, idx, _)) = self.locate_stash(oid) else {
            return;
        };
        // git drops by position only, so the lookup and the drop are two
        // steps: a stash made or dropped in the moment between them cannot be
        // excluded.
        match hjkl_app::git::stash_drop(git_dir_of(&repo), idx) {
            Ok(()) => {
                self.bus.info(format!("dropped stash@{{{idx}}}"));
            }
            Err(stderr) => {
                self.bus
                    .error(format!("git: stash drop failed — {}", why_failed(&stderr)));
            }
        }
    }

    /// The repository, and the index and message of the stash whose commit is
    /// `oid`, read now. `None` once the reason has been reported.
    fn locate_stash(&mut self, oid: git2::Oid) -> Option<(git2::Repository, usize, String)> {
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let Ok(repo) = git2::Repository::discover(&cwd) else {
            self.bus.error("git: not in a repo");
            return None;
        };
        match find_stash(&repo, oid) {
            Ok(Some((idx, message))) => Some((repo, idx, message)),
            Ok(None) => {
                let id = oid.to_string();
                let short = id.get(..7).unwrap_or(&id);
                self.bus
                    .error(format!("git: stash {short} is gone — nothing done"));
                None
            }
            Err(e) => {
                self.bus.error(format!("git: {e}"));
                None
            }
        }
    }

    pub(crate) fn do_show_commit(&mut self, sha: &str) {
        let Ok(repo) = git2::Repository::discover(
            std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
        ) else {
            self.bus.error("git: not in a repo");
            return;
        };
        let oid = match git2::Oid::from_str(sha) {
            Ok(o) => o,
            Err(e) => {
                self.bus.error(format!("git: bad sha: {e}"));
                return;
            }
        };
        let commit = match repo.find_commit(oid) {
            Ok(c) => c,
            Err(e) => {
                self.bus.error(format!("git: {e}"));
                return;
            }
        };
        let content = crate::picker_git::render_commit(&repo, &commit);
        let short_sha = &sha[..7.min(sha.len())];
        match build_scratch_slot(self.next_buffer_id, &content, &self.config) {
            Ok(slot) => {
                self.next_buffer_id += 1;
                self.slots.push(slot);
                let new_idx = self.slots.len() - 1;
                // The commit view is an ordinary buffer — route it to a
                // regular window, never the explorer/cmdline pane.
                self.focus_editor_window_for_open();
                self.switch_to(new_idx);
                self.bus.info(format!("showing commit {short_sha}"));
            }
            Err(e) => {
                self.bus.error(e);
            }
        }
    }
}

/// Where the stash whose commit is `oid` stands in the list now, and its
/// message.
///
/// The list is the reflog of `refs/stash`, newest first, which is what
/// `stash_foreach` walks; git2's callback for that panics on a message that is
/// not UTF-8. `git stash store` can list one commit twice: the newest entry is
/// taken, and since both hold the same changes, applying either is the same and
/// dropping one leaves the commit listed.
fn find_stash(
    repo: &git2::Repository,
    oid: git2::Oid,
) -> Result<Option<(usize, String)>, git2::Error> {
    let log = repo.reflog("refs/stash")?;
    let found = log
        .iter()
        .enumerate()
        .find(|(_, entry)| entry.id_new() == oid)
        .map(|(idx, entry)| {
            let message = entry.message_bytes().unwrap_or_default();
            (idx, String::from_utf8_lossy(message).into_owned())
        });
    Ok(found)
}

/// Where to run git for `repo`. A bare repository has no working tree, and git
/// says so itself.
fn git_dir_of(repo: &git2::Repository) -> &Path {
    repo.workdir().unwrap_or_else(|| repo.path())
}

/// Whether the index holds unmerged entries, read from disk.
fn has_unmerged(repo: &git2::Repository) -> bool {
    repo.index()
        .and_then(|mut index| {
            index.read(true)?;
            Ok(index.has_conflicts())
        })
        .unwrap_or(false)
}

/// The first two lines of what git wrote to stderr, warnings and hints left
/// out. They name the file that is in the way.
fn first_lines(stderr: &str) -> String {
    let lines: Vec<&str> = stderr
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("warning:") && !l.starts_with("hint:"))
        .take(2)
        .collect();
    lines.join(" ")
}

/// [`first_lines`] of a failure, which git can leave empty.
fn why_failed(stderr: &str) -> String {
    let lines = first_lines(stderr);
    if lines.is_empty() {
        "git gave no reason".to_owned()
    } else {
        lines
    }
}

/// The message for a failed apply, as part of the stash `verb`.
fn stash_failure(verb: &str, conflicted: bool, stderr: &str) -> String {
    if !conflicted {
        let why = why_failed(stderr);
        return format!("git: stash {verb} failed — {why}; the stash is kept");
    }
    let mut message =
        format!("stash {verb} conflict — resolve the conflicted files; the stash is kept");
    // git can also fail to restore the untracked files of a conflicted stash.
    let why = first_lines(stderr);
    if !why.is_empty() {
        message.push_str(" — ");
        message.push_str(&why);
    }
    message
}

/// Build a scratch [`BufferSlot`] pre-loaded with `content`. Mirrors
/// `build_slot`'s file-read path but injects content directly instead of
/// reading from disk, avoiding a file round-trip for ephemeral commit views.
fn build_scratch_slot(
    buffer_id: BufferId,
    content: &str,
    config: &hjkl_app::config::Config,
) -> Result<BufferSlot, String> {
    let mut buffer = View::new();
    let content = content.strip_suffix('\n').unwrap_or(content);
    BufferEdit::replace_all(&mut buffer, content);
    // No manual pre-render here (#151 Stage 2b — see `build_slot`'s doc):
    // `switch_to` (the only caller's next step) runs `recompute_and_install`
    // synchronously before the first paint.

    let mut opts = Options::default();
    config.options.apply_to_options(&mut opts);
    // This slot is a read-only preview regardless of what the config says.
    opts.readonly = true;
    let mut settings = Settings::default();
    settings.apply_options(&opts);
    config.options.apply_to_settings(&mut settings);

    Ok(BufferSlot::new(buffer_id, buffer, settings))
}

impl App {
    /// Dispatch a git-picker [`crate::keymap_actions::AppAction`].
    ///
    /// Handles variants:
    ///   - GitStatus, GitLog, GitBranch, GitFileHistory
    ///   - GitStashes, GitTags, GitRemotes
    ///
    /// All arms open a fuzzy picker populated from git data. The git/picker
    /// boundary is intentional: these variants live here because their
    /// implementations (`open_git_*_picker`) are in this file.
    pub(crate) fn dispatch_git_action(&mut self, action: crate::keymap_actions::AppAction) {
        use crate::keymap_actions::AppAction;
        match action {
            AppAction::GitStatus => self.open_git_status_picker(),
            AppAction::GitLog => self.open_git_log_picker(),
            AppAction::GitBranch => self.open_git_branch_picker(),
            AppAction::GitFileHistory => self.open_git_file_history_picker(),
            AppAction::GitStashes => self.open_git_stash_picker(),
            AppAction::GitTags => self.open_git_tags_picker(),
            AppAction::GitRemotes => self.open_git_remotes_picker(),
            AppAction::GitBlameLine => self.toggle_blame_column(),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_git_gives_no_reason_for_still_reads_as_a_sentence() {
        for stderr in ["", "warning: LF\nhint: see the manual\n"] {
            assert_eq!(
                stash_failure("pop", false, stderr),
                "git: stash pop failed — git gave no reason; the stash is kept"
            );
            assert_eq!(why_failed(stderr), "git gave no reason");
        }
    }
}
