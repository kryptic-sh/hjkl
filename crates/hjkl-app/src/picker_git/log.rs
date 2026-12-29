//! Commit log and file-history git pickers.

use std::path::PathBuf;
use std::sync::atomic::{
    AtomicBool,
    Ordering,
};
use std::sync::{
    Arc,
    Mutex,
};
use std::thread::{
    self,
    JoinHandle,
};

use git2::{
    Repository,
    Sort,
};
use hjkl_buffer::View;
use hjkl_engine::types::{
    Attrs,
    Style as EngineStyle,
};
use hjkl_picker::{
    PickerAction,
    PickerLogic,
    RequeryMode,
};

use super::SENTINEL_LABEL;
use super::commit::render_commit;
use super::style::{
    MAGENTA,
    YELLOW,
    author_color,
    author_initials,
    conv_commit_prefix_end,
};
use crate::picker_action::AppAction;

// ── GitLogPicker ──────────────────────────────────────────────────────────

struct GitLogItem {
    sha: String,
    short_sha: String,
    author: String,
    subject: String,
}

pub struct GitLogPicker {
    root: PathBuf,
    items: Arc<Mutex<Vec<GitLogItem>>>,
    scan_done: Arc<AtomicBool>,
    is_sentinel: Arc<AtomicBool>,
}

impl GitLogPicker {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            items: Arc::new(Mutex::new(Vec::new())),
            scan_done: Arc::new(AtomicBool::new(false)),
            is_sentinel: Arc::new(AtomicBool::new(false)),
        }
    }
}

fn scan_git_log(
    root: PathBuf,
    items: Arc<Mutex<Vec<GitLogItem>>>,
    done: Arc<AtomicBool>,
    sentinel: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
) {
    let Ok(repo) = Repository::discover(&root) else {
        sentinel.store(true, Ordering::Release);
        if let Ok(mut g) = items.lock() {
            g.push(GitLogItem {
                sha: String::new(),
                short_sha: String::new(),
                author: String::new(),
                subject: String::new(),
            });
        }
        done.store(true, Ordering::Release);
        return;
    };

    let Ok(mut revwalk) = repo.revwalk() else {
        sentinel.store(true, Ordering::Release);
        done.store(true, Ordering::Release);
        return;
    };

    if revwalk.push_head().is_err() || revwalk.set_sorting(Sort::TIME).is_err() {
        sentinel.store(true, Ordering::Release);
        done.store(true, Ordering::Release);
        return;
    }

    let mut batch: Vec<GitLogItem> = Vec::new();
    let mut count = 0usize;

    for oid_result in revwalk {
        if cancel.load(Ordering::Acquire) {
            break;
        }
        let Ok(oid) = oid_result else { continue };
        let Ok(commit) = repo.find_commit(oid) else {
            continue;
        };
        let sha = commit.id().to_string();
        let short_sha = sha[..7.min(sha.len())].to_string();
        let author = commit.author().name().unwrap_or("").to_owned();
        let subject = commit.summary().ok().flatten().unwrap_or("").to_owned();
        batch.push(GitLogItem {
            sha,
            short_sha,
            author,
            subject,
        });
        count += 1;
        if count >= 1000 {
            break;
        }
        // Poll cancel every 32 commits.
        if count.is_multiple_of(32) && cancel.load(Ordering::Acquire) {
            break;
        }
    }

    if let Ok(mut g) = items.lock() {
        g.extend(batch);
    }

    done.store(true, Ordering::Release);
}

impl PickerLogic for GitLogPicker {
    fn title(&self) -> &str {
        "git log"
    }

    fn preserve_source_order(&self) -> bool {
        true
    }

    fn item_count(&self) -> usize {
        self.items.lock().map_or(0, |g| g.len())
    }

    fn label(&self, idx: usize) -> String {
        if self.is_sentinel.load(Ordering::Acquire) && idx == 0 {
            return SENTINEL_LABEL.to_owned();
        }
        self.items
            .lock()
            .ok()
            .and_then(|g| {
                g.get(idx).map(|item| {
                    let initials = author_initials(&item.author);
                    format!("  {}  {}  {}", item.short_sha, initials, item.subject)
                })
            })
            .unwrap_or_default()
    }

    fn match_text(&self, idx: usize) -> String {
        // Match on the visible label (sha + initials + subject).
        self.label(idx)
    }

    fn label_styles(
        &self,
        idx: usize,
        label: &str,
    ) -> Option<Vec<(std::ops::Range<usize>, EngineStyle)>> {
        if self.is_sentinel.load(Ordering::Acquire) && idx == 0 {
            return None;
        }
        let (short_len, author) = self.items.lock().ok().and_then(|g| {
            g.get(idx)
                .map(|i| (i.short_sha.chars().count(), i.author.clone()))
        })?;
        let mut out: Vec<(std::ops::Range<usize>, EngineStyle)> = Vec::new();
        let hash_start = 2usize;
        let hash_end = hash_start + short_len;
        out.push((
            hash_start..hash_end,
            EngineStyle {
                fg: Some(YELLOW),
                ..EngineStyle::default()
            },
        ));
        // Initials column: 2 chars after a 2-space gap.
        let initials_start = hash_end + 2;
        let initials_end = initials_start + 2;
        out.push((
            initials_start..initials_end,
            EngineStyle {
                fg: Some(author_color(&author)),
                attrs: Attrs::BOLD,
                ..EngineStyle::default()
            },
        ));
        // Subject starts after another 2-space gap.
        let subject_start = initials_end + 2;
        if let Some(end) = conv_commit_prefix_end(label, subject_start) {
            out.push((
                subject_start..end,
                EngineStyle {
                    fg: Some(MAGENTA),
                    attrs: Attrs::BOLD,
                    ..EngineStyle::default()
                },
            ));
        }
        Some(out)
    }

    fn preview(&self, idx: usize) -> (View, String) {
        if self.is_sentinel.load(Ordering::Acquire) && idx == 0 {
            return (View::new(), String::new());
        }

        let Some(sha) = self
            .items
            .lock()
            .ok()
            .and_then(|g| g.get(idx).map(|i| i.sha.clone()))
        else {
            return (View::new(), String::new());
        };

        let repo = match Repository::discover(&self.root) {
            Ok(r) => r,
            Err(e) => {
                return (View::new(), format!("git error: {e}"));
            }
        };

        let oid = match git2::Oid::from_str(&sha) {
            Ok(o) => o,
            Err(e) => {
                return (View::new(), format!("git error: {e}"));
            }
        };

        let commit = match repo.find_commit(oid) {
            Ok(c) => c,
            Err(e) => {
                return (View::new(), format!("git error: {e}"));
            }
        };

        let body = render_commit(&repo, &commit);
        (View::from_str(&body), String::new())
    }

    fn select(&self, idx: usize) -> PickerAction {
        if self.is_sentinel.load(Ordering::Acquire) && idx == 0 {
            return PickerAction::None;
        }
        match self
            .items
            .lock()
            .ok()
            .and_then(|g| g.get(idx).map(|i| i.sha.clone()))
        {
            Some(sha) => PickerAction::Custom(Box::new(AppAction::ShowCommit(sha))),
            None => PickerAction::None,
        }
    }

    fn requery_mode(&self) -> RequeryMode {
        RequeryMode::FilterInMemory
    }

    fn enumerate(
        &mut self,
        _query: Option<&str>,
        cancel: Arc<AtomicBool>,
    ) -> Option<JoinHandle<()>> {
        let items = Arc::clone(&self.items);
        let done = Arc::clone(&self.scan_done);
        let sentinel = Arc::clone(&self.is_sentinel);
        let root = self.root.clone();

        if let Ok(mut g) = items.lock() {
            g.clear();
        }
        done.store(false, Ordering::Release);
        sentinel.store(false, Ordering::Release);

        thread::Builder::new()
            .name("hjkl-picker-git-log".into())
            .spawn(move || scan_git_log(root, items, done, sentinel, cancel))
            .ok()
    }
}

// ── GitFileHistoryPicker ──────────────────────────────────────────────────

pub struct GitFileHistoryPicker {
    root: PathBuf,
    /// Path relative to the repo workdir.
    rel_path: PathBuf,
    items: Arc<Mutex<Vec<GitLogItem>>>,
    scan_done: Arc<AtomicBool>,
    is_sentinel: Arc<AtomicBool>,
}

impl GitFileHistoryPicker {
    pub fn new(root: PathBuf, rel_path: PathBuf) -> Self {
        Self {
            root,
            rel_path,
            items: Arc::new(Mutex::new(Vec::new())),
            scan_done: Arc::new(AtomicBool::new(false)),
            is_sentinel: Arc::new(AtomicBool::new(false)),
        }
    }
}

fn scan_git_file_history(
    root: PathBuf,
    rel_path: PathBuf,
    items: Arc<Mutex<Vec<GitLogItem>>>,
    done: Arc<AtomicBool>,
    sentinel: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
) {
    let Ok(repo) = Repository::discover(&root) else {
        sentinel.store(true, Ordering::Release);
        if let Ok(mut g) = items.lock() {
            g.push(GitLogItem {
                sha: String::new(),
                short_sha: String::new(),
                author: String::new(),
                subject: String::new(),
            });
        }
        done.store(true, Ordering::Release);
        return;
    };

    let Ok(mut revwalk) = repo.revwalk() else {
        sentinel.store(true, Ordering::Release);
        done.store(true, Ordering::Release);
        return;
    };

    if revwalk.push_head().is_err() || revwalk.set_sorting(Sort::TIME).is_err() {
        sentinel.store(true, Ordering::Release);
        done.store(true, Ordering::Release);
        return;
    }

    let mut batch: Vec<GitLogItem> = Vec::new();
    let mut count = 0usize;

    for oid_result in revwalk {
        if cancel.load(Ordering::Acquire) {
            break;
        }
        let Ok(oid) = oid_result else { continue };
        let Ok(commit) = repo.find_commit(oid) else {
            continue;
        };

        // Check whether this commit touched rel_path by comparing the blob
        // OID in this commit's tree vs its first parent's tree (or vs
        // "absent" for root commits / file additions).
        let Ok(this_tree) = commit.tree() else {
            continue;
        };
        let this_entry = this_tree.get_path(&rel_path).ok();

        let touched = if let Ok(parent) = commit.parent(0) {
            let Ok(parent_tree) = parent.tree() else {
                continue;
            };
            let parent_entry = parent_tree.get_path(&rel_path).ok();
            match (this_entry.as_ref(), parent_entry.as_ref()) {
                (Some(a), Some(b)) => a.id() != b.id(),
                (Some(_), None) => true, // file was added
                (None, Some(_)) => true, // file was deleted
                (None, None) => false,   // path never existed
            }
        } else {
            // Root commit: touched if path exists in this tree.
            this_entry.is_some()
        };

        if !touched {
            continue;
        }

        let sha = commit.id().to_string();
        let short_sha = sha[..7.min(sha.len())].to_string();
        let author = commit.author().name().unwrap_or("").to_owned();
        let subject = commit.summary().ok().flatten().unwrap_or("").to_owned();
        batch.push(GitLogItem {
            sha,
            short_sha,
            author,
            subject,
        });
        count += 1;
        if count >= 1000 {
            break;
        }
        if count.is_multiple_of(32) && cancel.load(Ordering::Acquire) {
            break;
        }
    }

    if batch.is_empty() {
        // No commits touched this file — show a "no commits" sentinel row.
        sentinel.store(true, Ordering::Release);
        if let Ok(mut g) = items.lock() {
            g.push(GitLogItem {
                sha: String::new(),
                short_sha: String::new(),
                author: String::new(),
                subject: "no commits".to_owned(),
            });
        }
    } else if let Ok(mut g) = items.lock() {
        g.extend(batch);
    }

    done.store(true, Ordering::Release);
}

impl PickerLogic for GitFileHistoryPicker {
    fn title(&self) -> &str {
        // PickerLogic requires &str but the title is dynamic; store a
        // 'static sentinel and let the picker title widget call make_title()
        // separately. We return a fixed prefix here — the full path is in
        // the window title set by open_git_file_history_picker.
        "git file history"
    }

    fn preserve_source_order(&self) -> bool {
        true
    }

    fn item_count(&self) -> usize {
        self.items.lock().map_or(0, |g| g.len())
    }

    fn label(&self, idx: usize) -> String {
        if self.is_sentinel.load(Ordering::Acquire) && idx == 0 {
            let subject = self
                .items
                .lock()
                .ok()
                .and_then(|g| g.first().map(|i| i.subject.clone()))
                .unwrap_or_default();
            if subject.is_empty() {
                return SENTINEL_LABEL.to_owned();
            }
            return format!("  {subject}");
        }
        self.items
            .lock()
            .ok()
            .and_then(|g| {
                g.get(idx).map(|item| {
                    let initials = author_initials(&item.author);
                    format!("  {}  {}  {}", item.short_sha, initials, item.subject)
                })
            })
            .unwrap_or_default()
    }

    fn match_text(&self, idx: usize) -> String {
        self.label(idx)
    }

    fn label_styles(
        &self,
        idx: usize,
        label: &str,
    ) -> Option<Vec<(std::ops::Range<usize>, EngineStyle)>> {
        if self.is_sentinel.load(Ordering::Acquire) && idx == 0 {
            return None;
        }
        let (short_len, author) = self.items.lock().ok().and_then(|g| {
            g.get(idx)
                .map(|i| (i.short_sha.chars().count(), i.author.clone()))
        })?;
        let mut out: Vec<(std::ops::Range<usize>, EngineStyle)> = Vec::new();
        let hash_start = 2usize;
        let hash_end = hash_start + short_len;
        out.push((
            hash_start..hash_end,
            EngineStyle {
                fg: Some(YELLOW),
                ..EngineStyle::default()
            },
        ));
        let initials_start = hash_end + 2;
        let initials_end = initials_start + 2;
        out.push((
            initials_start..initials_end,
            EngineStyle {
                fg: Some(author_color(&author)),
                attrs: Attrs::BOLD,
                ..EngineStyle::default()
            },
        ));
        let subject_start = initials_end + 2;
        if let Some(end) = conv_commit_prefix_end(label, subject_start) {
            out.push((
                subject_start..end,
                EngineStyle {
                    fg: Some(MAGENTA),
                    attrs: Attrs::BOLD,
                    ..EngineStyle::default()
                },
            ));
        }
        Some(out)
    }

    fn preview(&self, idx: usize) -> (hjkl_buffer::View, String) {
        if self.is_sentinel.load(Ordering::Acquire) && idx == 0 {
            return (hjkl_buffer::View::new(), String::new());
        }

        let sha = match self
            .items
            .lock()
            .ok()
            .and_then(|g| g.get(idx).map(|i| i.sha.clone()))
        {
            Some(s) if !s.is_empty() => s,
            _ => {
                return (hjkl_buffer::View::new(), String::new());
            }
        };

        let repo = match Repository::discover(&self.root) {
            Ok(r) => r,
            Err(e) => {
                return (hjkl_buffer::View::new(), format!("git error: {e}"));
            }
        };

        let oid = match git2::Oid::from_str(&sha) {
            Ok(o) => o,
            Err(e) => {
                return (hjkl_buffer::View::new(), format!("git error: {e}"));
            }
        };

        let commit = match repo.find_commit(oid) {
            Ok(c) => c,
            Err(e) => {
                return (hjkl_buffer::View::new(), format!("git error: {e}"));
            }
        };

        let body = render_commit(&repo, &commit);
        (hjkl_buffer::View::from_str(&body), String::new())
    }

    fn select(&self, idx: usize) -> PickerAction {
        if self.is_sentinel.load(Ordering::Acquire) && idx == 0 {
            return PickerAction::None;
        }
        match self
            .items
            .lock()
            .ok()
            .and_then(|g| g.get(idx).map(|i| i.sha.clone()))
        {
            Some(sha) if !sha.is_empty() => {
                PickerAction::Custom(Box::new(AppAction::ShowCommit(sha)))
            }
            _ => PickerAction::None,
        }
    }

    fn requery_mode(&self) -> RequeryMode {
        RequeryMode::FilterInMemory
    }

    fn enumerate(
        &mut self,
        _query: Option<&str>,
        cancel: Arc<AtomicBool>,
    ) -> Option<std::thread::JoinHandle<()>> {
        let items = Arc::clone(&self.items);
        let done = Arc::clone(&self.scan_done);
        let sentinel = Arc::clone(&self.is_sentinel);
        let root = self.root.clone();
        let rel_path = self.rel_path.clone();

        if let Ok(mut g) = items.lock() {
            g.clear();
        }
        done.store(false, Ordering::Release);
        sentinel.store(false, Ordering::Release);

        thread::Builder::new()
            .name("hjkl-picker-git-file-history".into())
            .spawn(move || scan_git_file_history(root, rel_path, items, done, sentinel, cancel))
            .ok()
    }
}
