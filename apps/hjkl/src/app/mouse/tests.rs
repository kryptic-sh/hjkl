//! Tests for mouse support.

use hjkl_engine::Host;
use ratatui::layout::Rect;
use std::time::{
    Duration,
    Instant,
};

use super::click::LastClick;
use super::hit::picker_overlay_rect;
use super::*;
use crate::app::App;

// ── visual_col_to_char_col (through the buffer crate) ────────────────────

#[test]
fn visual_col_ascii_exact() {
    assert_eq!(hjkl_buffer::visual_col_to_char_col("hello", 2, 4), 2);
}

#[test]
fn visual_col_tab_in_middle() {
    // "x\tyz" tab_w=4: x=0, \t covers 1-3, y=4, z=5
    let line = "x\tyz";
    // Any click in the tab run (1, 2, 3) lands on char 1 (the tab).
    assert_eq!(hjkl_buffer::visual_col_to_char_col(line, 1, 4), 1);
    assert_eq!(hjkl_buffer::visual_col_to_char_col(line, 2, 4), 1);
    assert_eq!(hjkl_buffer::visual_col_to_char_col(line, 3, 4), 1);
    // Click after the tab lands on 'y' (char 2).
    assert_eq!(hjkl_buffer::visual_col_to_char_col(line, 4, 4), 2);
}

#[test]
fn visual_col_past_eol_clamps_to_char_count() {
    assert_eq!(hjkl_buffer::visual_col_to_char_col("hi", 99, 4), 2);
}

// ── MouseClickTracker ─────────────────────────────────────────────────────

#[test]
fn click_tracker_same_pos_within_timeout_increments() {
    let mut t = MouseClickTracker::new();
    assert_eq!(t.register(0, 1, 2), 1);
    assert_eq!(t.register(0, 1, 2), 2);
    assert_eq!(t.register(0, 1, 2), 3);
}

#[test]
fn click_tracker_count_three_wraps_at_four() {
    let mut t = MouseClickTracker::new();
    t.register(0, 0, 0); // 1
    t.register(0, 0, 0); // 2
    t.register(0, 0, 0); // 3
    // 4th click wraps to 1.
    assert_eq!(t.register(0, 0, 0), 1);
}

#[test]
fn click_tracker_different_pos_resets() {
    let mut t = MouseClickTracker::new();
    t.register(0, 1, 2);
    assert_eq!(t.register(0, 3, 4), 1);
}

#[test]
fn click_tracker_different_window_resets() {
    let mut t = MouseClickTracker::new();
    t.register(0, 1, 2);
    assert_eq!(t.register(1, 1, 2), 1);
}

#[test]
fn click_tracker_timeout_resets() {
    let mut t = MouseClickTracker::new();
    // Manually plant a stale last-click.
    t.last = Some(LastClick {
        win_id: 0,
        row: 0,
        col: 0,
        at: Instant::now() - Duration::from_secs(1),
        count: 2,
    });
    // Should reset to 1 because > 500ms elapsed.
    assert_eq!(t.register(0, 0, 0), 1);
}

// ── word_bounds ───────────────────────────────────────────────────────────

#[test]
fn word_bounds_middle_of_word() {
    // "hello world" → click on 'e' (col 1) → word "hello" → (0, 5)
    assert_eq!(word_bounds("hello world", 1), (0, 5));
}

#[test]
fn word_bounds_on_space() {
    // Space is not a word char → single-char range.
    assert_eq!(word_bounds("hello world", 5), (5, 6));
}

#[test]
fn word_bounds_empty_line() {
    assert_eq!(word_bounds("", 0), (0, 0));
}

#[test]
fn word_bounds_past_eol_clamps() {
    // "hi" has 2 chars; col 99 clamps to 1 (last char 'i').
    assert_eq!(word_bounds("hi", 99), (0, 2));
}

// ── hit_test_window ───────────────────────────────────────────────────────

#[test]
fn rect_contains_basic() {
    let r = window::LayoutRect::new(5, 10, 20, 5);
    assert!(rect_contains(r, 5, 10)); // top-left
    assert!(rect_contains(r, 24, 14)); // bottom-right
    assert!(!rect_contains(r, 4, 10)); // left of
    assert!(!rect_contains(r, 25, 10)); // right of
    assert!(!rect_contains(r, 5, 9)); // above
    assert!(!rect_contains(r, 5, 15)); // below
}

// ── cell_to_doc gutter math ───────────────────────────────────────────────

/// Build a minimal App with `content` loaded into slot 0 and the window's
/// `last_rect` + viewport set to `area`. Centralises the setup ceremony so
/// the cell_to_doc tests stay focused on the gutter math.
fn make_app_with_content(content: &str, area: Rect) -> App {
    use hjkl_engine::BufferEdit;

    let mut app = App::new(None, false, None, None).expect("App::new");

    // Replace slot 0's buffer with the test content. Content is shared
    // via the `Buffer` `Arc`, so window 0's editor sees it too.
    {
        let buf = app.slots_mut()[0].buffer_mut();
        BufferEdit::replace_all(buf, content);
    }

    // Set window 0's last_rect (the renderer writes this every frame;
    // tests must supply it manually). Convert from ratatui Rect.
    if let Some(Some(win)) = app.windows.get_mut(0) {
        win.last_rect = Some(window::rect_to_layout(area));
    }

    // Set window 0's own editor viewport to match the area (#151 Stage
    // 2b: viewport is per-window, not on the slot — set it directly on
    // the window editor `cell_to_doc` actually reads).
    {
        let vp = app.active_editor_mut().host_mut().viewport_mut();
        vp.width = area.width;
        vp.height = area.height;
        vp.text_width = area.width;
        vp.top_row = 0;
        vp.top_col = 0;
        vp.tab_width = 4;
    }

    app
}

/// Round-trip: cell_to_doc must be the INVERSE of the renderer's text
/// placement. With default settings (number=true, numberwidth=4,
/// signcolumn=auto, foldcolumn=0) AND no signs present, text renders at
/// `area.x + num_gw` where num_gw = max(line_count.to_string().len()+1,
/// numberwidth). A click on that cell must map to (row, 0).
#[test]
fn cell_to_doc_no_signs_first_text_cell_is_col_zero() {
    // 5 lines (< 100): num_gw = max(2, 4) = 4. Text starts at cell 4.
    let app = make_app_with_content("line1\nline2\nline3\nline4\nline5", Rect::new(0, 0, 80, 24));
    let got = cell_to_doc(&app, 0, 4, 0);
    assert_eq!(
        got,
        Some((0, 0)),
        "click on the first text cell (col=4) of a 5-line buffer should map to (row=0, col=0); got {got:?}"
    );
}

/// With the dedicated sign-column layout, when a sign is visible, the
/// sign occupies a SEPARATE column to the left of the number column.
/// num_gw=4 (5-line buffer, numberwidth=4), sign_w=1 (auto + visible sign)
/// → text starts at cell 5 (sign_w + num_gw = 1 + 4).
///
/// Pre-fix (overlay model): signs painted at area.x, text still at
/// area.x + num_gw (cell 4). A click on cell 4 was already text col 0.
///
/// Post-fix (dedicated column): the sign has its own cell (x=0); text
/// starts at x=5, so a click on cell 4 is now IN the gutter and
/// returns None, and a click on cell 5 is the first text cell (col 0).
#[test]
fn cell_to_doc_with_visible_sign_first_text_cell_is_at_sign_w_plus_num_gw() {
    use hjkl_buffer_tui::Sign;
    use ratatui::style::Style;

    let mut app =
        make_app_with_content("line1\nline2\nline3\nline4\nline5", Rect::new(0, 0, 80, 24));

    // Inject a diagnostic sign on row 0 so signcolumn=auto activates.
    app.slots_mut()[0].diag_signs.push(Sign {
        row: 0,
        ch: 'E',
        style: Style::default(),
        priority: 10,
    });

    // sign_w=1 (auto + visible sign), num_gw=4 → text starts at cell 5.
    // Click on cell 4 is inside the gutter → None.
    let got_gutter = cell_to_doc(&app, 0, 4, 0);
    assert_eq!(
        got_gutter, None,
        "cell 4 is in the gutter (sign col=0, num col=1..4, spacer=4); got {got_gutter:?}"
    );

    // Click on cell 5 is the first text cell → (row=0, col=0).
    let got = cell_to_doc(&app, 0, 5, 0);
    assert_eq!(
        got,
        Some((0, 0)),
        "click on the first text cell (col=5 = sign_w+num_gw) should map to (row=0, col=0); got {got:?}"
    );

    // Click on cell 6 maps to col=1.
    let got2 = cell_to_doc(&app, 0, 6, 0);
    assert_eq!(got2, Some((0, 1)), "click on cell 6 should map to col 1");
}

// ── Fix 3: cell_to_doc ignores soft wrap ────────────────────────────────

/// Set window 0's wrap mode + text_width directly on its WINDOW editor's
/// viewport — `cell_to_doc` reads `app.window_editor(win_id)` /
/// `app.window_scroll(win_id)` (mirrors
/// `cell_to_doc_unfocused_window_uses_window_scroll` above).
fn set_win0_wrap(app: &mut App, wrap: hjkl_buffer::Wrap, text_width: u16) {
    if let Some(e) = app.window_editors.get_mut(&0) {
        let vp = e.host_mut().viewport_mut();
        vp.wrap = wrap;
        vp.text_width = text_width;
    }
}

/// Doc row 0 is a single long line that wraps into 3 char-wrap segments
/// of 4 chars each at `text_width=4`: `(0,4) (4,8) (8,12)`. gw=4 (no
/// signs, matches `cell_to_doc_no_signs_first_text_cell_is_col_zero`
/// above — 2-line buffer still gets num_gw=4).
///
/// Pre-fix, `cell_to_doc` mapped one screen row to one doc row
/// (`next_visible_row` per row): a click on screen row 1 (the SECOND
/// visual segment of doc row 0) fell through to doc row 1 ("line2") at
/// char col 2 — Some((1, 2)) — instead of staying on doc row 0.
#[test]
fn cell_to_doc_wrap_second_segment_stays_on_same_doc_row() {
    let mut app = make_app_with_content("abcdefghijkl\nline2", Rect::new(0, 0, 80, 24));
    set_win0_wrap(&mut app, hjkl_buffer::Wrap::Char, 4);
    let gw = 4u16;

    // Screen row 1 = the 2nd visual segment (chars [4,8) = "efgh"). Click
    // at rel_x=2 within that segment → char col 6 ('g'): same doc row
    // (0, not 1) and col (6) > the segment's own start (4).
    let got = cell_to_doc(&app, 0, gw + 2, 1);
    assert_eq!(
        got,
        Some((0, 6)),
        "click on the 2nd wrap segment must stay on doc row 0 with \
         col (6) > the segment start (4); got {got:?}"
    );
}

/// Companion to the test above: a click on the segment's own FIRST cell
/// (rel_x=0) must resolve to the segment's start char (4), not 0 — the
/// continuation row must not collapse back to the start of the line.
#[test]
fn cell_to_doc_wrap_continuation_row_does_not_reset_to_line_start() {
    let mut app = make_app_with_content("abcdefghijkl\nline2", Rect::new(0, 0, 80, 24));
    set_win0_wrap(&mut app, hjkl_buffer::Wrap::Char, 4);
    let gw = 4u16;

    let got = cell_to_doc(&app, 0, gw, 1);
    assert_eq!(
        got,
        Some((0, 4)),
        "click on the 2nd wrap segment's own first cell must land on \
         char 4 ('e'), not char 0 ('a'); got {got:?}"
    );

    // Third visual segment (chars [8,12) = "ijkl") behaves the same way.
    let got3 = cell_to_doc(&app, 0, gw + 1, 2);
    assert_eq!(
        got3,
        Some((0, 9)),
        "click on the 3rd wrap segment at rel_x=1 must land on char 9 \
         ('j'); got {got3:?}"
    );
}

/// Fold + wrap combined: a closed fold's header row always renders as
/// exactly ONE screen row (never wrapped — mirrors the renderer's
/// fold-marker branch), so the wrapped row AFTER it must still land on
/// the correct screen row once the fold's one-row contribution is
/// accounted for.
///
/// Rows: 0 = fold header (closes over rows 0..=2, hiding rows 1-2), 3 =
/// long line wrapping into 3 segments, 4 = trailing short line.
/// Screen rows: 0 → doc 0 (header), 1 → doc 3 seg 0, 2 → doc 3 seg 1,
/// 3 → doc 3 seg 2, 4 → doc 4.
#[test]
fn cell_to_doc_wrap_after_closed_fold_accounts_for_one_header_row() {
    let mut app = make_app_with_content(
        "fold_head\nhidden1\nhidden2\nabcdefghijkl\ntail",
        Rect::new(0, 0, 80, 24),
    );
    {
        let buf = app.slots_mut()[0].buffer_mut();
        buf.add_fold(0, 2, true);
    }
    app.reconcile_window_editors();
    set_win0_wrap(&mut app, hjkl_buffer::Wrap::Char, 4);
    // A closed fold reserves the fold column (`stable_gutter_extra`), so
    // gw is 1 wider here than the fold-free wrap tests above — compute
    // it instead of assuming 4.
    let gw = crate::render::rendered_gutter_width(&app, 0);

    // Screen row 2 = doc row 3's SECOND wrap segment ([4,8) = "efgh").
    let got = cell_to_doc(&app, 0, gw + 1, 2);
    assert_eq!(
        got,
        Some((3, 5)),
        "screen row 2 must resolve to doc row 3 (past the 1-row-tall \
         folded header) at char col 5, inside its 2nd wrap segment; \
         got {got:?}"
    );

    // Screen row 4 = doc row 4 ("tail"), single unwrapped segment.
    let got_tail = cell_to_doc(&app, 0, gw, 4);
    assert_eq!(
        got_tail,
        Some((4, 0)),
        "screen row 4 must resolve to doc row 4 ('tail'); got {got_tail:?}"
    );
}

// ── Fix 4: doc_to_cell ignores folds (and wrap) ─────────────────────────

/// A closed fold above the target row must not be counted as visible
/// rows: `doc_to_cell` used to compute `cell_y = rect.y + (doc_row -
/// vp_top)`, which counts every doc row including the ones a closed
/// fold hides — anchoring popups too low. Rows: 0 = fold header (closes
/// 0..=2, hiding rows 1-2), 3 = "after_fold", 4 = "line5". Only rows
/// {0, 3, 4} are visible, so doc row 3 is the SECOND visible row
/// (screen offset 1), not the fourth.
#[test]
fn doc_to_cell_closed_fold_above_row_does_not_inflate_screen_row() {
    let mut app = make_app_with_content(
        "fold_head\nhidden1\nhidden2\nafter_fold\nline5",
        Rect::new(0, 0, 80, 24),
    );
    {
        let buf = app.slots_mut()[0].buffer_mut();
        buf.add_fold(0, 2, true);
    }
    app.reconcile_window_editors();
    let gw = crate::render::rendered_gutter_width(&app, 0);

    let got = doc_to_cell(&app, 0, 3, 0);
    assert_eq!(
        got,
        Some((gw, 1)),
        "doc row 3 is the 2nd VISIBLE row (fold header=row 0, then row \
         3) — screen row 1, not row 3 (a naive doc_row - vp_top count); \
         got {got:?}"
    );
}

/// Companion: a doc row hidden BY the closed fold has no on-screen cell.
#[test]
fn doc_to_cell_hidden_row_inside_closed_fold_returns_none() {
    let mut app = make_app_with_content(
        "fold_head\nhidden1\nhidden2\nafter_fold\nline5",
        Rect::new(0, 0, 80, 24),
    );
    {
        let buf = app.slots_mut()[0].buffer_mut();
        buf.add_fold(0, 2, true);
    }
    app.reconcile_window_editors();

    let got = doc_to_cell(&app, 0, 1, 0);
    assert_eq!(got, None, "row 1 is hidden by the closed fold; got {got:?}");
}

/// Round-trips with the Fix 3 combined fold+wrap test above: the SAME
/// setup (`cell_to_doc_wrap_after_closed_fold_accounts_for_one_header_row`)
/// maps screen cell (gw+1, 2) → doc (3, 5); `doc_to_cell` must invert
/// that exactly.
#[test]
fn doc_to_cell_wrap_after_closed_fold_round_trips_with_cell_to_doc() {
    let mut app = make_app_with_content(
        "fold_head\nhidden1\nhidden2\nabcdefghijkl\ntail",
        Rect::new(0, 0, 80, 24),
    );
    {
        let buf = app.slots_mut()[0].buffer_mut();
        buf.add_fold(0, 2, true);
    }
    app.reconcile_window_editors();
    set_win0_wrap(&mut app, hjkl_buffer::Wrap::Char, 4);
    let gw = crate::render::rendered_gutter_width(&app, 0);

    let got = doc_to_cell(&app, 0, 3, 5);
    assert_eq!(
        got,
        Some((gw + 1, 2)),
        "doc (3, 5) must invert to screen cell (gw+1, 2), matching \
         cell_to_doc's forward mapping for the same setup; got {got:?}"
    );
}

// ── View line zone ──────────────────────────────────────────────────────

/// Build an app with N tempfile-backed slots so the buffer line renders.
fn make_app_with_n_slots(n: usize) -> (App, Vec<std::path::PathBuf>) {
    let mut paths = Vec::new();
    for i in 0..n {
        let p = std::env::temp_dir().join(format!("hjkl_mouse_bl_{i}_{}.txt", rand_suffix()));
        std::fs::write(&p, "content\n").unwrap();
        paths.push(p);
    }
    let mut app = App::new(Some(paths[0].clone()), false, None, None).unwrap();
    for p in &paths[1..] {
        app.dispatch_ex(&format!("e {}", p.display()));
    }
    // Window 0's last_rect — needed so hit_test_zone's bar_width fallback
    // doesn't kick in for tests that exercise wide bars.
    if let Some(Some(win)) = app.windows.get_mut(0) {
        win.last_rect = Some(window::LayoutRect::new(0, 0, 200, 24));
    }
    (app, paths)
}

fn rand_suffix() -> String {
    use std::time::{
        SystemTime,
        UNIX_EPOCH,
    };
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!("{nanos:x}")
}

fn cleanup_paths(paths: &[std::path::PathBuf]) {
    for p in paths {
        let _ = std::fs::remove_file(p);
    }
}

/// Three slots with predictable filenames; buffer_line_x_ranges must produce
/// one (start, end) entry per slot and the entries must be contiguous, with
/// a 1-cell `│` gap between them.
#[test]
fn buffer_line_x_ranges_three_slots() {
    let (app, paths) = make_app_with_n_slots(3);
    let ranges = buffer_line_x_ranges(&app, 200);
    cleanup_paths(&paths);

    assert_eq!(ranges.len(), 3, "one range per slot: got {ranges:?}");
    // First entry starts at 0 (no leading separator).
    assert_eq!(ranges[0].0, 0, "first entry starts at col 0");
    // Subsequent entries leave a 1-cell gap for the `│` separator.
    for i in 1..ranges.len() {
        assert_eq!(
            ranges[i].0,
            ranges[i - 1].1 + 1,
            "entry {i} must start one cell after the previous entry's end (separator gap)"
        );
    }
}

/// With multiple slots and no extra tabs, the buffer line sits at row 0 and
/// a click on a slot label returns `Zone::BufferLine { slot_idx }`.
#[test]
fn hit_test_zone_buffer_line_at_row_zero_when_no_tabs() {
    let (app, paths) = make_app_with_n_slots(3);
    let ranges = buffer_line_x_ranges(&app, 200);
    // Click on the first cell of each slot's range.
    for (i, (start, _)) in ranges.iter().enumerate() {
        let zone = hit_test_zone(&app, *start, 0);
        assert_eq!(
            zone,
            Zone::BufferLine { slot_idx: i },
            "click at col {start}, row 0 should be BufferLine {{ slot_idx: {i} }} (got {zone:?})"
        );
    }
    cleanup_paths(&paths);
}

/// With one slot and no extra tabs, row 0 is the editor — no buffer line.
#[test]
fn hit_test_zone_no_buffer_line_with_single_slot() {
    let mut app = App::new(None, false, None, None).unwrap();
    if let Some(Some(win)) = app.windows.get_mut(0) {
        win.last_rect = Some(window::LayoutRect::new(0, 0, 80, 24));
    }
    // Need viewport published so cell_to_doc has dims.
    {
        let vp = app.active_editor_mut().host_mut().viewport_mut();
        vp.width = 80;
        vp.height = 24;
        vp.text_width = 80;
    }
    let zone = hit_test_zone(&app, 10, 0);
    if let Zone::BufferLine { .. } = zone {
        panic!("expected no buffer line zone for single-slot app");
    }
}

// ── Unified top bar tests (T3) ────────────────────────────────────────────

/// Helper: build an app with multiple slots (via `:e`) AND multiple tabs
/// (via `:tabnew`).  Note: `:tabnew` without args adds an anonymous slot,
/// so `app.slots().len()` will be `n_slots + n_extra_tabs`.
/// Window 0 gets `last_rect` set to a wide area so bar_width is correct.
fn make_app_with_slots_and_tabs(
    n_slots: usize,
    n_extra_tabs: usize,
) -> (App, Vec<std::path::PathBuf>) {
    assert!(n_slots >= 1);
    let mut paths = Vec::new();
    // Create temp files for all slots.
    for i in 0..n_slots {
        let p = std::env::temp_dir().join(format!("hjkl_unified_{i}_{}.txt", rand_suffix()));
        std::fs::write(&p, "content\n").unwrap();
        paths.push(p);
    }
    let mut app = App::new(Some(paths[0].clone()), false, None, None).unwrap();
    // Open remaining slots.
    for p in &paths[1..] {
        app.dispatch_ex(&format!("e {}", p.display()));
    }
    // Open extra tabs (each adds 1 anonymous slot).
    for _ in 0..n_extra_tabs {
        app.dispatch_ex("tabnew");
    }
    // Wide window so bar geometry doesn't truncate anything in tests.
    if let Some(Some(win)) = app.windows.get_mut(0) {
        win.last_rect = Some(window::LayoutRect::new(0, 0, 200, 24));
    }
    (app, paths)
}

/// 3 slots + 2 tabs → unified bar at row 0.
/// Col 0 → BufferLine{0}; col near right edge → TabBar{last}.
#[test]
fn hit_test_zone_unified_bar_buffer_then_tab_horizontal() {
    // 3 slots via :e + 1 extra tab via :tabnew = 4 slots, 2 tabs.
    let (app, paths) = make_app_with_slots_and_tabs(3, 1);
    assert!(app.slots().len() > 1, "expected multiple slots");
    assert_eq!(app.tabs.len(), 2, "expected 2 tabs");

    // Col 0 must be in the first buffer entry (left-aligned).
    let zone0 = hit_test_zone(&app, 0, 0);
    assert_eq!(
        zone0,
        Zone::BufferLine { slot_idx: 0 },
        "col 0 row 0 should be BufferLine{{0}} (got {zone0:?})"
    );

    // The last tab label sits flush with col 199 (bar_width - 1).
    // Find it via tab_x_ranges.
    let tab_ranges = tab_x_ranges(&app, 200);
    assert_eq!(tab_ranges.len(), 2, "expected 2 tab ranges");
    let (last_start, last_end) = tab_ranges[1];
    // Click somewhere inside the last tab's range.
    let click_col = last_start + (last_end - last_start) / 2;
    let zone_tab = hit_test_zone(&app, click_col, 0);
    assert_eq!(
        zone_tab,
        Zone::TabBar { tab_idx: 1 },
        "click at col {click_col} row 0 should be TabBar{{1}} (got {zone_tab:?})"
    );

    cleanup_paths(&paths);
}

/// 1 initial slot + 1 extra tab (via :tabnew which adds anon slot) = 2 slots, 2 tabs.
/// But what matters: tabs.len() > 1, and buffer region of first slot (slot 0,
/// which is NOT the active tab's slot) maps correctly.
/// Separately: test with a single-slot setup where no buffer line shows.
///
/// Use `make_app_with_slots_and_tabs(1, 1)` → 2 slots (1 original + 1 anon), 2 tabs.
/// The active tab shows the anon slot; the buffer line will render (2 slots).
/// For "only tabs, no buffers" we need single-slot + multi-tab without extra slot creation.
/// We build that inline.
#[test]
fn hit_test_zone_unified_bar_only_tabs_no_buffers() {
    // Build an app with only 1 slot but 2 tabs.
    // Open a second tab by using tabnew with a temp file so no extra anon slot is added.
    // Actually open_new_slot always pushes. Use a different approach:
    // open second tab using `tabnew` then bdelete the anon slot.
    // Simplest: just use make_app_with_n_slots(1) + manually inject a second tab
    // pointing to the same slot.
    use crate::app::window::{
        LayoutTree,
        Tab,
    };
    let mut app = App::new(None, false, None, None).unwrap();
    // Manually add a second tab pointing to slot 0 (same as first tab).
    let new_win_id = app.next_window_id;
    app.next_window_id += 1;
    app.windows.push(Some(crate::app::window::Window::new(0)));
    app.tabs
        .push(Tab::new(LayoutTree::Leaf(new_win_id), new_win_id));
    // Wide window for bar_width.
    if let Some(Some(win)) = app.windows.get_mut(0) {
        win.last_rect = Some(window::LayoutRect::new(0, 0, 200, 24));
    }
    assert_eq!(app.slots().len(), 1, "expected 1 slot");
    assert_eq!(app.tabs.len(), 2, "expected 2 tabs");

    // Col 0 is padding (buffer region empty) → Zone::None.
    let zone_left = hit_test_zone(&app, 0, 0);
    assert_eq!(
        zone_left,
        Zone::None,
        "col 0 with no buffers should be Zone::None (got {zone_left:?})"
    );

    // Click inside the first tab range → TabBar{0}.
    let tab_ranges = tab_x_ranges(&app, 200);
    assert!(!tab_ranges.is_empty(), "tab_ranges must not be empty");
    let (start0, end0) = tab_ranges[0];
    let click_col = start0 + (end0 - start0) / 2;
    let zone_tab = hit_test_zone(&app, click_col, 0);
    assert_eq!(
        zone_tab,
        Zone::TabBar { tab_idx: 0 },
        "click at col {click_col} row 0 should be TabBar{{0}} (got {zone_tab:?})"
    );

    // No paths to clean up (anonymous slot).
}

/// Single tab + 3 slots. Tab region is empty (no tabbar when 1 tab).
/// Click on buffers → BufferLine.
#[test]
fn hit_test_zone_unified_bar_only_buffers_no_tabs() {
    // 3 slots via :e, 0 extra tabs → 3 slots, 1 tab.
    let (app, paths) = make_app_with_slots_and_tabs(3, 0);
    assert_eq!(app.slots().len(), 3, "expected 3 slots");
    assert_eq!(app.tabs.len(), 1, "expected 1 tab");

    let buf_ranges = buffer_line_x_ranges(&app, 200);
    assert_eq!(buf_ranges.len(), 3, "expected 3 buffer ranges");

    for (i, (start, _)) in buf_ranges.iter().enumerate() {
        let zone = hit_test_zone(&app, *start, 0);
        assert_eq!(
            zone,
            Zone::BufferLine { slot_idx: i },
            "col {start} row 0 should be BufferLine{{{i}}} (got {zone:?})"
        );
    }

    cleanup_paths(&paths);
}

// ── hit_test_border (Phase 9) ─────────────────────────────────────────────

/// Helper: build an app with two windows in a VSplit, pre-fill last_rects
/// so hit_test_border can operate without a live renderer.
fn make_vsplit_app() -> App {
    use crate::app::window::{
        LayoutRect,
        LayoutTree,
        Tab,
        Window,
    };

    let mut app = App::new(None, false, None, None).unwrap();

    // Add a second window.
    let win1 = app.next_window_id;
    app.next_window_id += 1;
    app.windows.push(Some(Window::new(0)));
    app.reconcile_window_editors();

    // Build: VSplit(ratio=0.5, Leaf(0), Leaf(1)), total area 80x24.
    // With ratio=0.5 and width=80: a_w = round(80*0.5)=40
    // sep_col = 0 + 40 - 1 = 39
    let split_area = LayoutRect::new(0, 0, 80, 24);
    app.tabs[0] = Tab::new(
        LayoutTree::Split {
            dir: crate::app::window::SplitDir::Vertical,
            ratio: 0.5,
            fixed: None,
            a: Box::new(LayoutTree::Leaf(0)),
            b: Box::new(LayoutTree::Leaf(win1)),
            last_rect: Some(split_area),
        },
        0,
    );
    // Fill window last_rects.
    if let Some(Some(w)) = app.windows.get_mut(0) {
        w.last_rect = Some(LayoutRect::new(0, 0, 39, 24)); // left pane (shrunk by 1)
    }
    if let Some(Some(w)) = app.windows.get_mut(win1) {
        w.last_rect = Some(LayoutRect::new(40, 0, 40, 24)); // right pane
    }
    app
}

/// Helper: build an app with two windows in an HSplit, pre-fill last_rects.
fn make_hsplit_app() -> App {
    use crate::app::window::{
        LayoutRect,
        LayoutTree,
        Tab,
        Window,
    };

    let mut app = App::new(None, false, None, None).unwrap();

    let win1 = app.next_window_id;
    app.next_window_id += 1;
    app.windows.push(Some(Window::new(0)));
    app.reconcile_window_editors();

    // HSplit(ratio=0.5, Leaf(0), Leaf(1)), area 80x24
    // a_h = round(24*0.5) = 12; sep_row = 0 + 12 - 1 = 11
    let split_area = LayoutRect::new(0, 0, 80, 24);
    app.tabs[0] = Tab::new(
        LayoutTree::Split {
            dir: crate::app::window::SplitDir::Horizontal,
            ratio: 0.5,
            fixed: None,
            a: Box::new(LayoutTree::Leaf(0)),
            b: Box::new(LayoutTree::Leaf(win1)),
            last_rect: Some(split_area),
        },
        0,
    );
    if let Some(Some(w)) = app.windows.get_mut(0) {
        w.last_rect = Some(LayoutRect::new(0, 0, 80, 11));
    }
    if let Some(Some(w)) = app.windows.get_mut(win1) {
        w.last_rect = Some(LayoutRect::new(0, 12, 80, 12));
    }
    app
}

/// Clicking an UNFOCUSED window (e.g. the explorer while the editor is
/// focused) must resolve the doc row via that window's own stored scroll
/// (`top_row`), NOT the editor's live viewport (which belongs to the
/// focused window). Otherwise a fold toggle / file-open lands on the wrong
/// row when the panes are scrolled differently.
#[test]
fn cell_to_doc_unfocused_window_uses_window_scroll() {
    let mut app = make_vsplit_app();
    // Shared multi-line buffer (slot 0 is viewed by both windows).
    app.slots_mut()[0].set_content("l0\nl1\nl2\nl3\nl4\nl5");
    // Focus the LEFT window (0); the RIGHT window (1) is unfocused.
    app.set_focused_window(0);
    app.reconcile_window_editors();
    // Focused-origin viewport at the top…
    app.active_editor_mut().host_mut().viewport_mut().top_row = 0;
    // …but the unfocused right pane is scrolled down to row 3 (#151 Phase D:
    // scroll lives on the window's own editor).
    if let Some(e) = app.window_editors.get_mut(&1) {
        e.host_mut().viewport_mut().top_row = 3;
    }
    // Click the FIRST visible text row of the right pane (rel_y = 0). The
    // right pane starts at x=40; step past the gutter.
    let gw = crate::render::rendered_gutter_width(&app, 0);
    let (doc_row, _) = cell_to_doc(&app, 1, 40 + gw, 0).expect("click resolves");
    assert_eq!(
        doc_row, 3,
        "unfocused click must use the window's top_row, not the editor viewport"
    );
}

/// Clicking into a not-yet-focused pane must land on the row UNDER the
/// cursor as drawn, not a row offset by the scroll that `switch_focus`
/// applies (it restores the pane's saved cursor + scrolloff, nudging the
/// viewport). Regression: the click was resolved AFTER focusing, so it read
/// the post-scroll `top_row` and every such click came out offset.
#[test]
fn click_into_unfocused_pane_not_offset_by_focus_scroll() {
    use ttyr::event::{
        KeyModifiers,
        MouseButton,
        MouseEvent,
        MouseEventKind,
    };

    let mut app = make_vsplit_app();
    // Tall shared buffer (both windows view slot 0).
    let content = (0..100)
        .map(|i| format!("line{i}"))
        .collect::<Vec<_>>()
        .join("\n");
    app.slots_mut()[0].set_content(&content);
    // Focus the LEFT window; the RIGHT pane (win 1) is unfocused, drawn from
    // the TOP, but its saved cursor is deep — focusing it scrolls down.
    app.set_focused_window(0);
    app.reconcile_window_editors();
    {
        let vp = app.active_editor_mut().host_mut().viewport_mut();
        vp.height = 24;
        vp.top_row = 0;
    }
    if let Some(e) = app.window_editors.get_mut(&1) {
        e.jump_cursor(60, 0);
        e.host_mut().viewport_mut().top_row = 0;
    }
    // Click the FIRST text row of the right pane (rect (40,0,40,24)); column
    // far enough right to clear the line-number gutter.
    let me = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 60,
        row: 0,
        modifiers: KeyModifiers::NONE,
    };
    let _ = app.handle_mouse(me);

    assert_eq!(app.focused_window(), 1, "click focuses the clicked pane");
    assert_eq!(
        app.active_editor().cursor().0,
        0,
        "click maps to the rendered row 0, not a focus-scroll-offset row"
    );
}

#[test]
fn hit_test_border_on_vertical_divider() {
    let app = make_vsplit_app();
    // sep_col = 39 (for ratio=0.5, width=80)
    let hit = hit_test_border(&app, 39, 10);
    assert!(
        hit.is_some(),
        "click on vertical divider (col=39) should return BorderHit"
    );
    let h = hit.unwrap();
    assert_eq!(h.orientation, SplitOrientation::Vertical);
    assert_eq!(h.border_cell, (39, 10));
    assert_eq!(h.split_origin, 0);
    assert_eq!(h.split_total, 80);
}

/// Helper: two windows in a split with a `fixed` allocation, `last_rect`
/// pre-filled over an 80x24 area. Nothing in the editor builds a fixed
/// split until #63 Phase 3, so the hit-test can only be exercised against
/// a hand-planted one.
fn make_fixed_split_app(dir: crate::app::window::SplitDir, fixed: hjkl_layout::Fixed) -> App {
    use crate::app::window::{
        LayoutRect,
        LayoutTree,
        Tab,
        Window,
    };

    let mut app = App::new(None, false, None, None).unwrap();
    let win1 = app.next_window_id;
    app.next_window_id += 1;
    app.windows.push(Some(Window::new(0)));
    app.reconcile_window_editors();

    let area = LayoutRect::new(0, 0, 80, 24);
    let geo = hjkl_layout::split_geometry(area, dir, 0.5, Some(fixed));
    app.tabs[0] = Tab::new(
        LayoutTree::Split {
            dir,
            ratio: 0.5,
            fixed: Some(fixed),
            a: Box::new(LayoutTree::Leaf(0)),
            b: Box::new(LayoutTree::Leaf(win1)),
            last_rect: Some(area),
        },
        0,
    );
    if let Some(Some(w)) = app.windows.get_mut(0) {
        w.last_rect = Some(geo.a);
    }
    if let Some(Some(w)) = app.windows.get_mut(win1) {
        w.last_rect = Some(geo.b);
    }
    app
}

/// #63 Phase 2: the draggable border of a `fixed` split sits where the
/// renderer draws it (`split_geometry`'s separator), NOT where the ignored
/// `ratio` would have put it. Pre-Phase-2 this hit-test derived the column
/// from `ratio` alone, so on a fixed split the user would have been
/// grabbing empty text 19 columns away from the visible divider.
#[test]
fn hit_test_border_follows_fixed_allocation_not_ratio() {
    use crate::app::window::SplitDir;
    use hjkl_layout::Fixed;

    // Vertical, `a` fixed at 20 columns → divider at column 20 (ratio 0.5
    // would say 39).
    let app = make_fixed_split_app(SplitDir::Vertical, Fixed::First(20));
    let hit = hit_test_border(&app, 20, 7).expect("divider is at the fixed boundary");
    assert_eq!(hit.orientation, SplitOrientation::Vertical);
    assert_eq!(hit.border_cell, (20, 7));
    assert_eq!((hit.split_origin, hit.split_total), (0, 80));
    assert!(!hit.dock, "a tree split is not a dock hit");
    assert!(
        hit_test_border(&app, 39, 7).is_none(),
        "the ratio-derived column must NOT be draggable"
    );

    // Vertical, `b` fixed at 20 columns → 59 for `a`, divider at 59.
    let app = make_fixed_split_app(SplitDir::Vertical, Fixed::Second(20));
    assert!(hit_test_border(&app, 59, 7).is_some(), "divider at col 59");
    assert!(
        hit_test_border(&app, 39, 7).is_none(),
        "not at the ratio col"
    );

    // Horizontal, `a` fixed at 5 rows → divider on row 5 (ratio 0.5: 11).
    let app = make_fixed_split_app(SplitDir::Horizontal, Fixed::First(5));
    let hit = hit_test_border(&app, 12, 5).expect("divider is on the fixed boundary");
    assert_eq!(hit.orientation, SplitOrientation::Horizontal);
    assert_eq!((hit.split_origin, hit.split_total), (0, 24));
    assert!(
        hit_test_border(&app, 12, 11).is_none(),
        "not at the ratio row"
    );
}

#[test]
fn hit_test_border_off_divider() {
    let app = make_vsplit_app();
    // 2 cells away from divider (col=41) → None
    let hit = hit_test_border(&app, 41, 10);
    assert!(
        hit.is_none(),
        "click 2 cells away from divider should return None"
    );
}

#[test]
fn hit_test_border_on_horizontal_divider() {
    let app = make_hsplit_app();
    // sep_row = 11 (for ratio=0.5, height=24)
    let hit = hit_test_border(&app, 20, 11);
    assert!(
        hit.is_some(),
        "click on horizontal divider (row=11) should return BorderHit"
    );
    let h = hit.unwrap();
    assert_eq!(h.orientation, SplitOrientation::Horizontal);
    assert_eq!(h.border_cell, (20, 11));
    assert_eq!(h.split_origin, 0);
    assert_eq!(h.split_total, 24);
}

#[test]
fn hit_test_border_with_nested_splits() {
    use crate::app::window::{
        LayoutRect,
        LayoutTree,
        SplitDir,
        Tab,
        Window,
    };

    // Layout: HSplit(
    //   a = VSplit(Leaf(0), Leaf(1))   — top row, two columns
    //   b = Leaf(2)                    — bottom row
    // )
    // Full area: 80x24
    // HSplit: a_h = round(24*0.5) = 12; sep_row = 11
    // VSplit (inner, area 80x12): a_w = round(80*0.5) = 40; sep_col = 39

    let mut app = App::new(None, false, None, None).unwrap();

    let win1 = app.next_window_id;
    app.next_window_id += 1;
    {
        let mut w = Window::new(0);
        w.last_rect = Some(LayoutRect::new(40, 0, 40, 11));
        app.windows.push(Some(w));
    }
    let win2 = app.next_window_id;
    app.next_window_id += 1;
    {
        let mut w = Window::new(0);
        w.last_rect = Some(LayoutRect::new(0, 12, 80, 12));
        app.windows.push(Some(w));
    }

    if let Some(Some(w)) = app.windows.get_mut(0) {
        w.last_rect = Some(LayoutRect::new(0, 0, 39, 11));
    }

    app.tabs[0] = Tab::new(
        LayoutTree::Split {
            dir: SplitDir::Horizontal,
            ratio: 0.5,
            fixed: None,
            a: Box::new(LayoutTree::Split {
                dir: SplitDir::Vertical,
                ratio: 0.5,
                fixed: None,
                a: Box::new(LayoutTree::Leaf(0)),
                b: Box::new(LayoutTree::Leaf(win1)),
                last_rect: Some(LayoutRect::new(0, 0, 80, 12)),
            }),
            b: Box::new(LayoutTree::Leaf(win2)),
            last_rect: Some(LayoutRect::new(0, 0, 80, 24)),
        },
        0,
    );

    // Click on the vertical divider inside the top VSplit (col=39, row=5).
    let hit_v = hit_test_border(&app, 39, 5);
    assert!(
        hit_v.is_some(),
        "nested VSplit border at col=39 row=5 should be hittable"
    );
    assert_eq!(hit_v.unwrap().orientation, SplitOrientation::Vertical);

    // Click on the horizontal divider (row=11, col=20).
    let hit_h = hit_test_border(&app, 20, 11);
    assert!(
        hit_h.is_some(),
        "outer HSplit border at row=11 col=20 should be hittable"
    );
    assert_eq!(hit_h.unwrap().orientation, SplitOrientation::Horizontal);
}

/// Single tab + single slot → no top bar. Row 0 is the editor, not the bar.
#[test]
fn hit_test_zone_no_bar_at_all_when_single_tab_single_slot() {
    let mut app = App::new(None, false, None, None).unwrap();
    // Set up window rect so hit_test_window can find it.
    if let Some(Some(win)) = app.windows.get_mut(0) {
        win.last_rect = Some(window::LayoutRect::new(0, 0, 80, 24));
    }
    {
        let vp = app.active_editor_mut().host_mut().viewport_mut();
        vp.width = 80;
        vp.height = 24;
        vp.text_width = 80;
    }
    assert_eq!(app.tabs.len(), 1);
    assert_eq!(app.slots().len(), 1);

    // Row 0 must NOT be Zone::TabBar or Zone::BufferLine.
    let zone = hit_test_zone(&app, 10, 0);
    assert!(
        !matches!(zone, Zone::TabBar { .. } | Zone::BufferLine { .. }),
        "single tab + single slot: row 0 should be editor zone, got {zone:?}"
    );
}

// ── Phase 7+8 zone tests ──────────────────────────────────────────────────

/// Helper: build a minimal App with viewport set to 80x24 (no top bar).
fn make_basic_app_80x24() -> App {
    let mut app = App::new(None, false, None, None).unwrap();
    if let Some(Some(win)) = app.windows.get_mut(0) {
        win.last_rect = Some(window::LayoutRect::new(0, 0, 80, 24));
    }
    {
        let vp = app.active_editor_mut().host_mut().viewport_mut();
        vp.width = 80;
        vp.height = 24;
        vp.text_width = 80;
        vp.top_row = 0;
        vp.top_col = 0;
    }
    app
}

/// Click on the last terminal row with no overlay active must return
/// `Zone::StatusLine`.
///
/// With vp.height=24 and STATUS_LINE_HEIGHT=1 (no top bar):
/// screen height = 25; status row = 24.
#[test]
fn hit_test_zone_status_line_at_bottom() {
    let app = make_basic_app_80x24();

    // Confirm single tab + single slot → no top bar.
    assert_eq!(app.tabs.len(), 1);
    assert_eq!(app.slots().len(), 1);

    let screen = app.screen_rect();
    // The status row is the last row (0-based: screen.height - 1).
    let status_row = screen.height.saturating_sub(1);
    let zone = hit_test_zone(&app, 10, status_row);
    assert_eq!(
        zone,
        Zone::StatusLine,
        "click at row={status_row} (last row, no overlay) should be Zone::StatusLine; got {zone:?}"
    );
}

/// Click on a row ABOVE the status line must NOT return `Zone::StatusLine`.
#[test]
fn hit_test_zone_above_status_line_is_not_status_zone() {
    let app = make_basic_app_80x24();
    let screen = app.screen_rect();
    let above_status = screen.height.saturating_sub(2);
    let zone = hit_test_zone(&app, 10, above_status);
    assert!(
        !matches!(zone, Zone::StatusLine),
        "row above status line must not be Zone::StatusLine; got {zone:?}"
    );
}

/// When the picker is open, `hit_test_zone` must return `Zone::PickerRow` for
/// cells inside the picker list area, and `Zone::None` for cells outside the
/// picker overlay. No other zone should be returned regardless of what lies
/// underneath the overlay.
///
/// Picker geometry (80x24 viewport, no top bar, no preview because source
/// has no preview):
///   buf_area = {0, 0, 80, 24}  (top_bar_h=0)
///   area = centered_rect(80, 70, buf_area)
///       width=64, height=16, x=8, y=4
///   left_area = area (no preview — has_preview=false keeps full area)
///   input_area = {x:8, y:4, w:64, h:3}
///   list_area  = {x:8, y:7, w:64, h:13}
///   list items start at row 8 (list_area.y + 1 = 7+1 = 8)
#[test]
fn hit_test_zone_picker_is_exclusive() {
    use crate::picker::Picker;
    use hjkl_picker::{
        PickerAction,
        PickerLogic,
        RequeryMode,
    };
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    // Synchronous in-memory stub source. The previous version used
    // FileSourceWithOpen against std::env::temp_dir() which depends on
    // background enumeration finishing within Picker::new's 30ms wait —
    // racy on macOS/Windows CI runners (saw consistent failures pre-fix).
    // A no-I/O stub makes the test deterministic everywhere.
    struct StubSource(Vec<String>);
    impl PickerLogic for StubSource {
        fn title(&self) -> &str {
            "stub"
        }
        fn item_count(&self) -> usize {
            self.0.len()
        }
        fn label(&self, i: usize) -> String {
            self.0[i].clone()
        }
        fn match_text(&self, i: usize) -> String {
            self.0[i].clone()
        }
        fn has_preview(&self) -> bool {
            false
        }
        fn select(&self, _i: usize) -> PickerAction {
            PickerAction::None
        }
        fn requery_mode(&self) -> RequeryMode {
            RequeryMode::FilterInMemory
        }
        fn enumerate(
            &mut self,
            _q: Option<&str>,
            _c: Arc<AtomicBool>,
        ) -> Option<std::thread::JoinHandle<()>> {
            None
        }
    }

    let mut app = make_basic_app_80x24();
    let source = Box::new(StubSource(vec![
        "a".into(),
        "b".into(),
        "c".into(),
        "d".into(),
        "e".into(),
    ]));
    app.picker = Some(Picker::new(source));

    // Compute expected picker rect.
    let area = picker_overlay_rect(&app).expect("picker must be open");

    // Input area takes the first 3 rows; list area is the rest.
    let list_y = area.y + 3;
    let list_inner_y = list_y + 1; // inside list block border

    // A click inside the list content area.
    let col_inside = area.x + 2;
    let row_inside = list_inner_y;

    let zone = hit_test_zone(&app, col_inside, row_inside);
    assert!(
        matches!(zone, Zone::PickerRow { .. }),
        "click inside picker list (col={col_inside}, row={row_inside}) should be Zone::PickerRow; got {zone:?}"
    );

    // A click OUTSIDE the picker area entirely must be Zone::None.
    // The picker left edge is at area.x; click to the left of that.
    if area.x > 0 {
        let col_outside = 0;
        let row_outside = row_inside;
        let zone_out = hit_test_zone(&app, col_outside, row_outside);
        assert_eq!(
            zone_out,
            Zone::None,
            "click outside picker overlay must be Zone::None; got {zone_out:?}"
        );
    }
}

// ── Close-glyph hit-test regression (plan: tabbar-close-icon) ────────────

/// With ≥2 slots, clicking `end-2` of a buffer-line entry returns
/// `BufferLineClose { slot_idx }` and clicking `start` returns
/// `BufferLine { slot_idx }`.
#[test]
fn hit_test_zone_buffer_line_close_glyph() {
    let (app, paths) = make_app_with_n_slots(2);
    let ranges = buffer_line_x_ranges(&app, 200);
    cleanup_paths(&paths);

    assert_eq!(ranges.len(), 2, "expected 2 buffer ranges");

    for (i, (start, end)) in ranges.iter().enumerate() {
        // Entry must be wide enough for the close cell to exist.
        assert!(
            end >= &(start + 3),
            "entry {i} must be ≥3 cols wide for close-glyph guard"
        );

        // Click at entry start → BufferLine (switch zone).
        let zone_start = hit_test_zone(&app, *start, 0);
        assert_eq!(
            zone_start,
            Zone::BufferLine { slot_idx: i },
            "col {start} (start) should be BufferLine{{{i}}}; got {zone_start:?}"
        );

        // Click at end-2 → BufferLineClose (close zone).
        let close_col = end - 2;
        let zone_close = hit_test_zone(&app, close_col, 0);
        assert_eq!(
            zone_close,
            Zone::BufferLineClose { slot_idx: i },
            "col {close_col} (end-2) should be BufferLineClose{{{i}}}; got {zone_close:?}"
        );
    }
}

/// With ≥2 tabs, clicking `end-2` of a tab-bar entry returns
/// `TabBarClose { tab_idx }` and clicking `start` returns
/// `TabBar { tab_idx }`.
#[test]
fn hit_test_zone_tab_bar_close_glyph() {
    // 1 slot + 1 extra tab (tabnew) = 2 tabs. View line shows (2 slots).
    let (app, paths) = make_app_with_slots_and_tabs(1, 1);
    cleanup_paths(&paths);

    assert_eq!(app.tabs.len(), 2, "expected 2 tabs");

    let tab_ranges = tab_x_ranges(&app, 200);
    assert_eq!(tab_ranges.len(), 2, "expected 2 tab ranges");

    for (i, (start, end)) in tab_ranges.iter().enumerate() {
        // Entry must be wide enough for the close cell to exist.
        assert!(
            end >= &(start + 3),
            "tab entry {i} must be ≥3 cols wide for close-glyph guard"
        );

        // Click at entry start → TabBar (switch zone).
        let zone_start = hit_test_zone(&app, *start, 0);
        assert_eq!(
            zone_start,
            Zone::TabBar { tab_idx: i },
            "col {start} (start) should be TabBar{{{i}}}; got {zone_start:?}"
        );

        // Click at end-2 → TabBarClose (close zone).
        let close_col = end - 2;
        let zone_close = hit_test_zone(&app, close_col, 0);
        assert_eq!(
            zone_close,
            Zone::TabBarClose { tab_idx: i },
            "col {close_col} (end-2) should be TabBarClose{{{i}}}; got {zone_close:?}"
        );
    }
}

// ── Fix 1: picker mouse support was dead code ───────────────────────────
//
// `handle_mouse` used to bail out with `MouseOutcome::Continue` whenever
// `self.picker.is_some()`, with a "Phase 8 will handle mouse in
// overlays" comment — but Phase 8 WAS built (the `Zone::PickerRow`
// right-click menu, `hit_test_picker_row`, `picker_overlay_rect`), it
// was just unreachable. These tests drive `App::handle_mouse` (not just
// the zone hit-test) with a picker open and assert the picker's own
// state actually changes.

/// In-memory stub source shared by the Fix 1 tests below — mirrors the
/// one in `hit_test_zone_picker_is_exclusive` (no background I/O, so the
/// picker's item list is deterministic immediately after `Picker::new`).
struct StubSource(Vec<String>);
impl hjkl_picker::PickerLogic for StubSource {
    fn title(&self) -> &str {
        "stub"
    }
    fn item_count(&self) -> usize {
        self.0.len()
    }
    fn label(&self, i: usize) -> String {
        self.0[i].clone()
    }
    fn match_text(&self, i: usize) -> String {
        self.0[i].clone()
    }
    fn has_preview(&self) -> bool {
        false
    }
    fn select(&self, _i: usize) -> hjkl_picker::PickerAction {
        hjkl_picker::PickerAction::None
    }
    fn requery_mode(&self) -> hjkl_picker::RequeryMode {
        hjkl_picker::RequeryMode::FilterInMemory
    }
    fn enumerate(
        &mut self,
        _q: Option<&str>,
        _c: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> Option<std::thread::JoinHandle<()>> {
        None
    }
}

/// Build an 80x24 app with a 5-entry picker open, and the terminal cell
/// (col, row) that hits the 3rd visible list row (item_idx = 2).
fn make_app_with_open_picker() -> (App, u16, u16) {
    use crate::picker::Picker;

    let mut app = make_basic_app_80x24();
    let source = Box::new(StubSource(
        ["a", "b", "c", "d", "e"]
            .iter()
            .map(|s| s.to_string())
            .collect(),
    ));
    app.picker = Some(Picker::new(source));

    let area = picker_overlay_rect(&app).expect("picker must be open");
    let list_y = area.y + 3; // input block is 3 rows
    let list_inner_y = list_y + 1; // inside the list block's border
    let target_row = list_inner_y + 2; // item_idx = 2
    let col = area.x + 2;
    (app, col, target_row)
}

/// Left-click on a picker list row must select it. Pre-fix this was
/// unreachable: `handle_mouse` returned `Continue` before ever calling
/// `hit_test_zone`, so `picker.selected` stayed at its initial value 0.
#[test]
fn handle_mouse_picker_left_click_selects_row() {
    use ttyr::event::{
        KeyModifiers,
        MouseButton,
        MouseEvent,
        MouseEventKind,
    };

    let (mut app, col, row) = make_app_with_open_picker();
    assert_eq!(app.picker.as_ref().unwrap().selected, 0, "starts at row 0");

    let me = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: col,
        row,
        modifiers: KeyModifiers::NONE,
    };
    let _ = app.handle_mouse(me);

    assert_eq!(
        app.picker
            .as_ref()
            .expect("picker stays open on left-click")
            .selected,
        2,
        "left-click on the 3rd list row should select item_idx=2"
    );
}

/// Right-click on a picker list row must move the selection there AND
/// open the existing picker context menu (`build_picker_menu`). Pre-fix
/// this whole zone was unreachable — `context_menu` stayed `None`.
#[test]
fn handle_mouse_picker_right_click_opens_menu() {
    use ttyr::event::{
        KeyModifiers,
        MouseButton,
        MouseEvent,
        MouseEventKind,
    };

    let (mut app, col, row) = make_app_with_open_picker();

    let me = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Right),
        column: col,
        row,
        modifiers: KeyModifiers::NONE,
    };
    let _ = app.handle_mouse(me);

    assert_eq!(
        app.picker.as_ref().unwrap().selected,
        2,
        "right-click also selects the row"
    );
    assert!(
        app.context_menu.is_some(),
        "right-click on a picker row should open the picker context menu"
    );
}

/// Scroll wheel over an open picker moves the selection instead of
/// scrolling whatever pane is underneath the modal overlay. Pre-fix,
/// `handle_mouse` returned `Continue` immediately so `selected` never
/// moved.
#[test]
fn handle_mouse_picker_scroll_moves_selection() {
    use ttyr::event::{
        KeyModifiers,
        MouseEvent,
        MouseEventKind,
    };

    let (mut app, col, row) = make_app_with_open_picker();
    assert_eq!(app.picker.as_ref().unwrap().selected, 0);

    let me = MouseEvent {
        kind: MouseEventKind::ScrollDown,
        column: col,
        row,
        modifiers: KeyModifiers::NONE,
    };
    let _ = app.handle_mouse(me);

    assert_eq!(
        app.picker.as_ref().unwrap().selected,
        1,
        "ScrollDown over an open picker should move selection to the next row"
    );
}

// ── What is under the pointer is what gets clicked ───────────────────────

/// An app with a file of each name open, in this order.
fn app_with_files(dir: &std::path::Path, names: &[&str]) -> App {
    let paths: Vec<_> = names.iter().map(|n| dir.join(n)).collect();
    for p in &paths {
        std::fs::write(p, "content\n").unwrap();
    }
    let mut app = App::new(Some(paths[0].clone()), false, None, None).unwrap();
    app.disable_swapfiles();
    app.config.editor.undofile = false;
    app.config.editor.restore_cursor = false;
    for p in &paths[1..] {
        app.dispatch_ex(&format!("e {}", p.display()));
    }
    app
}

fn tabnew_file(app: &mut App, dir: &std::path::Path, name: &str) {
    let path = dir.join(name);
    std::fs::write(&path, "content\n").unwrap();
    app.dispatch_ex(&format!("tabnew {}", path.display()));
}

/// Draw `app` on a `w` by `h` terminal.
fn draw(app: &mut App, w: u16, h: u16) -> ratatui::buffer::Buffer {
    use ratatui::{
        Terminal,
        backend::TestBackend,
    };
    let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
    // Twice: the first frame settles window rects / viewports.
    terminal.draw(|f| crate::render::frame(f, app)).unwrap();
    terminal.draw(|f| crate::render::frame(f, app)).unwrap();
    terminal.backend().buffer().clone()
}

/// The characters of row `y` with their first column, and the zone of it. Both
/// cells of a wide character must be the same zone.
fn row_zones(app: &App, buf: &ratatui::buffer::Buffer, w: u16, y: u16) -> Vec<(u16, String, Zone)> {
    let mut cells = Vec::new();
    let mut x = 0;
    while x < w {
        let symbol = buf[(x, y)].symbol().to_string();
        let width = ratatui::text::Span::raw(symbol.as_str()).width().max(1) as u16;
        let zone = hit_test_zone(app, x, y);
        for next in x + 1..(x + width).min(w) {
            assert_eq!(hit_test_zone(app, next, y), zone, "column {next}, row {y}");
        }
        cells.push((x, symbol, zone));
        x += width;
    }
    cells
}

/// A top bar entry: `(true, tab index)` or `(false, slot index)`.
type Entry = (bool, usize);

/// The text the top bar has to show for `entry`.
fn entry_label(app: &App, (is_tab, idx): Entry) -> String {
    let slot_idx = if is_tab {
        app.windows[app.tabs[idx].focused_window]
            .as_ref()
            .unwrap()
            .slot
    } else {
        idx
    };
    let path = app.slots()[slot_idx].filename.as_deref();
    let name = path
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .unwrap_or("[No Name]");
    let close = crate::app::TAB_CLOSE_GLYPH;
    if !is_tab {
        let dirty = if app.is_dirty(idx) { "+" } else { "" };
        return format!(" {name}{dirty} {close} ");
    }
    let icon = if app.active_editor().settings().tabline_icons {
        let glyph = match path {
            Some(p) => hjkl_icons::file_icon_for_path(p, app.icon_mode),
            None => hjkl_icons::file_icon(None, app.icon_mode),
        };
        format!("{glyph} ")
    } else {
        String::new()
    };
    let dirty = app.tabs[idx].layout.leaves().iter().any(|&wid| {
        app.windows[wid]
            .as_ref()
            .is_some_and(|w| app.is_dirty(w.slot))
    });
    let mark = if dirty { "\u{25cf} " } else { "" };
    format!(" {icon}{mark}{}: {name} {close} ", idx + 1)
}

/// Draw `app`, click every column of the top bar and compare the zone with
/// what is drawn there. Returns the text of the bar.
fn assert_top_bar_clicks_what_is_drawn(app: &mut App, w: u16) -> String {
    let buf = draw(app, w, 24);
    let mut row = String::new();
    // Each entry as drawn: its text and the column after it.
    let mut runs: Vec<(Entry, String, u16)> = Vec::new();
    for (x, symbol, zone) in row_zones(app, &buf, w, 0) {
        row.push_str(&symbol);
        let end = x + ratatui::text::Span::raw(symbol.as_str()).width().max(1) as u16;
        let (entry, close) = match zone {
            Zone::TabBar { tab_idx } => ((true, tab_idx), false),
            Zone::TabBarClose { tab_idx } => ((true, tab_idx), true),
            Zone::BufferLine { slot_idx } => ((false, slot_idx), false),
            Zone::BufferLineClose { slot_idx } => ((false, slot_idx), true),
            Zone::None => {
                assert!(
                    [" ", "│", "…", "<", ">"].contains(&symbol.as_str()),
                    "column {x} shows {symbol:?} and no click reaches it"
                );
                continue;
            }
            other => panic!("column {x} of the top bar is {other:?}"),
        };
        assert_eq!(close, symbol == "✕", "column {x} shows {symbol:?}");
        match runs.last_mut() {
            Some((last, text, last_end)) if *last == entry && *last_end == x => {
                text.push_str(&symbol);
                *last_end = end;
            }
            _ => {
                assert!(
                    runs.iter().all(|r| r.0 != entry),
                    "{entry:?} is in two places"
                );
                runs.push((entry, symbol, end));
            }
        }
    }
    assert!(!runs.is_empty(), "no entry on the bar: {row:?}");
    for (entry, text, end) in runs {
        let label = entry_label(app, entry);
        if end >= w {
            // Cut off at the right edge.
            assert!(label.starts_with(text.trim_end()), "{text:?} in {row:?}");
        } else {
            assert_eq!(text, label, "{entry:?} in {row:?}");
        }
    }
    row
}

#[test]
fn a_top_bar_click_hits_what_is_drawn_whatever_the_windows() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = app_with_files(tmp.path(), &["a.rs", "b.md", "c.txt"]);
    assert_top_bar_clicks_what_is_drawn(&mut app, 80);

    tabnew_file(&mut app, tmp.path(), "d.toml");
    assert_top_bar_clicks_what_is_drawn(&mut app, 80);

    app.dispatch_ex("vsp");
    assert_top_bar_clicks_what_is_drawn(&mut app, 80);

    app.dispatch_action(crate::keymap_actions::AppAction::ToggleExplorer, 1);
    assert_top_bar_clicks_what_is_drawn(&mut app, 80);
    app.dispatch_action(crate::keymap_actions::AppAction::FocusRight, 1);
    assert_top_bar_clicks_what_is_drawn(&mut app, 80);
}

#[test]
fn a_top_bar_click_hits_what_is_drawn_when_buffers_are_cut_off() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = app_with_files(tmp.path(), &["one.txt", "two.txt", "three.txt", "four.txt"]);
    let row = assert_top_bar_clicks_what_is_drawn(&mut app, 30);
    assert!(row.contains('…'), "{row:?}");

    tabnew_file(&mut app, tmp.path(), "tab.txt");
    let row = assert_top_bar_clicks_what_is_drawn(&mut app, 60);
    assert!(row.contains('…') && row.ends_with("✕ "), "{row:?}");
}

#[test]
fn a_top_bar_click_hits_what_is_drawn_when_tabs_are_hidden() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = app_with_files(tmp.path(), &["a.txt"]);
    for name in ["b.txt", "c.txt", "d.txt", "e.txt", "f.txt"] {
        tabnew_file(&mut app, tmp.path(), name);
    }
    let row = assert_top_bar_clicks_what_is_drawn(&mut app, 40);
    assert!(row.contains('<'), "{row:?}");

    app.dispatch_ex("tabfirst");
    let row = assert_top_bar_clicks_what_is_drawn(&mut app, 40);
    assert!(row.contains('>'), "{row:?}");
}

#[test]
fn a_top_bar_click_hits_what_is_drawn_with_wide_names() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = app_with_files(tmp.path(), &["世界.txt", "ひらがな.rs"]);
    tabnew_file(&mut app, tmp.path(), "漢字.md");
    hjkl_engine::BufferEdit::replace_all(app.active_editor_mut().buffer_mut(), "edited");
    assert_top_bar_clicks_what_is_drawn(&mut app, 80);
    assert_top_bar_clicks_what_is_drawn(&mut app, 50);

    app.active_editor_mut().settings_mut().tabline_icons = false;
    assert_top_bar_clicks_what_is_drawn(&mut app, 80);
}

/// A source of `StubSource`'s items that asks for a preview pane.
struct PreviewStub(StubSource);
impl hjkl_picker::PickerLogic for PreviewStub {
    fn title(&self) -> &str {
        self.0.title()
    }
    fn item_count(&self) -> usize {
        self.0.item_count()
    }
    fn label(&self, i: usize) -> String {
        self.0.label(i)
    }
    fn match_text(&self, i: usize) -> String {
        self.0.match_text(i)
    }
    fn has_preview(&self) -> bool {
        true
    }
    fn select(&self, i: usize) -> hjkl_picker::PickerAction {
        self.0.select(i)
    }
    fn requery_mode(&self) -> hjkl_picker::RequeryMode {
        self.0.requery_mode()
    }
    fn enumerate(
        &mut self,
        q: Option<&str>,
        c: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> Option<std::thread::JoinHandle<()>> {
        self.0.enumerate(q, c)
    }
}

/// Draw `app` with its picker, click every cell and compare the zone with the
/// row drawn there. Returns the rows that can be clicked.
fn assert_picker_clicks_what_is_drawn(
    app: &mut App,
    labels: &[String],
    w: u16,
    h: u16,
) -> Vec<usize> {
    let buf = draw(app, w, h);
    let mut seen = Vec::new();
    let mut screen = String::new();
    for y in 0..h {
        let mut row: Option<(usize, String)> = None;
        for (x, symbol, zone) in row_zones(app, &buf, w, y) {
            screen.push_str(&symbol);
            match zone {
                Zone::PickerRow { row_idx } => {
                    let (idx, text) = row.get_or_insert((row_idx, String::new()));
                    assert_eq!(*idx, row_idx, "column {x}, row {y}");
                    text.push_str(&symbol);
                }
                Zone::None => {}
                other => panic!("column {x}, row {y} is {other:?}"),
            }
        }
        if let Some((idx, text)) = row {
            assert_eq!(text.trim_end(), labels[idx], "row {y}");
            seen.push(idx);
        }
    }
    assert_eq!(
        screen.matches("item-").count(),
        seen.len(),
        "a drawn row cannot be clicked"
    );
    seen
}

#[test]
fn a_picker_click_hits_the_row_that_is_drawn() {
    use crate::picker::Picker;

    let labels: Vec<String> = (0..30)
        .map(|i| {
            let wide = if i % 3 == 0 { " 世界" } else { "" };
            format!("item-{i:02}{wide}")
        })
        .collect();
    let tmp = tempfile::tempdir().unwrap();
    let mut app = app_with_files(tmp.path(), &["a.txt", "b.txt"]);
    app.dispatch_ex("vsp");

    for preview in [false, true] {
        let stub = StubSource(labels.clone());
        app.picker = Some(if preview {
            Picker::new(Box::new(PreviewStub(stub)))
        } else {
            Picker::new(Box::new(stub))
        });
        let seen = assert_picker_clicks_what_is_drawn(&mut app, &labels, 120, 24);
        assert_eq!(seen.first(), Some(&0));

        // Scrolled: the first row drawn is not the first item.
        app.picker.as_mut().unwrap().selected = 25;
        let seen = assert_picker_clicks_what_is_drawn(&mut app, &labels, 120, 24);
        assert!(seen[0] > 0 && seen.last() == Some(&25), "{seen:?}");
    }
}

/// Soft wrap draws a doc row on several screen rows; the gutter beside them
/// belongs to that doc row, as the text does.
#[test]
fn a_gutter_click_on_a_wrapped_line_names_that_line() {
    let mut app = make_app_with_content("abcdefghijkl\nline2", Rect::new(0, 0, 80, 24));
    set_win0_wrap(&mut app, hjkl_buffer::Wrap::Char, 4);

    for (screen_row, doc_row) in [(0, 0), (1, 0), (2, 0), (3, 1)] {
        assert_eq!(
            hit_test_zone(&app, 0, screen_row),
            Zone::Gutter { win_id: 0, doc_row },
            "screen row {screen_row}"
        );
        assert_eq!(blame_hover_doc_row(&app, 0, screen_row), Some(doc_row));
    }
}
