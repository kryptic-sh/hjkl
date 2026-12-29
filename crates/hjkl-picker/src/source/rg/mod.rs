//! Ripgrep-backed content-search picker source.

mod backend;

pub use backend::{
    GrepBackend,
    RgMatch,
    detect_grep_backend,
    extract_json_string,
    extract_json_u32,
    findstr_argv,
    parse_grep_line,
    parse_rg_json_line,
};

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{
    AtomicBool,
    Ordering,
};
use std::thread::{
    self,
    JoinHandle,
};

use hjkl_buffer::View;

use crate::logic::{
    PickerAction,
    PickerLogic,
    RequeryMode,
};
use crate::preview::load_preview;

/// Source for the ripgrep content-search picker.
///
/// Bonsai-agnostic — preview returns the file contents only. The host
/// (e.g. apps/hjkl) layers syntax spans via `preview_path`.
pub struct RgSource {
    root: PathBuf,
    pub items: Arc<Mutex<Vec<RgMatch>>>,
}

impl RgSource {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            items: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

impl PickerLogic for RgSource {
    fn title(&self) -> &str {
        "grep"
    }

    fn requery_mode(&self) -> RequeryMode {
        RequeryMode::Spawn
    }

    fn item_count(&self) -> usize {
        self.items.lock().map_or(0, |g| g.len())
    }

    fn label(&self, idx: usize) -> String {
        self.items
            .lock()
            .ok()
            .and_then(|g| {
                g.get(idx).map(|m| {
                    let path = m.path.display().to_string();
                    let text = if m.text.chars().count() > 80 {
                        let cut: String = m.text.chars().take(79).collect();
                        format!("{cut}…")
                    } else {
                        m.text.clone()
                    };
                    // Two-cell prefix matches BufferSource's marker column
                    // so labels stay vertically aligned across pickers.
                    format!("  {}:{}: {}", path, m.line, text)
                })
            })
            .unwrap_or_default()
    }

    fn match_text(&self, idx: usize) -> String {
        self.label(idx)
    }

    fn has_preview(&self) -> bool {
        true
    }

    fn preview(&self, idx: usize) -> (View, String) {
        let Some((path, line)) = self
            .items
            .lock()
            .ok()
            .and_then(|g| g.get(idx).map(|m| (m.path.clone(), m.line)))
        else {
            return (View::new(), String::new());
        };
        // Sentinel: no path means rg wasn't found.
        if path.as_os_str().is_empty() {
            return (View::new(), String::new());
        }
        let abs = self.root.join(&path);
        let (content, status) = load_preview(&abs);
        if !status.is_empty() {
            return (View::from_str(&content), status);
        }

        // Render the full file; the picker's `preview_top_row` puts the
        // match line near the top of the visible window. Keeping the buffer
        // intact preserves correct gutter line numbers.
        let mut buf = View::from_str(&content);
        let match_row = (line as usize).saturating_sub(1);
        buf.set_cursor(hjkl_buffer::Position {
            row: match_row,
            col: 0,
        });
        (buf, String::new())
    }

    fn preview_path(&self, idx: usize) -> Option<PathBuf> {
        let path = self
            .items
            .lock()
            .ok()
            .and_then(|g| g.get(idx).map(|m| m.path.clone()))?;
        if path.as_os_str().is_empty() {
            return None;
        }
        Some(self.root.join(path))
    }

    fn preview_top_row(&self, idx: usize) -> usize {
        self.items
            .lock()
            .ok()
            .and_then(|g| {
                g.get(idx)
                    .map(|m| (m.line as usize).saturating_sub(1).saturating_sub(2))
            })
            .unwrap_or(0)
    }

    fn preview_match_row(&self, idx: usize) -> Option<usize> {
        self.items
            .lock()
            .ok()
            .and_then(|g| g.get(idx).map(|m| (m.line as usize).saturating_sub(1)))
    }

    fn select(&self, _idx: usize) -> PickerAction {
        // RgSource is always wrapped by an app-side source (e.g.
        // HighlightedRgSource) that overrides `select` and boxes an
        // app-specific `AppAction`. This base impl is never called directly.
        PickerAction::None
    }

    fn label_match_positions(&self, idx: usize, query: &str, label: &str) -> Option<Vec<usize>> {
        if query.is_empty() {
            return Some(Vec::new());
        }
        // Retrieve the text portion of the match so we can compute the prefix
        // length and restrict highlighting to content only.
        let text = self.items.lock().ok().and_then(|g| {
            g.get(idx).map(|m| {
                // Mirror the truncation applied in `label()`.
                if m.text.chars().count() > 80 {
                    let cut: String = m.text.chars().take(79).collect();
                    format!("{cut}\u{2026}") // U+2026 HORIZONTAL ELLIPSIS
                } else {
                    m.text.clone()
                }
            })
        })?;

        // The label is "path:line: text". Prefix char count = label char
        // count minus text char count.
        let label_chars = label.chars().count();
        let text_chars = text.chars().count();
        let prefix_len = label_chars.saturating_sub(text_chars);

        // Build regex from query: try literal compile first, fall back to
        // regex::escape for literal matching.
        let re = regex::Regex::new(query)
            .or_else(|_| regex::Regex::new(&regex::escape(query)))
            .ok()?;

        // Collect byte-offset → char-index mapping for `text` so we can
        // convert regex byte ranges to char indices.
        let char_byte_offsets: Vec<usize> =
            text.char_indices().map(|(byte_off, _)| byte_off).collect();

        let mut positions: Vec<usize> = Vec::new();
        for m in re.find_iter(&text) {
            let byte_start = m.start();
            let byte_end = m.end();
            // Find which char indices in `text` fall within [byte_start, byte_end).
            for (char_i, &byte_off) in char_byte_offsets.iter().enumerate() {
                if byte_off >= byte_start && byte_off < byte_end {
                    // Offset by prefix_len to get the char index in the label.
                    positions.push(prefix_len + char_i);
                }
            }
        }
        positions.sort_unstable();
        positions.dedup();
        Some(positions)
    }

    fn enumerate(
        &mut self,
        query: Option<&str>,
        cancel: Arc<AtomicBool>,
    ) -> Option<JoinHandle<()>> {
        // NOTE: Do NOT clear items here. The clear is deferred into the spawn
        // closure so that the previous results stay visible until the first
        // new batch arrives, preventing a flash-on-each-keystroke.
        // If the query is empty, clear synchronously (nothing to show).
        let q = match query {
            Some(q) if !q.trim().is_empty() => q.to_owned(),
            // Empty query → clear and show nothing.
            _ => {
                if let Ok(mut g) = self.items.lock() {
                    g.clear();
                }
                return None;
            }
        };

        let items = Arc::clone(&self.items);
        let root = self.root.clone();

        thread::Builder::new()
            .name("hjkl-rg-scan".into())
            .spawn(move || {
                use std::io::{BufRead, BufReader};
                use std::process::Stdio;

                let backend = detect_grep_backend();

                match backend {
                    GrepBackend::Rg => {
                        let child = std::process::Command::new("rg")
                            // Same file set the explorer and the file picker
                            // show — see `hjkl_fs::project`.
                            .args(hjkl_fs::project::RG_IGNORE_ARGS)
                            .args([
                                "--json",
                                "--no-config",
                                "--smart-case",
                                "--max-count",
                                "200",
                                "--",
                                &q,
                                root.to_str().unwrap_or("."),
                            ])
                            .stdout(Stdio::piped())
                            .stderr(Stdio::null())
                            .spawn();

                        let Ok(mut child) = child else {
                            // Spawn failed — clear stale results.
                            if let Ok(mut g) = items.lock() {
                                g.clear();
                            }
                            return;
                        };

                        let Some(stdout) = child.stdout.take() else {
                            if let Ok(mut g) = items.lock() {
                                g.clear();
                            }
                            return;
                        };

                        let reader = BufReader::new(stdout);
                        let mut batch: Vec<RgMatch> = Vec::with_capacity(32);
                        let mut total = 0usize;
                        // Cleared atomically on first push so old results
                        // remain visible during rg startup latency.
                        let mut first_push_done = false;
                        // `--max-count` is per-file; cap the overall total too
                        // so a broad pattern over a huge tree can't grow the
                        // item vec without bound (matches GREP_CAP below).
                        const RG_CAP: usize = 1000;

                        for line_result in reader.lines() {
                            if cancel.load(Ordering::Acquire) {
                                let _ = child.kill();
                                let _ = child.wait();
                                return;
                            }
                            let Ok(line) = line_result else { continue };
                            if let Some(rg_match) = parse_rg_json_line(&line, &root) {
                                batch.push(rg_match);
                                total += 1;
                                if batch.len() >= 32
                                    && let Ok(mut g) = items.lock()
                                {
                                    if !first_push_done {
                                        g.clear();
                                        first_push_done = true;
                                    }
                                    g.extend(batch.drain(..));
                                }
                                if total >= RG_CAP {
                                    let _ = child.kill();
                                    break;
                                }
                            }
                            if cancel.load(Ordering::Acquire) {
                                let _ = child.kill();
                                let _ = child.wait();
                                return;
                            }
                        }
                        // Flush the remaining batch — or clear stale results
                        // when rg exited with zero matches. Skipped when a
                        // newer requery superseded this one: `items` belongs
                        // to the new scan now, so flushing (or clearing)
                        // would clobber its fresh results.
                        if let Ok(mut g) = items.lock()
                            && !cancel.load(Ordering::Acquire)
                        {
                            if !first_push_done {
                                g.clear();
                            }
                            g.extend(batch.drain(..));
                        }
                        let _ = child.wait();
                    }

                    GrepBackend::Grep => {
                        let child = std::process::Command::new("grep")
                            .args([
                                "-rn",
                                "-E",
                                "--color=never",
                                // grep cannot read gitignore rules, so this
                                // backend only approximates `hjkl_fs::project`
                                // — `.git` is the one exclusion it can express.
                                "--exclude-dir=.git",
                                "--",
                                &q,
                                root.to_str().unwrap_or("."),
                            ])
                            .stdout(Stdio::piped())
                            .stderr(Stdio::null())
                            .spawn();

                        let Ok(mut child) = child else {
                            if let Ok(mut g) = items.lock() {
                                g.clear();
                            }
                            return;
                        };

                        let Some(stdout) = child.stdout.take() else {
                            if let Ok(mut g) = items.lock() {
                                g.clear();
                            }
                            return;
                        };

                        let reader = BufReader::new(stdout);
                        let mut batch: Vec<RgMatch> = Vec::with_capacity(32);
                        let mut total = 0usize;
                        let mut first_push_done = false;
                        const GREP_CAP: usize = 1000;

                        for line_result in reader.lines() {
                            if cancel.load(Ordering::Acquire) {
                                let _ = child.kill();
                                let _ = child.wait();
                                return;
                            }
                            let Ok(raw) = line_result else { continue };
                            if raw.is_empty() {
                                continue;
                            }
                            // Format: path:line_number:text
                            // Split on ':' from the left, first two segments
                            // are path and line number; rest is text (may
                            // contain ':'). Skip lines that don't conform
                            // (binary file warnings, etc.).
                            if let Some(m) = parse_grep_line(&raw, &root) {
                                batch.push(m);
                                total += 1;
                                if batch.len() >= 32
                                    && let Ok(mut g) = items.lock()
                                {
                                    if !first_push_done {
                                        g.clear();
                                        first_push_done = true;
                                    }
                                    g.extend(batch.drain(..));
                                }
                                if total >= GREP_CAP {
                                    let _ = child.kill();
                                    break;
                                }
                            }
                            if cancel.load(Ordering::Acquire) {
                                let _ = child.kill();
                                let _ = child.wait();
                                return;
                            }
                        }
                        // Flush / zero-match clear, skipped when superseded
                        // (see the Rg arm above for rationale).
                        if let Ok(mut g) = items.lock()
                            && !cancel.load(Ordering::Acquire)
                        {
                            if !first_push_done {
                                g.clear();
                            }
                            g.extend(batch.drain(..));
                        }
                        let _ = child.wait();
                    }

                    GrepBackend::Findstr => {
                        // Windows-native findstr — see `findstr_argv` for the
                        // invocation. Output format: path:line:text — same as
                        // grep -n, so parse_grep_line reads it too.
                        let child = std::process::Command::new("findstr")
                            .args(findstr_argv(&q, &root))
                            .stdout(Stdio::piped())
                            .stderr(Stdio::null())
                            .spawn();

                        let Ok(mut child) = child else {
                            if let Ok(mut g) = items.lock() {
                                g.clear();
                            }
                            return;
                        };

                        let Some(stdout) = child.stdout.take() else {
                            if let Ok(mut g) = items.lock() {
                                g.clear();
                            }
                            return;
                        };

                        let reader = BufReader::new(stdout);
                        let mut batch: Vec<RgMatch> = Vec::with_capacity(32);
                        let mut total = 0usize;
                        let mut first_push_done = false;
                        const FINDSTR_CAP: usize = 1000;

                        for line_result in reader.lines() {
                            if cancel.load(Ordering::Acquire) {
                                let _ = child.kill();
                                let _ = child.wait();
                                return;
                            }
                            let Ok(raw) = line_result else { continue };
                            if raw.is_empty() {
                                continue;
                            }
                            if let Some(m) = parse_grep_line(&raw, &root) {
                                batch.push(m);
                                total += 1;
                                if batch.len() >= 32
                                    && let Ok(mut g) = items.lock()
                                {
                                    if !first_push_done {
                                        g.clear();
                                        first_push_done = true;
                                    }
                                    g.extend(batch.drain(..));
                                }
                                if total >= FINDSTR_CAP {
                                    let _ = child.kill();
                                    break;
                                }
                            }
                            if cancel.load(Ordering::Acquire) {
                                let _ = child.kill();
                                let _ = child.wait();
                                return;
                            }
                        }
                        // Flush / zero-match clear, skipped when superseded
                        // (see the Rg arm above for rationale).
                        if let Ok(mut g) = items.lock()
                            && !cancel.load(Ordering::Acquire)
                        {
                            if !first_push_done {
                                g.clear();
                            }
                            g.extend(batch.drain(..));
                        }
                        let _ = child.wait();
                    }

                    GrepBackend::Neither => {
                        // No search tool found — push sentinel item.
                        // Clear first so the sentinel replaces stale results.
                        if let Ok(mut g) = items.lock() {
                            g.clear();
                            g.push(RgMatch {
                                path: PathBuf::new(),
                                line: 0,
                                _col: 0,
                                text: "no grep tool found — install ripgrep, grep, or findstr to use :rg"
                                    .into(),
                            });
                        }
                    }
                }
            })
            .ok()
    }
}
