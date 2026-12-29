//! Git tags picker.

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
    Repository,
    Time,
};
use hjkl_engine::types::Style as EngineStyle;
use hjkl_picker::{
    PickerAction,
    PickerLogic,
};

use super::commit::{
    days_to_ymd,
    render_commit,
};
use super::style::YELLOW;
use crate::picker_action::AppAction;

// ── GitTagsPicker ─────────────────────────────────────────────────────────

struct TagItem {
    name: String,
    target_oid: git2::Oid,
    message: String,
    tagger: Option<(String, i64)>,
}

pub struct GitTagsPicker {
    root: PathBuf,
    items: Arc<Mutex<Vec<TagItem>>>,
    scan_done: Arc<AtomicBool>,
    is_sentinel: Arc<AtomicBool>,
}

impl GitTagsPicker {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            items: Arc::new(Mutex::new(Vec::new())),
            scan_done: Arc::new(AtomicBool::new(false)),
            is_sentinel: Arc::new(AtomicBool::new(false)),
        }
    }
}

fn format_tag_time(secs: i64) -> String {
    let t = Time::new(secs, 0);
    let adjusted = t.seconds();
    let (year, month, day, _weekday) = days_to_ymd(adjusted.div_euclid(86400));
    let months = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let mon_str = months.get((month - 1) as usize).copied().unwrap_or("???");
    format!("{day} {mon_str} {year}")
}

fn scan_git_tags(
    root: PathBuf,
    items: Arc<Mutex<Vec<TagItem>>>,
    done: Arc<AtomicBool>,
    sentinel: Arc<AtomicBool>,
    _cancel: Arc<AtomicBool>,
) {
    let Ok(repo) = Repository::discover(&root) else {
        sentinel.store(true, Ordering::Release);
        if let Ok(mut g) = items.lock() {
            g.push(TagItem {
                name: "no tags".to_string(),
                target_oid: git2::Oid::ZERO_SHA1,
                message: String::new(),
                tagger: None,
            });
        }
        done.store(true, Ordering::Release);
        return;
    };

    let mut tags: Vec<TagItem> = Vec::new();
    let _ = repo.tag_foreach(|oid, name_bytes| {
        let name = String::from_utf8_lossy(name_bytes)
            .strip_prefix("refs/tags/")
            .unwrap_or("")
            .to_string();
        if name.is_empty() {
            return true;
        }
        let (target_oid, message, tagger) = if let Ok(tag) = repo.find_tag(oid) {
            let target = tag.target_id();
            let msg = tag
                .message()
                .ok()
                .flatten()
                .unwrap_or("")
                .trim()
                .to_string();
            let sig = tag
                .tagger()
                .map(|s| (s.name().unwrap_or("").to_string(), s.when().seconds()));
            (target, msg, sig)
        } else {
            (oid, String::new(), None)
        };
        tags.push(TagItem {
            name,
            target_oid,
            message,
            tagger,
        });
        true
    });

    if tags.is_empty() {
        sentinel.store(true, Ordering::Release);
        if let Ok(mut g) = items.lock() {
            g.push(TagItem {
                name: "no tags".to_string(),
                target_oid: git2::Oid::ZERO_SHA1,
                message: String::new(),
                tagger: None,
            });
        }
        done.store(true, Ordering::Release);
        return;
    }

    tags.sort_by(|a, b| {
        let ta = a.tagger.as_ref().map_or(0, |(_, t)| *t);
        let tb = b.tagger.as_ref().map_or(0, |(_, t)| *t);
        tb.cmp(&ta).then(b.name.cmp(&a.name))
    });

    if let Ok(mut g) = items.lock() {
        g.extend(tags);
    }

    done.store(true, Ordering::Release);
}

impl PickerLogic for GitTagsPicker {
    fn title(&self) -> &str {
        "git tags"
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
                g.get(idx).map(|item| {
                    if item.message.is_empty() {
                        format!("  {}", item.name)
                    } else {
                        format!("  {}  {}", item.name, item.message)
                    }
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
        let name_len = self
            .items
            .lock()
            .ok()
            .and_then(|g| g.get(idx).map(|i| i.name.chars().count()))?;
        let mut out: Vec<(std::ops::Range<usize>, EngineStyle)> = Vec::new();
        let name_start = 2usize;
        let name_end = name_start + name_len;
        out.push((
            name_start..name_end,
            EngineStyle {
                fg: Some(YELLOW),
                ..EngineStyle::default()
            },
        ));
        Some(out)
    }

    fn preview(&self, idx: usize) -> (hjkl_buffer::View, String) {
        if self.is_sentinel.load(Ordering::Acquire) && idx == 0 {
            return (hjkl_buffer::View::new(), String::new());
        }

        let Some((target_oid, tag_name, tag_message, tag_tagger)) =
            self.items.lock().ok().and_then(|g| {
                g.get(idx).map(|i| {
                    (
                        i.target_oid,
                        i.name.clone(),
                        i.message.clone(),
                        i.tagger.clone(),
                    )
                })
            })
        else {
            return (hjkl_buffer::View::new(), String::new());
        };

        let repo = match Repository::discover(&self.root) {
            Ok(r) => r,
            Err(e) => {
                return (hjkl_buffer::View::new(), format!("git error: {e}"));
            }
        };

        let commit = match repo
            .find_object(target_oid, None)
            .and_then(|o| o.peel_to_commit())
        {
            Ok(c) => c,
            Err(e) => {
                return (hjkl_buffer::View::new(), format!("git error: {e}"));
            }
        };

        let commit_body = render_commit(&repo, &commit);

        let body = if !tag_message.is_empty() || tag_tagger.is_some() {
            let mut header = format!("Tag: {tag_name}\n");
            if let Some((tagger_name, tagger_secs)) = tag_tagger {
                let _ = writeln!(header, "Tagger: {tagger_name}");
                let _ = writeln!(header, "Date:   {}", format_tag_time(tagger_secs));
            }
            if !tag_message.is_empty() {
                header.push('\n');
                for line in tag_message.lines() {
                    header.push_str("    ");
                    header.push_str(line);
                    header.push('\n');
                }
            }
            header.push_str("\n--- COMMIT ---\n\n");
            header + &commit_body
        } else {
            commit_body
        };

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
            Some(name) => PickerAction::Custom(Box::new(AppAction::CheckoutTag(name))),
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
            .name("hjkl-picker-git-tags".into())
            .spawn(move || scan_git_tags(root, items, done, sentinel, cancel))
            .ok()
    }
}
