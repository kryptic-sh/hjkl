//! Git remotes picker.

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

use git2::Repository;
use hjkl_engine::types::{
    Attrs,
    Style as EngineStyle,
};
use hjkl_picker::{
    PickerAction,
    PickerLogic,
};

use super::style::YELLOW;
use crate::picker_action::AppAction;

// ── GitRemotesPicker ──────────────────────────────────────────────────────

struct RemoteItem {
    name: String,
    url: String,
    branch_count: usize,
}

pub struct GitRemotesPicker {
    root: PathBuf,
    items: Arc<Mutex<Vec<RemoteItem>>>,
    scan_done: Arc<AtomicBool>,
    is_sentinel: Arc<AtomicBool>,
}

impl GitRemotesPicker {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            items: Arc::new(Mutex::new(Vec::new())),
            scan_done: Arc::new(AtomicBool::new(false)),
            is_sentinel: Arc::new(AtomicBool::new(false)),
        }
    }
}

fn scan_git_remotes(
    root: PathBuf,
    items: Arc<Mutex<Vec<RemoteItem>>>,
    done: Arc<AtomicBool>,
    sentinel: Arc<AtomicBool>,
    _cancel: Arc<AtomicBool>,
) {
    let Ok(repo) = Repository::discover(&root) else {
        sentinel.store(true, Ordering::Release);
        if let Ok(mut g) = items.lock() {
            g.push(RemoteItem {
                name: "no remotes".to_string(),
                url: String::new(),
                branch_count: 0,
            });
        }
        done.store(true, Ordering::Release);
        return;
    };

    let Ok(names) = repo.remotes() else {
        sentinel.store(true, Ordering::Release);
        if let Ok(mut g) = items.lock() {
            g.push(RemoteItem {
                name: "no remotes".to_string(),
                url: String::new(),
                branch_count: 0,
            });
        }
        done.store(true, Ordering::Release);
        return;
    };

    let mut remotes: Vec<RemoteItem> = Vec::new();
    for name in names.iter().filter_map(|r| r.ok().flatten()) {
        if let Ok(remote) = repo.find_remote(name) {
            let url = remote.url().unwrap_or("").to_string();
            let prefix = format!("refs/remotes/{name}/");
            let branch_count = repo
                .references_glob(&format!("{prefix}*"))
                .map_or(0, |iter| iter.count());
            remotes.push(RemoteItem {
                name: name.to_string(),
                url,
                branch_count,
            });
        }
    }

    if remotes.is_empty() {
        sentinel.store(true, Ordering::Release);
        if let Ok(mut g) = items.lock() {
            g.push(RemoteItem {
                name: "no remotes".to_string(),
                url: String::new(),
                branch_count: 0,
            });
        }
        done.store(true, Ordering::Release);
        return;
    }

    remotes.sort_by(|a, b| a.name.cmp(&b.name));

    if let Ok(mut g) = items.lock() {
        g.extend(remotes);
    }

    done.store(true, Ordering::Release);
}

impl PickerLogic for GitRemotesPicker {
    fn title(&self) -> &str {
        "git remotes"
    }

    fn preserve_source_order(&self) -> bool {
        true
    }

    fn item_count(&self) -> usize {
        self.items.lock().map_or(0, |g| g.len())
    }

    fn label(&self, idx: usize) -> String {
        if self.is_sentinel.load(Ordering::Acquire) && idx == 0 {
            let name = self
                .items
                .lock()
                .ok()
                .and_then(|g| g.first().map(|i| i.name.clone()))
                .unwrap_or_default();
            return format!("  {name}");
        }
        self.items
            .lock()
            .ok()
            .and_then(|g| {
                g.get(idx)
                    .map(|item| format!("  {}  ↑{}  {}", item.name, item.branch_count, item.url))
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
        let (name_len, branch_count) = self
            .items
            .lock()
            .ok()
            .and_then(|g| g.get(idx).map(|i| (i.name.chars().count(), i.branch_count)))?;
        let mut out: Vec<(std::ops::Range<usize>, EngineStyle)> = Vec::new();
        // Name in yellow: "  <name>"
        let name_start = 2usize;
        let name_end = name_start + name_len;
        out.push((
            name_start..name_end,
            EngineStyle {
                fg: Some(YELLOW),
                ..EngineStyle::default()
            },
        ));
        // Branch count dim: "  ↑N" — ↑ is 3 bytes (U+2191), count digits vary.
        // char positions: name_end, then 2 spaces, then ↑, then digits.
        // We work in chars: ↑ is 1 char.
        let count_arrow_start = name_end + 2; // "  "
        let count_str = format!("↑{branch_count}");
        let count_end = count_arrow_start + count_str.chars().count();
        out.push((
            count_arrow_start..count_end,
            EngineStyle {
                attrs: Attrs::DIM,
                ..EngineStyle::default()
            },
        ));
        Some(out)
    }

    fn preview(&self, idx: usize) -> (hjkl_buffer::View, String) {
        if self.is_sentinel.load(Ordering::Acquire) && idx == 0 {
            return (hjkl_buffer::View::new(), String::new());
        }

        let Some((name, url)) = self
            .items
            .lock()
            .ok()
            .and_then(|g| g.get(idx).map(|i| (i.name.clone(), i.url.clone())))
        else {
            return (hjkl_buffer::View::new(), String::new());
        };

        let repo = match Repository::discover(&self.root) {
            Ok(r) => r,
            Err(e) => {
                return (hjkl_buffer::View::new(), format!("git error: {e}"));
            }
        };

        let mut body = format!("Remote: {name}\nURL:    {url}\n\nBranches:\n");
        let prefix = format!("refs/remotes/{name}/");
        if let Ok(iter) = repo.references_glob(&format!("{prefix}*")) {
            let mut count = 0usize;
            for r in iter.flatten() {
                let short = r
                    .shorthand()
                    .map_or_else(|_| r.name().unwrap_or("").to_string(), |s| s.to_string());
                if short.ends_with("/HEAD") {
                    continue;
                }
                let _ = writeln!(body, "  {short}");
                count += 1;
                if count >= 50 {
                    body.push_str("  ...\n");
                    break;
                }
            }
            if count == 0 {
                body.push_str("  (none fetched yet)\n");
            }
        }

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
            .and_then(|g| g.get(idx).map(|i| i.name.clone()))
        {
            Some(name) => PickerAction::Custom(Box::new(AppAction::FetchRemote(name))),
            None => PickerAction::None,
        }
    }

    fn requery_mode(&self) -> hjkl_picker::RequeryMode {
        hjkl_picker::RequeryMode::FilterInMemory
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
            .name("hjkl-picker-git-remotes".into())
            .spawn(move || scan_git_remotes(root, items, done, sentinel, cancel))
            .ok()
    }
}
