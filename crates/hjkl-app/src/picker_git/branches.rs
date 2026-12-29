//! Local and remote branch picker.

use std::fmt::Write as _;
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
    BranchType,
    ObjectType,
    Repository,
};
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
use super::style::{
    CYAN,
    GREEN,
};
use crate::picker_action::AppAction;

// ── GitBranchPicker ───────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq)]
enum BranchKind {
    Local,
    Remote,
}

struct GitBranchItem {
    name: String,
    kind: BranchKind,
    is_head: bool,
    target_sha: Option<String>,
}

pub struct GitBranchPicker {
    root: PathBuf,
    items: Arc<Mutex<Vec<GitBranchItem>>>,
    scan_done: Arc<AtomicBool>,
    is_sentinel: Arc<AtomicBool>,
}

impl GitBranchPicker {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            items: Arc::new(Mutex::new(Vec::new())),
            scan_done: Arc::new(AtomicBool::new(false)),
            is_sentinel: Arc::new(AtomicBool::new(false)),
        }
    }
}

fn scan_git_branches(
    root: PathBuf,
    items: Arc<Mutex<Vec<GitBranchItem>>>,
    done: Arc<AtomicBool>,
    sentinel: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
) {
    let Ok(repo) = Repository::discover(&root) else {
        sentinel.store(true, Ordering::Release);
        if let Ok(mut g) = items.lock() {
            g.push(GitBranchItem {
                name: String::new(),
                kind: BranchKind::Local,
                is_head: false,
                target_sha: None,
            });
        }
        done.store(true, Ordering::Release);
        return;
    };

    let Ok(branches_iter) = repo.branches(None) else {
        sentinel.store(true, Ordering::Release);
        done.store(true, Ordering::Release);
        return;
    };

    struct RawBranch {
        name: String,
        kind: BranchKind,
        is_head: bool,
        commit_time: i64,
        sha: String,
    }

    let mut raw: Vec<RawBranch> = Vec::new();

    for result in branches_iter {
        if cancel.load(Ordering::Acquire) {
            done.store(true, Ordering::Release);
            return;
        }
        let Ok((branch, branch_type)) = result else {
            continue;
        };
        let name = match branch.name() {
            Ok(Some(n)) => n.to_owned(),
            _ => continue,
        };
        // Skip HEAD symbolic remote refs.
        if name.ends_with("/HEAD") {
            continue;
        }
        let kind = match branch_type {
            BranchType::Local => BranchKind::Local,
            BranchType::Remote => BranchKind::Remote,
        };
        let is_head = branch.is_head();
        let (commit_time, sha) = match branch.get().peel(ObjectType::Commit) {
            Ok(obj) => match obj.into_commit() {
                Ok(c) => {
                    let time = c.time().seconds();
                    let sha = c.id().to_string();
                    (time, sha)
                }
                Err(_) => (-1i64, String::new()),
            },
            Err(_) => (-1i64, String::new()),
        };
        raw.push(RawBranch {
            name,
            kind,
            is_head,
            commit_time,
            sha,
        });
        if raw.len() >= 500 {
            break;
        }
    }

    // Sort buckets:
    //   0 — HEAD
    //   1 — local, top-level (no '/' in name)
    //   2 — local, namespaced (contains '/', e.g. feature/x)
    //   3 — remote
    // Within each bucket: most-recent commit first.
    raw.sort_by(|a, b| {
        let rank = |r: &RawBranch| {
            if r.is_head {
                0u8
            } else if r.kind == BranchKind::Local {
                if r.name.contains('/') { 2u8 } else { 1u8 }
            } else {
                3u8
            }
        };
        rank(a)
            .cmp(&rank(b))
            .then_with(|| b.commit_time.cmp(&a.commit_time))
    });

    let mut parsed: Vec<GitBranchItem> = raw
        .into_iter()
        .map(|r| GitBranchItem {
            name: r.name,
            kind: r.kind,
            is_head: r.is_head,
            target_sha: if r.sha.is_empty() { None } else { Some(r.sha) },
        })
        .collect();

    if let Ok(mut g) = items.lock() {
        g.append(&mut parsed);
    }

    done.store(true, Ordering::Release);
}

impl PickerLogic for GitBranchPicker {
    fn title(&self) -> &str {
        "git branches"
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
                    let marker = if item.is_head { '*' } else { ' ' };
                    format!("  {} {}", marker, item.name)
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
        _label: &str,
    ) -> Option<Vec<(std::ops::Range<usize>, EngineStyle)>> {
        if self.is_sentinel.load(Ordering::Acquire) && idx == 0 {
            return None;
        }
        let (is_head, kind, _) = self.items.lock().ok().and_then(|g| {
            g.get(idx)
                .map(|i| (i.is_head, i.kind, i.name.chars().count()))
        })?;
        let mut out: Vec<(std::ops::Range<usize>, EngineStyle)> = Vec::new();

        // Marker at char index 2..3.
        if is_head {
            out.push((
                2..3,
                EngineStyle {
                    fg: Some(GREEN),
                    ..EngineStyle::default()
                },
            ));
        }

        // Branch name starts at char index 4.
        // Compute byte offset for char 4 to end of label.
        // We store char ranges per the PickerLogic contract.
        let name_char_start = 4usize;
        let label = self.label(idx);
        let name_char_end = label.chars().count();
        if name_char_start < name_char_end {
            let style = match kind {
                BranchKind::Local => EngineStyle {
                    fg: Some(CYAN),
                    ..EngineStyle::default()
                },
                BranchKind::Remote => EngineStyle {
                    attrs: Attrs::DIM,
                    ..EngineStyle::default()
                },
            };
            out.push((name_char_start..name_char_end, style));
        }

        Some(out)
    }

    fn preview(&self, idx: usize) -> (hjkl_buffer::View, String) {
        if self.is_sentinel.load(Ordering::Acquire) && idx == 0 {
            return (hjkl_buffer::View::new(), String::new());
        }

        let Some(target_sha) = self
            .items
            .lock()
            .ok()
            .and_then(|g| g.get(idx).and_then(|i| i.target_sha.clone()))
        else {
            return (hjkl_buffer::View::new(), String::new());
        };

        let repo = match Repository::discover(&self.root) {
            Ok(r) => r,
            Err(e) => {
                return (hjkl_buffer::View::new(), format!("git error: {e}"));
            }
        };

        let oid = match git2::Oid::from_str(&target_sha) {
            Ok(o) => o,
            Err(e) => {
                return (hjkl_buffer::View::new(), format!("git error: {e}"));
            }
        };

        let mut revwalk = match repo.revwalk() {
            Ok(r) => r,
            Err(e) => {
                return (hjkl_buffer::View::new(), format!("git error: {e}"));
            }
        };

        if let Err(e) = revwalk.push(oid) {
            return (hjkl_buffer::View::new(), format!("git error: {e}"));
        }

        let mut text = String::new();
        let mut count = 0usize;
        for oid_result in revwalk {
            let Ok(oid) = oid_result else { continue };
            let Ok(commit) = repo.find_commit(oid) else {
                continue;
            };
            let sha = commit.id().to_string();
            let short_sha = &sha[..7.min(sha.len())];
            let subject = commit.summary().ok().flatten().unwrap_or("").to_owned();
            let _ = writeln!(text, "{short_sha}  {subject}");
            count += 1;
            if count >= 30 {
                break;
            }
        }

        (hjkl_buffer::View::from_str(&text), String::new())
    }

    fn select(&self, idx: usize) -> PickerAction {
        if self.is_sentinel.load(Ordering::Acquire) && idx == 0 {
            return PickerAction::None;
        }
        match self
            .items
            .lock()
            .ok()
            .and_then(|g| g.get(idx).map(|i| i.name.clone()))
        {
            Some(name) => PickerAction::Custom(Box::new(AppAction::CheckoutBranch(name))),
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
            .name("hjkl-picker-git-branch".into())
            .spawn(move || scan_git_branches(root, items, done, sentinel, cancel))
            .ok()
    }
}
