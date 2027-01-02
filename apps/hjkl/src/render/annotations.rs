//! What annotates a window's visible rows: diagnostics, signs and blame.

use super::pane::PaneState;
use crate::app::{
    App,
    DiagSeverity,
};
use hjkl_buffer_tui::DiagOverlay;
use ratatui::{
    layout::Rect,
    style::{
        Color,
        Modifier,
        Style,
    },
};

/// What the renderer draws on a window's visible rows besides their text.
pub(super) struct RowMarks {
    pub(super) visible_signs: Vec<hjkl_buffer_tui::Sign>,
    pub(super) diag_overlays: Vec<DiagOverlay>,
    pub(super) eol_hints: Vec<hjkl_buffer_tui::render::EolHint>,
}

/// Collect the signs, diagnostic underlines and end-of-line hints of the rows
/// `area` shows from `vp_top` down.
pub(super) fn row_marks(
    app: &App,
    slot_idx: usize,
    is_focused: bool,
    state: &PaneState,
    vp_top: usize,
    area: Rect,
) -> RowMarks {
    // Merge diagnostic + LSP diag + git signs, filtered to the visible viewport.
    let vp_bot = vp_top + area.height as usize;
    // Per-window, per-frame viewport-filtered diagnostic list. Shared by the
    // two `lsp_diags` consumers below — the overlay pass and the eol-hint
    // builder — so neither re-scans the uncapped `slot.lsp_diags` list per
    // frame (they used to each filter it independently: two scans + two
    // fresh Vecs per window per frame). The sign column reads the
    // precomputed per-slot `diag_signs_lsp` (already derived + viewport
    // filtered in `visible_signs`), not this list.
    // Kept in `lsp_diags` order (NOT sorted by row): the overlay pass paints
    // in list order, and reordering would change which of two overlapping
    // same-row diags wins the shared cells.
    let visible_diags: Vec<&crate::app::LspDiag> = app.slots()[slot_idx]
        .lsp_diags
        .iter()
        .filter(|d| row_in_viewport(d.start_row, vp_top, vp_bot))
        .collect();
    let visible_signs = visible_signs(app, slot_idx, vp_top, vp_bot);
    let diag_overlays = build_diag_overlays(&visible_diags, &app.theme.ui);
    let eol_hints = eol_hints(app, slot_idx, is_focused, state, &visible_diags);
    RowMarks {
        visible_signs,
        diag_overlays,
        eol_hints,
    }
}

/// The git and diagnostic signs of rows `vp_top..vp_bot`, sorted by row.
fn visible_signs(
    app: &App,
    slot_idx: usize,
    vp_top: usize,
    vp_bot: usize,
) -> Vec<hjkl_buffer_tui::Sign> {
    let mut visible_signs: Vec<hjkl_buffer_tui::Sign> = app.slots()[slot_idx]
        .diag_signs
        .iter()
        .copied()
        .filter(|s| s.row >= vp_top && s.row < vp_bot)
        .chain(
            app.slots()[slot_idx]
                .diag_signs_lsp
                .iter()
                .copied()
                .filter(|s| s.row >= vp_top && s.row < vp_bot),
        )
        .chain(
            app.slots()[slot_idx]
                .git_signs
                .iter()
                .copied()
                .filter(|s| s.row >= vp_top && s.row < vp_bot),
        )
        .collect();
    visible_signs.sort_by_key(|s| s.row);
    visible_signs
}

/// The ghost text at the end of the visible lines: diagnostics, then blame.
fn eol_hints(
    app: &App,
    slot_idx: usize,
    is_focused: bool,
    state: &PaneState,
    visible_diags: &[&crate::app::LspDiag],
) -> Vec<hjkl_buffer_tui::render::EolHint> {
    let PaneState {
        w_cursor_row,
        w_is_blame,
        diagnostics_inline_mode,
        blame_inline,
        ..
    } = *state;
    // Inline end-of-line ghost text, rendered comment-style (`// …` in
    // Rust/JS, `# …` in Python, …) so it reads like a trailing comment, with
    // per-hint colors. Two sources:
    //   1. LSP diagnostics — `// message` in the severity color. Mode is
    //      `:set diagnostics_inline=off|current|all` (default `all`): `all`
    //      annotates every diagnostic line, `current` only the cursor line.
    //      One hint per line (most-severe diagnostic wins).
    //   2. Inline git blame — `// author · summary` dimmed on the cursor line,
    //      idle-gated so it doesn't flicker while moving (#202 P5). Shown only
    //      when the cursor line has no diagnostic hint.
    use hjkl_engine::types::DiagInlineMode;
    const BLAME_IDLE_DELAY: std::time::Duration = std::time::Duration::from_millis(400);
    use hjkl_buffer_tui::render::EolHint;
    let comment_lead = app.active_comment_lead();
    let slot = &app.slots()[slot_idx];
    let cursor_row = w_cursor_row;
    let diag_mode = diagnostics_inline_mode;

    let mut hints: Vec<EolHint> = Vec::new();

    // 1. Diagnostics — pick the most-severe diagnostic per (start) line.
    if is_focused && diag_mode != DiagInlineMode::Off {
        let mut by_row: std::collections::HashMap<usize, (DiagSeverity, &str)> =
            std::collections::HashMap::new();
        for d in visible_diags {
            // `visible_diags` is already clipped to `[vp_top, vp_bot)`
            // (audit D2) — no per-diag viewport check needed here. Safe
            // for `Current` mode too: the focused cursor row is always
            // inside `[vp_top, vp_bot)`.
            if diag_mode == DiagInlineMode::Current && d.start_row != cursor_row {
                continue;
            }
            let msg = d.message.lines().next().unwrap_or("");
            by_row
                .entry(d.start_row)
                .and_modify(|cur| {
                    if diag_severity_rank(d.severity) < diag_severity_rank(cur.0) {
                        *cur = (d.severity, msg);
                    }
                })
                .or_insert((d.severity, msg));
        }
        for (row, (severity, msg)) in by_row {
            hints.push(EolHint {
                row,
                text: format!("{comment_lead} {}", truncate_chars(msg, 80)),
                style: Style::default()
                    .fg(diag_severity_fg(severity))
                    .add_modifier(Modifier::ITALIC),
            });
        }
    }

    // 2. Inline blame on the cursor line, unless a diagnostic already
    //    annotates it (errors take precedence over blame).
    let blame_show = blame_inline
        && !w_is_blame
        && is_focused
        && app.blame_cursor_moved_at.elapsed() >= BLAME_IDLE_DELAY
        && !hints.iter().any(|h| h.row == cursor_row);
    if blame_show && let Some(Some(info)) = slot.blame.get(cursor_row) {
        let body = if info.is_uncommitted {
            "You \u{00b7} Not Committed Yet".to_string()
        } else {
            format!(
                "{} \u{00b7} {}",
                info.author,
                truncate_chars(&info.summary, 50)
            )
        };
        hints.push(EolHint {
            row: cursor_row,
            text: format!("{comment_lead} {body}"),
            style: Style::default().fg(app.theme.ui.non_text),
        });
    }

    hints
}

/// Build the style for a diagnostic severity used in overlays and the status line.
/// Style for the diagnostic span overlay on the offending code. Only the
/// *underline* is colored (by severity) — the text keeps its syntax-highlight
/// foreground, so the line is not recolored, just underlined. Applied via
/// `Style::patch`, so leaving `fg` unset preserves the cell's existing color.
fn diag_severity_style(sev: DiagSeverity) -> Style {
    Style::default()
        .underline_color(diag_severity_fg(sev))
        .add_modifier(Modifier::UNDERLINED)
}

/// Severity color: red = error, orange = warning, green = information,
/// cyan = hint. Used for the colored underline on the offending span and for
/// the inline end-of-line ghost-text hint, so both read the same palette.
fn diag_severity_fg(sev: DiagSeverity) -> Color {
    match sev {
        DiagSeverity::Error => Color::Red,
        DiagSeverity::Warning => Color::Rgb(255, 165, 0), // orange
        DiagSeverity::Info => Color::Green,
        DiagSeverity::Hint => Color::Cyan,
    }
}

/// Sort rank for severity — lower is more severe. Used to pick the single
/// diagnostic to surface as the cursor-line inline hint.
fn diag_severity_rank(sev: DiagSeverity) -> u8 {
    match sev {
        DiagSeverity::Error => 0,
        DiagSeverity::Warning => 1,
        DiagSeverity::Info => 2,
        DiagSeverity::Hint => 3,
    }
}

/// Char-safe truncation with an ellipsis. Byte-indexing `&str` panics when the
/// cut lands inside a multi-byte char (CJK / emoji); counting chars avoids it.
fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() > max {
        format!("{}\u{2026}", s.chars().take(max).collect::<String>())
    } else {
        s.to_string()
    }
}

/// `true` when `row` falls inside the visible viewport `[vp_top, vp_bot)`.
///
/// Shared by the per-window `visible_diags` precompute and the eol-hint
/// builder in `row_marks` so both skip diagnostics outside the current
/// viewport instead of touching every entry of the uncapped
/// `slot.lsp_diags` list every frame (audit D2 — allocation churn
/// proportional to total diagnostic count, independent of what's on screen).
pub(super) fn row_in_viewport(row: usize, vp_top: usize, vp_bot: usize) -> bool {
    row >= vp_top && row < vp_bot
}

/// Build `DiagOverlay` items from a viewport-filtered diagnostic slice.
/// `row_marks` filters `slot.lsp_diags` to the visible viewport ONCE
/// per frame (`visible_diags`) and feeds the SAME slice to this pass and
/// the eol-hint builder, so neither re-scans the uncapped list (the three
/// consumers used to filter independently — three scans per window per
/// frame, each with a fresh `Vec`).
pub(super) fn build_diag_overlays(
    diags: &[&crate::app::LspDiag],
    _ui: &crate::theme::UiTheme,
) -> Vec<DiagOverlay> {
    diags
        .iter()
        .map(|d| DiagOverlay {
            row: d.start_row,
            col_start: d.start_col,
            col_end: if d.end_row == d.start_row && d.end_col > d.start_col {
                d.end_col
            } else {
                d.start_col + 1
            },
            style: diag_severity_style(d.severity),
        })
        .collect()
}
