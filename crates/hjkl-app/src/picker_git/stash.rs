//! Git stash picker.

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

use git2::Repository;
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
use super::commit::collect_diff;
use super::style::YELLOW;
use crate::picker_action::AppAction;

// ── GitStashPicker ────────────────────────────────────────────────────────

struct StashItem {
    index: usize,
    oid: git2::Oid,
    message: String,
    branch_hint: String,
}

pub struct GitStashPicker {
    root: PathBuf,
    items: Arc<Mutex<Vec<StashItem>>>,
    scan_done: Arc<AtomicBool>,
    is_sentinel: Arc<AtomicBool>,
}

impl GitStashPicker {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            items: Arc::new(Mutex::new(Vec::new())),
            scan_done: Arc::new(AtomicBool::new(false)),
            is_sentinel: Arc::new(AtomicBool::new(false)),
        }
    }
}

/// Parse branch hint from stash message.
/// "WIP on <branch>: ..." or "On <branch>: ..." → branch name.
fn parse_stash_branch(msg: &str) -> String {
    let body = msg
        .strip_prefix("WIP on ")
        .or_else(|| msg.strip_prefix("On "))
        .unwrap_or("");
    match body.find(':') {
        Some(i) => body[..i].to_string(),
        None => String::new(),
    }
}

fn scan_git_stashes(
    root: PathBuf,
    items: Arc<Mutex<Vec<StashItem>>>,
    done: Arc<AtomicBool>,
    sentinel: Arc<AtomicBool>,
    _cancel: Arc<AtomicBool>,
) {
    let Ok(mut repo) = Repository::discover(&root) else {
        sentinel.store(true, Ordering::Release);
        if let Ok(mut g) = items.lock() {
            g.push(StashItem {
                index: 0,
                oid: git2::Oid::ZERO_SHA1,
                message: String::new(),
                branch_hint: String::new(),
            });
        }
        done.store(true, Ordering::Release);
        return;
    };

    let mut collected: Vec<StashItem> = Vec::new();
    let _ = repo.stash_foreach(|index, message, oid| {
        let branch_hint = parse_stash_branch(message);
        collected.push(StashItem {
            index,
            oid: *oid,
            message: message.to_string(),
            branch_hint,
        });
        true
    });

    if collected.is_empty() {
        sentinel.store(true, Ordering::Release);
        if let Ok(mut g) = items.lock() {
            g.push(StashItem {
                index: 0,
                oid: git2::Oid::ZERO_SHA1,
                message: "no stashes".to_string(),
                branch_hint: String::new(),
            });
        }
    } else if let Ok(mut g) = items.lock() {
        g.extend(collected);
    }

    done.store(true, Ordering::Release);
}

impl PickerLogic for GitStashPicker {
    fn title(&self) -> &str {
        "git stashes"
    }

    fn preserve_source_order(&self) -> bool {
        true
    }

    fn item_count(&self) -> usize {
        self.items.lock().map_or(0, |g| g.len())
    }

    fn label(&self, idx: usize) -> String {
        if self.is_sentinel.load(Ordering::Acquire) && idx == 0 {
            let msg = self
                .items
                .lock()
                .ok()
                .and_then(|g| g.first().map(|i| i.message.clone()))
                .unwrap_or_default();
            if msg.is_empty() {
                return SENTINEL_LABEL.to_owned();
            }
            return format!("  {msg}");
        }
        self.items
            .lock()
            .ok()
            .and_then(|g| {
                g.get(idx).map(|item| {
                    let branch = if item.branch_hint.is_empty() {
                        String::new()
                    } else {
                        format!("  on {}", item.branch_hint)
                    };
                    format!("  stash@{{{}}}{}  {}", item.index, branch, item.message)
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
        let (stash_idx, branch_hint) = self
            .items
            .lock()
            .ok()
            .and_then(|g| g.get(idx).map(|i| (i.index, i.branch_hint.clone())))?;
        let index_str = format!("stash@{{{stash_idx}}}");
        let index_len = index_str.chars().count();
        let mut out: Vec<(std::ops::Range<usize>, EngineStyle)> = Vec::new();
        // "  stash@{N}" — index starts at char 2.
        let index_start = 2usize;
        let index_end = index_start + index_len;
        out.push((
            index_start..index_end,
            EngineStyle {
                fg: Some(YELLOW),
                ..EngineStyle::default()
            },
        ));
        if !branch_hint.is_empty() {
            // "  on <branch>" — 2 chars gap after index
            let branch_label = format!("  on {branch_hint}");
            let branch_start = index_end;
            let branch_end = branch_start + branch_label.chars().count();
            out.push((
                branch_start..branch_end,
                EngineStyle {
                    attrs: Attrs::DIM,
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

        let oid = match self
            .items
            .lock()
            .ok()
            .and_then(|g| g.get(idx).map(|i| i.oid))
        {
            Some(o) if o != git2::Oid::ZERO_SHA1 => o,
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

        let commit = match repo.find_commit(oid) {
            Ok(c) => c,
            Err(e) => {
                return (hjkl_buffer::View::new(), format!("git error: {e}"));
            }
        };

        // Diff stash commit tree against parent 0 (HEAD at stash time).
        let diff_text = if let Ok(parent) = commit.parent(0) {
            let parent_tree = parent.tree().ok();
            let stash_tree = commit.tree().ok();
            match repo.diff_tree_to_tree(parent_tree.as_ref(), stash_tree.as_ref(), None) {
                Ok(d) => collect_diff(d),
                Err(_) => String::new(),
            }
        } else {
            String::new()
        };

        (hjkl_buffer::View::from_str(&diff_text), String::new())
    }

    fn select(&self, idx: usize) -> PickerAction {
        if self.is_sentinel.load(Ordering::Acquire) && idx == 0 {
            return PickerAction::None;
        }
        match self
            .items
            .lock()
            .ok()
            .and_then(|g| g.get(idx).map(|i| i.index))
        {
            Some(stash_idx) => PickerAction::Custom(Box::new(AppAction::StashApply(stash_idx))),
            None => PickerAction::None,
        }
    }

    fn handle_key(&self, idx: usize, key: hjkl_engine::Input) -> Option<PickerAction> {
        if self.is_sentinel.load(Ordering::Acquire) && idx == 0 {
            return None;
        }
        let stash_idx = self
            .items
            .lock()
            .ok()
            .and_then(|g| g.get(idx).map(|i| i.index))?;
        // Alt+P / Alt+D so plain p/d stay free for filter input.
        if !key.alt {
            return None;
        }
        match key.key {
            hjkl_engine::Key::Char('p') => Some(PickerAction::Custom(Box::new(
                AppAction::StashPop(stash_idx),
            ))),
            hjkl_engine::Key::Char('d') => Some(PickerAction::Custom(Box::new(
                AppAction::StashDrop(stash_idx),
            ))),
            _ => None,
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
            .name("hjkl-picker-git-stash".into())
            .spawn(move || scan_git_stashes(root, items, done, sentinel, cancel))
            .ok()
    }
}
