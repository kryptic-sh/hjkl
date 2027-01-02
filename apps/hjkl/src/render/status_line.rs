//! The one-row status line.

use std::borrow::Cow;

use hjkl_engine::Query;
use hjkl_prompt_tui::{
    PromptTheme,
    build_prompt_line,
};
use hjkl_statusline::{
    Bar,
    Color as SlColor,
    Segment as SlSegment,
    StatusTheme,
    Style as SlStyle,
    StyleExt,
    dirty_segment,
    filename_segment,
    loading_segment,
    mode_segment,
    pending_segment,
    search_count_segment,
    truncate_filename,
};
use hjkl_vim::VimEditorExt;
use ratatui::{
    Frame,
    style::{
        Modifier,
        Style,
    },
    text::{
        Line,
        Span,
    },
    widgets::Paragraph,
};

use super::ratatui_rgb_to_sl;
use crate::app::{
    App,
    DiagSeverity,
    DiskState,
};

/// Build a `StatusTheme` from the app's `UiTheme`.
///
/// `StatusTheme` is `#[non_exhaustive]`; construct via `Default` + field mutation
/// so new colour slots added upstream don't break this site.
fn app_status_theme(app: &App) -> StatusTheme {
    let ui = &app.theme.ui;
    let mut t = StatusTheme::default();
    t.bg = ratatui_rgb_to_sl(ui.surface_bg);
    t.fg = ratatui_rgb_to_sl(ui.text);
    t.fill_bg = ratatui_rgb_to_sl(ui.panel_bg);
    t.mode_normal_bg = ratatui_rgb_to_sl(ui.mode_normal_bg);
    t.mode_normal_fg = ratatui_rgb_to_sl(ui.on_accent);
    t.mode_insert_bg = ratatui_rgb_to_sl(ui.mode_insert_bg);
    t.mode_insert_fg = ratatui_rgb_to_sl(ui.on_accent);
    t.mode_visual_bg = ratatui_rgb_to_sl(ui.mode_visual_bg);
    t.mode_visual_fg = ratatui_rgb_to_sl(ui.on_accent);
    t.dirty_fg = ratatui_rgb_to_sl(ui.status_dirty_marker);
    t.readonly_fg = ratatui_rgb_to_sl(ui.text);
    t.new_file_fg = ratatui_rgb_to_sl(ui.text);
    t.recording_bg = ratatui_rgb_to_sl(ui.recording_bg);
    t.recording_fg = ratatui_rgb_to_sl(ui.recording_fg);
    t
}

/// Build the normal-mode status bar as a ratatui [`Line`].
///
/// Populates the left and right segments of a `Bar` from app state and converts
/// it with `hjkl_statusline_tui::to_line`.
pub fn build_normal_status_bar(app: &App, width: u16) -> Line<'static> {
    let theme = app_status_theme(app);
    let ui = &app.theme.ui;
    let mode = app.mode_label();

    let mut bar = Bar {
        fill_style: SlStyle::default_style()
            .bg(ratatui_rgb_to_sl(ui.panel_bg))
            .fg(ratatui_rgb_to_sl(ui.text)),
        ..Default::default()
    };

    // Note: recording @r is handled in build_status_line as a full-line
    // takeover (vim bottom-line behaviour). It never reaches this path.
    push_mode_segments(&mut bar, app, mode, &theme);

    let (raw_filename, suffix) = filename_and_suffix(app);

    let position = position_text(app);

    let extras = left_extras(app, &theme);

    let avail_for_name = name_width(app, width, mode, &suffix, &position, &extras);
    let filename = truncate_filename(&raw_filename, avail_for_name);

    bar.left.push(filename_segment(&filename, &suffix, &theme));

    push_extra_segments(&mut bar, app, extras, &theme, ui);

    push_right_segments(&mut bar, position, ui);

    hjkl_statusline_tui::to_line(&bar, width)
}

/// Push the mode block and, while a count or an operator is pending, its block.
fn push_mode_segments(bar: &mut Bar, app: &App, mode: &str, theme: &StatusTheme) {
    bar.left.push(mode_segment(mode, theme));

    {
        let pc = app.active_editor().pending_count();
        let po = app.active_editor().pending_op();
        let po_str = po.map(|s| s.to_string());
        if let Some(seg) = pending_segment(pc.map(|n| n as u64), po_str.as_deref(), theme) {
            bar.left.push(seg);
        }
    }
}

/// The active buffer's file name, and the tags that follow it.
fn filename_and_suffix(app: &App) -> (Cow<'_, str>, String) {
    let ro_tag = if app.active_editor().is_readonly() {
        " [RO]"
    } else {
        ""
    };
    let new_tag = if app.active().is_new_file {
        " [New File]"
    } else {
        ""
    };
    let disk_tag = match app.active().disk_state {
        DiskState::DeletedOnDisk => " [deleted]",
        DiskState::ChangedOnDisk => " [changed on disk]",
        DiskState::Synced => "",
    };
    let untracked_tag = if app.active().is_untracked && !app.active().is_new_file {
        " [Untracked]"
    } else {
        ""
    };
    let raw_filename: Cow<str> = app
        .active()
        .filename
        .as_ref()
        .and_then(|p| p.to_str())
        .map_or(Cow::Borrowed("[No Name]"), Cow::Borrowed);
    let suffix = format!("{ro_tag}{new_tag}{disk_tag}{untracked_tag}");

    (raw_filename, suffix)
}

/// The text of the two right-side blocks.
struct PositionText {
    pos_content: String,
    pct_content: String,
}

/// Where the cursor is: line and column, and how far down the buffer that is.
fn position_text(app: &App) -> PositionText {
    let (row, col) = app.active_editor().cursor();
    let line_count = app.active_editor().buffer().line_count() as usize;

    let pos_content = format!(" {}:{} ", row + 1, col + 1);
    let pct_content = {
        let pct = ((row + 1) * 100).checked_div(line_count).unwrap_or(0);
        format!(" {pct}% ")
    };

    PositionText {
        pos_content,
        pct_content,
    }
}

/// What the left-side blocks after the file name show.
struct LeftExtras {
    loading_label: String,
    diag_count_content: String,
    diag_fg: SlColor,
    search_count_content: String,
    dirty_content: &'static str,
}

/// Read the loading, diagnostic, search count and dirty blocks, before the
/// file name is cut to the room they leave.
fn left_extras(app: &App, theme: &StatusTheme) -> LeftExtras {
    let loading_label = loading_label(app);

    let (diag_count_content, diag_fg) = diag_count(app, theme);

    // Search count content.
    let search_count_content: String = search_count(app)
        .map(|(idx, total)| format!(" [{idx}/{total}] "))
        .unwrap_or_default();

    // Dirty marker content.
    let dirty_content = if app.active_is_dirty() { " ● " } else { "" };

    LeftExtras {
        loading_label,
        diag_count_content,
        diag_fg,
        search_count_content,
        dirty_content,
    }
}

/// The label of the loading block, empty when nothing is loading. Its length
/// is reserved before the block is built.
fn loading_label(app: &App) -> String {
    if !app.lsp_pending.is_empty() {
        let label = app
            .lsp_pending
            .values()
            .next()
            .map_or("request", |p| match p {
                crate::app::LspPendingRequest::GotoDefinition { .. } => "definition",
                crate::app::LspPendingRequest::GotoDeclaration { .. } => "declaration",
                crate::app::LspPendingRequest::GotoTypeDefinition { .. } => "type definition",
                crate::app::LspPendingRequest::GotoImplementation { .. } => "implementation",
                crate::app::LspPendingRequest::GotoReferences { .. } => "references",
                crate::app::LspPendingRequest::Hover { .. } => "hover",
                crate::app::LspPendingRequest::Completion { .. } => "completion",
                crate::app::LspPendingRequest::CodeAction { .. } => "code action",
                crate::app::LspPendingRequest::Rename { .. } => "rename",
                _ => "request",
            });
        format!("{} LSP:{label}", hjkl_editor_tui::spinner::frame())
    } else {
        let names = app.directory.in_flight_names();
        match names.len() {
            0 => String::new(),
            1 => format!("{} grammar:{}", hjkl_editor_tui::spinner::frame(), names[0]),
            n => format!(
                "{} grammar:{} +{}",
                hjkl_editor_tui::spinner::frame(),
                names[0],
                n - 1
            ),
        }
    }
}

/// Diag count content + segment color, computed in ONE pass over the
/// active slot's diagnostics. The two used to scan the whole list
/// separately — the tally here, and severity-presence `.any()` checks in
/// the segment builder. One scan per frame instead of two.
fn diag_count(app: &App, theme: &StatusTheme) -> (String, SlColor) {
    let diags = &app.active().lsp_diags;
    if diags.is_empty() {
        (String::new(), theme.diag_hint_fg)
    } else {
        let (mut e, mut w2, mut i, mut h) = (0usize, 0usize, 0usize, 0usize);
        for d in diags {
            match d.severity {
                DiagSeverity::Error => e += 1,
                DiagSeverity::Warning => w2 += 1,
                DiagSeverity::Info => i += 1,
                DiagSeverity::Hint => h += 1,
            }
        }
        let mut parts = Vec::new();
        if e > 0 {
            parts.push(format!("E:{e}"));
        }
        if w2 > 0 {
            parts.push(format!("W:{w2}"));
        }
        if i > 0 {
            parts.push(format!("I:{i}"));
        }
        if h > 0 {
            parts.push(format!("H:{h}"));
        }
        let content = if parts.is_empty() {
            String::new()
        } else {
            format!(" {} ", parts.join(" "))
        };
        // Highest severity present wins the color, mirroring the old
        // `.any()` presence checks (counts are equivalent: each diag has
        // exactly one severity).
        let fg = if e > 0 {
            theme.diag_error_fg
        } else if w2 > 0 {
            theme.diag_warning_fg
        } else if i > 0 {
            theme.diag_info_fg
        } else {
            theme.diag_hint_fg
        };
        (content, fg)
    }
}

/// The columns left for the file name once every other block, and the suffix
/// after the name, have theirs.
fn name_width(
    app: &App,
    width: u16,
    mode: &str,
    suffix: &str,
    position: &PositionText,
    extras: &LeftExtras,
) -> usize {
    let PositionText {
        pos_content,
        pct_content,
    } = position;
    let LeftExtras {
        loading_label,
        diag_count_content,
        search_count_content,
        dirty_content,
        ..
    } = extras;

    // Reserve space for all right-side blocks + filename padding + suffix
    // to determine how many chars the filename itself can occupy.
    // The blocks are counted in chars, which are columns only while they hold no
    // wide character.
    //
    // Compute available chars for filename:
    // total = left_fixed + " " + name + suffix + " " + dirty + search + diag + loading + pos + pct
    // Note: rec_chars omitted — recording is a full-line takeover handled in
    // build_status_line and never reaches this function.
    let w = width as usize;
    let mode_chars = mode.chars().count() + 2; // " MODE "
    let pending_chars = {
        let pc = app.active_editor().pending_count();
        let po = app.active_editor().pending_op();
        match (pc, po) {
            (Some(n), Some(op)) => format!(" {n}{op} ").chars().count(),
            (Some(n), None) => format!(" {n} ").chars().count(),
            (None, Some(op)) => format!(" {op} ").chars().count(),
            (None, None) => 0,
        }
    };
    let right_chars = pos_content.chars().count() + pct_content.chars().count();
    let loading_chars = if loading_label.is_empty() {
        0
    } else {
        loading_label.chars().count() + 2 // " ... "
    };
    let reserved = mode_chars
        + pending_chars
        + 2 // " name "
        + suffix.chars().count()
        + dirty_content.chars().count()
        + search_count_content.chars().count()
        + diag_count_content.chars().count()
        + loading_chars
        + right_chars;
    w.saturating_sub(reserved)
}

/// Push the blocks that follow the file name on the left: dirty, search count,
/// diagnostics and loading.
fn push_extra_segments(
    bar: &mut Bar,
    app: &App,
    extras: LeftExtras,
    theme: &StatusTheme,
    ui: &crate::theme::UiTheme,
) {
    let LeftExtras {
        loading_label,
        diag_count_content,
        diag_fg,
        search_count_content,
        ..
    } = extras;

    if let Some(seg) = dirty_segment(app.active_is_dirty(), theme) {
        bar.left.push(seg);
    }

    if !search_count_content.is_empty() {
        bar.left.push(search_count_segment(
            0, // dummy — the content is replaced below
            0, theme,
        ));
        // Replace last segment with the actual pre-formatted content.
        if let Some(SlSegment::Text { content, .. }) = bar.left.last_mut() {
            *content = search_count_content.into();
        }
    }

    if !diag_count_content.is_empty() {
        // Color by highest severity, from `StatusTheme`: `app_status_theme`
        // leaves the diagnostic colours at their defaults.
        // `diag_fg` was computed in the same pass as `diag_count_content`,
        // in `diag_count`, so this does not re-scan the diagnostics.
        bar.left.push(SlSegment::Text {
            content: diag_count_content.into(),
            style: SlStyle::default_style()
                .bg(ratatui_rgb_to_sl(ui.surface_bg))
                .fg(diag_fg),
        });
    }

    if !loading_label.is_empty() {
        bar.left.push(loading_segment(&loading_label, "", theme));
        // Fix content: loading_segment adds " frame label " but we want " frame+label "
        if let Some(SlSegment::Text { content, .. }) = bar.left.last_mut() {
            *content = format!(" {loading_label} ").into();
        }
    }
}

/// Push the right-side blocks: the position, then the percentage.
fn push_right_segments(bar: &mut Bar, position: PositionText, ui: &crate::theme::UiTheme) {
    let PositionText {
        pos_content,
        pct_content,
    } = position;

    bar.right.push(SlSegment::Text {
        content: pos_content.into(),
        style: SlStyle::default_style()
            .bg(ratatui_rgb_to_sl(ui.surface_bg))
            .fg(ratatui_rgb_to_sl(ui.text)),
    });
    bar.right.push(SlSegment::Text {
        content: pct_content.into(),
        style: SlStyle::default_style()
            .bg(ratatui_rgb_to_sl(ui.mode_normal_bg))
            .fg(ratatui_rgb_to_sl(ui.on_accent))
            .bold(),
    });
}

/// Build a [`PromptTheme`] from the app's [`crate::theme::UiTheme`].
///
/// Maps the form color slots to the corresponding `PromptTheme` fields so that
/// wildmenu and prompt-bar rendering respect the user's configured palette.
fn prompt_theme(ui: &crate::theme::UiTheme) -> PromptTheme {
    PromptTheme::new(
        ui.form_insert_bg,
        ui.form_normal_bg,
        ui.text,
        ui.form_tag_insert_fg,
        ui.form_tag_normal_fg,
        ui.panel_bg,
        ui.text,
        ui.picker_selection_bg,
    )
}

/// Render the one-row status line.
///
/// When the user is typing a `:` command or a `/`/`?` search, the status
/// area shows the prompt instead of the normal mode/file/cursor info, and
/// the terminal cursor is moved to the insertion point.
pub(super) fn status_line(frame: &mut Frame, app: &App, area: ratatui::layout::Rect) {
    let (status, cursor_col) = build_status_line(app, area.width);
    let paragraph = Paragraph::new(status);
    frame.render_widget(paragraph, area);

    // Move the terminal cursor to the insertion point in the prompt row.
    if let Some(col) = cursor_col {
        frame.set_cursor_position((area.x + col, area.y));
    }
}

/// Memoised match set for [`search_count`]. Stored in a
/// `RefCell` on `App` so the render path (taking `&App`) can refresh
/// it without restructuring callers.
///
/// The key deliberately excludes the cursor: the scan result depends only
/// on the buffer contents and the pattern, so a cursor move must not evict
/// it. The `[idx/total]` index is derived per frame from `match_starts`
/// with a binary search.
#[derive(Debug, Clone)]
pub struct SearchCountCache {
    pub buffer_id: crate::syntax::BufferId,
    pub dirty_gen: u64,
    pub pattern: String,
    /// Ascending byte offsets of each match start within
    /// `Buffer::content_joined`, truncated at `MATCH_CAP`.
    pub match_starts: Vec<usize>,
}

/// Upper bound on matches tracked by [`search_count`] — keeps the scan and
/// the cached offset vector bounded on huge files. Both `idx` and `total`
/// saturate here; the status line renders the capped numbers verbatim.
const MATCH_CAP: usize = 10_000;

/// Count search matches in the buffer and return `(current_idx, total)`.
/// `current_idx` is 1-based (the match the cursor is on or just passed).
/// Returns `None` when no pattern is active or there are no matches.
/// Caps at [`MATCH_CAP`] matches to avoid stalling on huge files.
///
/// The *match set* is memoised on `App::search_count_cache` keyed by
/// `(buffer_id, dirty_gen, pattern_text)` — deliberately NOT the cursor,
/// which used to evict the entry on every motion and re-scan the whole
/// document each frame while a pattern was armed. On a miss the scan walks
/// `Buffer::content_joined` (cached `Arc<String>`) once with regex's
/// SIMD-fast `find_iter` and keeps only the match start offsets.
///
/// Per frame all that remains is mapping the cursor to a global byte
/// offset (O(log N) rope lookups) and a `partition_point` over the cached
/// offsets (O(log matches)).
pub fn search_count(app: &App) -> Option<(usize, usize)> {
    let st = app.active_editor().search_state();
    let pat = st.pattern.as_ref()?;
    let pattern_str = pat.as_str();

    let buf = app.active_editor().buffer();
    let buffer_id = app.active().buffer_id;
    let dirty_gen = buf.dirty_gen();
    let (cursor_row, cursor_col) = app.active_editor().cursor();

    // `cursor_col` is a char index; regex match offsets are bytes. Map the
    // cursor to a global byte offset with rope lookups only — no full scan,
    // and no per-line `String` materialisation.
    let rope = buf.rope();
    let len_lines = rope.len_lines();
    let cursor_global_byte = {
        let row = cursor_row.min(len_lines);
        let byte_in_row = if cursor_row < len_lines {
            let line = rope.line(cursor_row);
            // Exclude the line's trailing newline: a cursor column can never
            // sit on it, and the old code measured against a `\n`-stripped
            // line.
            let chars = line.len_chars();
            let chars_excl_nl = if chars > 0 && line.char(chars - 1) == '\n' {
                chars - 1
            } else {
                chars
            };
            line.char_to_byte(cursor_col.min(chars_excl_nl))
        } else {
            0
        };
        rope.line_to_byte(row) + byte_in_row
    };

    let mut cache = app.search_count_cache.borrow_mut();
    let hit = cache.as_ref().is_some_and(|c| {
        c.buffer_id == buffer_id && c.dirty_gen == dirty_gen && c.pattern == pattern_str
    });
    if !hit {
        // Single shared `Arc<String>` of the whole document — cached against
        // `dirty_gen`, so calling content_joined here costs an `Arc::clone`.
        let content = buf.content_joined();
        let mut match_starts = Vec::new();
        for m in pat.find_iter(&content) {
            match_starts.push(m.start());
            if match_starts.len() >= MATCH_CAP {
                break;
            }
        }
        *cache = Some(SearchCountCache {
            buffer_id,
            dirty_gen,
            pattern: pattern_str.to_string(),
            match_starts,
        });
    }

    let starts = &cache.as_ref()?.match_starts;
    if starts.is_empty() {
        return None;
    }
    // `find_iter` yields non-overlapping matches in ascending order, so the
    // count of starts at-or-before the cursor IS the 1-based index of the
    // last such match (0 when the cursor precedes them all).
    let current_idx = starts.partition_point(|&s| s <= cursor_global_byte);
    Some((current_idx, starts.len()))
}

/// The prompt being typed in (`:`, `!`, `/` or `?`), with the column of its
/// cursor.
fn typed_prompt_row(app: &App, width: u16) -> Option<(Line<'static>, Option<u16>)> {
    // ── Command prompt (`:`) ─────────────────────────────────────────────────
    if let Some(ref field) = app.command_field {
        let text = field.text();
        let display: String = text.lines().next().unwrap_or("").to_string();
        let content = format!(":{display}");
        let (_, ccol) = field.cursor();
        let cursor_col = 1u16 + ccol as u16;
        let theme = prompt_theme(&app.theme.ui);
        return Some((
            build_prompt_line(&content, field.coarse_mode(), &theme, width),
            Some(cursor_col),
        ));
    }

    // ── Filter prompt (`!`) ───────────────────────────────────────────────────
    if let Some(ref field) = app.filter_field {
        let text = field.text();
        let display: String = text.lines().next().unwrap_or("").to_string();
        let content = format!("!{display}");
        let (_, ccol) = field.cursor();
        let cursor_col = 1u16 + ccol as u16;
        let theme = prompt_theme(&app.theme.ui);
        return Some((
            build_prompt_line(&content, field.coarse_mode(), &theme, width),
            Some(cursor_col),
        ));
    }

    // ── Host search prompt (`/` or `?`) ──────────────────────────────────────
    if let Some(ref field) = app.search_field {
        let prefix = match app.search_dir {
            crate::app::SearchDir::Forward => '/',
            crate::app::SearchDir::Backward => '?',
        };
        let text = field.text();
        let display: String = text.lines().next().unwrap_or("").to_string();
        let content = format!("{prefix}{display}");
        let (_, ccol) = field.cursor();
        let cursor_col = 1u16 + ccol as u16;
        let theme = prompt_theme(&app.theme.ui);
        return Some((
            build_prompt_line(&content, field.coarse_mode(), &theme, width),
            Some(cursor_col),
        ));
    }

    None
}

/// The question waiting for a key, as a full-width banner.
fn question_row(app: &App, width: u16) -> Option<Line<'static>> {
    // ── Crash-recovery prompt (issue #185) ─────────────────────────────────
    // While pending_recovery is Some, show the recovery prompt in the status
    // line (mirrors the confirm-substitute pattern).
    if let Some(pr) = app.pending_recovery.as_ref() {
        let name = std::path::Path::new(&pr.header.canonical_path)
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.is_empty())
            .unwrap_or("[No Name]");
        let content = format!(
            "E325: swap file found for {name} (written {} ago). Recover? [y/N/q]",
            pr.written_ago
        );
        let padded = format!("{content:<width$}", width = width as usize);
        return Some(Line::from(vec![Span::styled(
            padded,
            Style::default()
                .bg(app.theme.ui.search_bg)
                .fg(app.theme.ui.search_fg)
                .add_modifier(Modifier::BOLD),
        )]));
    }

    // ── Dirty-buffer disk-change prompt (issue #241) ────────────────────────
    // While pending_disk_change is Some, offer keep / reload / diff in place of
    // the normal status bar (mirrors the recovery-prompt pattern).
    if let Some(pdc) = app.pending_disk_change.as_ref() {
        let name = pdc.path.file_name().map_or_else(
            || pdc.path.to_string_lossy().into_owned(),
            |n| n.to_string_lossy().into_owned(),
        );
        let content =
            format!("W12: \"{name}\" changed on disk since editing — [k]eep / [r]eload / [d]iff");
        let padded = format!("{content:<width$}", width = width as usize);
        return Some(Line::from(vec![Span::styled(
            padded,
            Style::default()
                .bg(app.theme.ui.search_bg)
                .fg(app.theme.ui.search_fg)
                .add_modifier(Modifier::BOLD),
        )]));
    }

    // ── Git confirm (discard changes, drop a stash) ─────────────────────────
    if let Some(confirm) = app.git_confirm.as_ref() {
        let content = confirm.prompt();
        let padded = format!("{content:<width$}", width = width as usize);
        return Some(Line::from(vec![Span::styled(
            padded,
            Style::default()
                .bg(app.theme.ui.search_bg)
                .fg(app.theme.ui.search_fg)
                .add_modifier(Modifier::BOLD),
        )]));
    }

    // ── Interactive substitute confirm (:s/pat/rep/c) ──────────────────────
    // While confirming_substitute is Some, show the per-match prompt instead
    // of the normal status bar.
    if let Some(cs) = app.confirming_substitute.as_ref() {
        let rep = if cs.idx < cs.matches.len() {
            cs.matches[cs.idx].replacement.as_str()
        } else {
            ""
        };
        let content = format!("replace with \"{rep}\"? (y/n/a/q/l)");
        let padded = format!("{content:<width$}", width = width as usize);
        return Some(Line::from(vec![Span::styled(
            padded,
            Style::default()
                .bg(app.theme.ui.search_bg)
                .fg(app.theme.ui.search_fg)
                .add_modifier(Modifier::BOLD),
        )]));
    }

    None
}

/// The macro recording indicator, while a register is being recorded.
fn recording_row(app: &App, width: u16) -> Option<Line<'static>> {
    // ── Macro recording indicator ───────────────────────────────────────────
    // Vim shows "recording @r" while `q{reg}` is active. Render it as a
    // status-message-equivalent so it visually pre-empts the lualine row,
    // matching vim's bottom-line takeover.
    if let Some(reg) = app.active_editor().recording_register() {
        let content = format!(" recording @{reg}");
        let padded = format!("{content:<width$}", width = width as usize);
        return Some(Line::from(vec![Span::styled(
            padded,
            Style::default()
                .bg(app.theme.ui.surface_bg)
                .fg(app.theme.ui.text)
                .add_modifier(Modifier::BOLD),
        )]));
    }

    None
}

/// Build the status line text as a ratatui [`Line`].
///
/// Returns `(line, Some(cursor_col))` when a prompt is active so the
/// caller can position the terminal cursor at the insertion point.
///
/// Priority (highest first):
/// 1. Command input (user typing `:cmd`) — shows `:{typed_text}`.
/// 2. Filter prompt (`!`) — shows `!{typed_text}`.
/// 3. Search prompt (`/` or `?`) — shows `/{typed_text}` or `?{typed_text}`.
/// 4. A question waiting for a key: swap recovery, a file changed on disk,
///    a git confirmation, then `:s///c`.
/// 5. Macro recording indicator.
/// 6. Normal mode/filename/cursor line.
fn build_status_line(app: &App, width: u16) -> (Line<'static>, Option<u16>) {
    if let Some(row) = typed_prompt_row(app, width) {
        return row;
    }

    if let Some(line) = question_row(app, width) {
        return (line, None);
    }

    if let Some(line) = recording_row(app, width) {
        return (line, None);
    }

    // ── Normal status line — delegated to hjkl-statusline ───────────────────
    // Palette + segments built in `build_normal_status_bar`; ratatui
    // conversion via `hjkl_statusline_tui::to_line`.
    (build_normal_status_bar(app, width), None)
}

/// Render the status-line content for `app` at the given `width` and return
/// the concatenated plaintext string. Used in unit tests to assert which
/// branch (full-line banner vs normal bar) fires.
#[cfg(test)]
pub fn status_line_text(app: &App, width: u16) -> String {
    let (line, _cursor_col) = build_status_line(app, width);
    line.spans
        .iter()
        .map(|s| s.content.as_ref())
        .collect::<Vec<_>>()
        .join("")
}
