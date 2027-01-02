//! How diagnostics are shown in a window.

use crate::app::DiagSeverity;
use hjkl_buffer_tui::DiagOverlay;
use ratatui::style::{
    Color,
    Modifier,
    Style,
};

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
pub(super) fn diag_severity_fg(sev: DiagSeverity) -> Color {
    match sev {
        DiagSeverity::Error => Color::Red,
        DiagSeverity::Warning => Color::Rgb(255, 165, 0), // orange
        DiagSeverity::Info => Color::Green,
        DiagSeverity::Hint => Color::Cyan,
    }
}

/// Sort rank for severity — lower is more severe. Used to pick the single
/// diagnostic to surface as the cursor-line inline hint.
pub(super) fn diag_severity_rank(sev: DiagSeverity) -> u8 {
    match sev {
        DiagSeverity::Error => 0,
        DiagSeverity::Warning => 1,
        DiagSeverity::Info => 2,
        DiagSeverity::Hint => 3,
    }
}

/// Char-safe truncation with an ellipsis. Byte-indexing `&str` panics when the
/// cut lands inside a multi-byte char (CJK / emoji); counting chars avoids it.
pub(super) fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() > max {
        format!("{}\u{2026}", s.chars().take(max).collect::<String>())
    } else {
        s.to_string()
    }
}

/// `true` when `row` falls inside the visible viewport `[vp_top, vp_bot)`.
///
/// Shared by the per-window `visible_diags` precompute and the eol-hint
/// builder in `render_window` so both skip diagnostics outside the current
/// viewport instead of touching every entry of the uncapped
/// `slot.lsp_diags` list every frame (audit D2 — allocation churn
/// proportional to total diagnostic count, independent of what's on screen).
pub(super) fn row_in_viewport(row: usize, vp_top: usize, vp_bot: usize) -> bool {
    row >= vp_top && row < vp_bot
}

/// Build `DiagOverlay` items from a viewport-filtered diagnostic slice.
/// `render_window` filters `slot.lsp_diags` to the visible viewport ONCE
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
