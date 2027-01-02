//! Tests of the renderer.

use super::annotations::{
    build_diag_overlays,
    row_in_viewport,
};
use super::*;
use crate::app::{
    DiagSeverity,
    window,
};
use hjkl_engine::Host;
use hjkl_vim::VimEditorExt;
use ratatui::style::Modifier;

/// An `App` with an unnamed, empty, non-splash buffer for the status-line
/// tests.
fn status_app() -> App {
    let mut app = App::new(None, false, None, None).unwrap();
    app.start_screen = None;
    app
}

/// Open `path` in `app` without touching the user's swap, undo or cursor
/// stores: swap is disabled for the session, and the undo/cursor
/// persistence is off.
fn open_isolated(app: &mut App, path: &std::path::Path) {
    app.disable_swapfiles();
    app.config.editor.undofile = false;
    app.config.editor.restore_cursor = false;
    app.dispatch_ex(&format!("e {}", path.display()));
}

/// Replace the active buffer's content (marks the buffer dirty).
fn set_content(app: &mut App, content: &str) {
    hjkl_engine::BufferEdit::replace_all(app.active_editor_mut().buffer_mut(), content);
}

/// A numbered buffer of `count` lines, cursor at `(row, col)`.
fn app_at_line(count: usize, row: usize, col: usize) -> App {
    let mut app = status_app();
    let content: String = (1..=count)
        .map(|i| format!("line{i}"))
        .collect::<Vec<_>>()
        .join("\n");
    set_content(&mut app, &content);
    app.active_editor_mut().jump_cursor(row, col);
    app
}

#[test]
fn status_line_normal_mode_no_name() {
    let app = status_app();
    let s = status_line_text(&app, 60);
    assert!(s.contains("NORMAL"), "got {s:?}");
    assert!(s.contains("[No Name]"), "got {s:?}");
    assert!(s.contains("1:1"), "got {s:?}");
    assert!(s.contains("100%"), "got {s:?}");
}

#[test]
fn status_line_dirty_marker() {
    let mut app = status_app();
    app.active_mut().filename = Some(std::path::PathBuf::from("foo.txt"));
    let clean = status_line_text(&app, 60);
    assert!(clean.contains("foo.txt"), "got {clean:?}");
    assert!(
        !clean.contains('\u{25cf}'),
        "clean status must not show the dirty marker: {clean:?}"
    );
    set_content(&mut app, "edited");
    let dirty = status_line_text(&app, 60);
    assert!(
        dirty.contains('\u{25cf}'),
        "dirty status must show the dirty marker: {dirty:?}"
    );
}

#[test]
fn status_line_percentage() {
    // row 4 of 10 = 50%
    let app = app_at_line(10, 4, 0);
    let s = status_line_text(&app, 60);
    assert!(s.contains("50%"), "got {s:?}");
}

#[test]
fn status_line_fits_width() {
    let mut app = app_at_line(100, 0, 0);
    app.active_mut().filename = Some(std::path::PathBuf::from("myfile.rs"));
    app.active_editor_mut().enter_insert_i(1);
    let width: u16 = 40;
    let s = status_line_text(&app, width);
    assert!(s.contains("INSERT"), "got {s:?}");
    assert_eq!(s.chars().count(), width as usize, "got {s:?}");
}

#[test]
fn status_line_readonly_tag() {
    let mut app = status_app();
    app.active_mut().filename = Some(std::path::PathBuf::from("foo.txt"));
    let without_tag = status_line_text(&app, 80);
    assert!(!without_tag.contains("[RO]"), "got {without_tag:?}");
    app.active_editor_mut().settings_mut().readonly = true;
    let s = status_line_text(&app, 80);
    assert!(s.contains("[RO]"), "readonly tag must appear: {s:?}");
}

#[test]
fn status_line_new_file_tag() {
    let td = tempfile::tempdir().unwrap();
    let path = td.path().join("newfile.txt");
    let mut app = status_app();
    open_isolated(&mut app, &path);
    let s = status_line_text(&app, 80);
    assert!(s.contains("newfile.txt"), "got {s:?}");
    assert!(s.contains("[New File]"), "new-file tag must appear: {s:?}");
}

#[test]
fn status_line_truncates_long_filename() {
    let mut app = status_app();
    let long = "some/very/long/path/to/a/deeply/nested/file.rs";
    app.active_mut().filename = Some(std::path::PathBuf::from(long));
    let width: u16 = 30;
    let s = status_line_text(&app, width);
    assert!(
        s.contains("\u{2026}/file.rs"),
        "truncated filename must keep the tail behind …: {s:?}"
    );
    assert_eq!(s.chars().count(), width as usize, "got {s:?}");
}

/// Truncating a filename that contains multibyte chars must not panic and
/// must cut on a char boundary.
#[test]
fn status_line_truncates_multibyte_filename_no_panic() {
    let mut app = status_app();
    app.active_mut().filename = Some(std::path::PathBuf::from("éàüöïâ.rs"));
    let width: u16 = 24;
    let s = status_line_text(&app, width);
    assert!(
        s.contains("\u{2026}rs"),
        "truncated multibyte name must keep the tail behind …: {s:?}"
    );
    assert_eq!(s.chars().count(), width as usize, "got {s:?}");
}

#[test]
fn status_line_reports_cursor_position_at_line_five() {
    // row 4 (0-based) → 5 in display
    let app = app_at_line(10, 4, 0);
    let s = status_line_text(&app, 60);
    assert!(s.contains("5:1"), "got {s:?}");
}

#[test]
fn top_bar_height_is_one() {
    assert_eq!(crate::app::TOP_BAR_HEIGHT, 1);
}

/// #303: `transparent = false` (the default) paints the editor text area +
/// gutter with the theme's editor background; `transparent = true` clears
/// the fill so the terminal's own background shows through.
#[test]
fn buffer_background_honours_transparent_flag() {
    use crate::app::App;
    use ratatui::style::{
        Color,
        Style,
    };

    // Opaque (default): the base background carries the theme's editor bg.
    let mut cfg = hjkl_app::config::Config::default();
    cfg.theme.transparent = false;
    let app = App::new(None, false, None, None)
        .unwrap()
        .with_config(cfg.clone());
    assert!(!app.theme_transparent);
    assert_eq!(
        buffer_background_style(&app),
        Style::default().bg(app.theme.ui.background),
        "opaque config must fill with the theme background"
    );
    // Sanity: a bg is actually set (not Reset).
    assert!(matches!(
        buffer_background_style(&app).bg,
        Some(Color::Rgb(_, _, _))
    ));

    // Transparent: no fill — BufferView.background is the empty default.
    cfg.theme.transparent = true;
    let app_t = App::new(None, false, None, None).unwrap().with_config(cfg);
    assert!(app_t.theme_transparent);
    assert_eq!(
        buffer_background_style(&app_t),
        Style::default(),
        "transparent config must leave the background unpainted (terminal shows through)"
    );
    assert_eq!(buffer_background_style(&app_t).bg, None);
}

/// A file's name in the explorer must be colored uniformly — every cell of
/// the name (including the LAST one) gets the filetype color, not a stray
/// default-white cell at the end.
#[test]
fn explorer_file_name_coloring_is_uniform() {
    use crate::app::App;
    use crate::keymap_actions::AppAction;
    use ratatui::{
        Terminal,
        backend::TestBackend,
    };

    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(tmp.path().join("a").join("b").join("c")).unwrap();
    std::fs::write(
        tmp.path().join("a").join("b").join("c").join("widget.rs"),
        b"x",
    )
    .unwrap();
    let _cwd = crate::test_cwd::CwdGuard::enter(tmp.path());

    // Open the DEEP file so there's no splash and its ancestors are expanded
    // (the white-last-char artifact only shows on nested rows).
    let mut app = App::new(Some("a/b/c/widget.rs".into()), false, None, None).unwrap();
    app.dispatch_action(AppAction::ToggleExplorer, 1);

    let backend = TestBackend::new(80, 24);
    let mut terminal = Terminal::new(backend).unwrap();
    // Draw twice: the first frame settles window rects/viewports.
    terminal.draw(|f| frame(f, &mut app)).unwrap();
    terminal.draw(|f| frame(f, &mut app)).unwrap();
    let buf = terminal.backend().buffer().clone();
    let text_color = app.theme.ui.text;

    // Locate the contiguous run of cells spelling "widget.rs".
    let name: Vec<char> = "widget.rs".chars().collect();
    let n = name.len() as u16;
    let cell_sym = |x: u16, y: u16| -> String {
        buf.cell((x, y))
            .map(|c| c.symbol().to_string())
            .unwrap_or_default()
    };
    let mut found: Option<(u16, u16)> = None;
    'scan: for y in 0..24u16 {
        for x in 0..(80 - n) {
            if (0..n).all(|i| cell_sym(x + i, y) == name[i as usize].to_string()) {
                found = Some((x, y));
                break 'scan;
            }
        }
    }
    let (sx, sy) = found.expect("widget.rs must be rendered in the explorer");
    let _ = text_color;

    // The icon (two cells before the name) carries the filetype color; the
    // whole name must share that exact color — no `Reset`/white cells.
    let icon_fg = buf.cell((sx - 2, sy)).unwrap().fg;
    assert_ne!(icon_fg, Color::Reset, "icon should be filetype-colored");
    let fgs: Vec<Color> = (0..n).map(|i| buf.cell((sx + i, sy)).unwrap().fg).collect();
    assert!(
        fgs.iter().all(|&f| f == icon_fg),
        "every cell of the name must share the filetype color (no uncolored/white \
             cells); icon_fg={icon_fg:?} name fgs={fgs:?}"
    );
}

/// The explorer's text-derived render data is cached against the buffer's
/// `dirty_gen` (P7). A reconcile that ADDS an entry must invalidate it: the
/// new row has to get its overlay glyph/color (from `overlay_nodes`) and its
/// `<US><id>` tail has to be concealed (from `conceals`). A stale cache
/// shows up as an unstyled, un-concealed row.
#[test]
fn explorer_render_cache_invalidates_on_reconcile() {
    use crate::app::App;
    use crate::keymap_actions::AppAction;
    use hjkl_engine::BufferEdit;
    use ratatui::{
        Terminal,
        backend::TestBackend,
    };

    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("existing.txt"), "hi").unwrap();
    let _cwd = crate::test_cwd::CwdGuard::enter(tmp.path());

    let mut app = App::new(Some("existing.txt".into()), false, None, None).unwrap();
    app.dispatch_action(AppAction::ToggleExplorer, 1);

    let backend = TestBackend::new(80, 24);
    let mut terminal = Terminal::new(backend).unwrap();
    // Two frames: window rects settle AND the cache gets populated for the
    // pre-reconcile buffer generation.
    terminal.draw(|f| frame(f, &mut app)).unwrap();
    terminal.draw(|f| frame(f, &mut app)).unwrap();

    let find_run = |buf: &ratatui::buffer::Buffer, needle: &str| -> Option<(u16, u16)> {
        let chars: Vec<String> = needle.chars().map(|c| c.to_string()).collect();
        let n = chars.len() as u16;
        // Skip row 0: the tab/buffer bar also spells out file names.
        for y in 1..24u16 {
            for x in 0..(80 - n) {
                if (0..n).all(|i| {
                    buf.cell((x + i, y)).map(|c| c.symbol()) == Some(chars[i as usize].as_str())
                }) {
                    return Some((x, y));
                }
            }
        }
        None
    };

    assert!(
        find_run(terminal.backend().buffer(), "newfile.rs").is_none(),
        "newfile.rs must not exist before the reconcile"
    );

    // Add a root-depth entry and reconcile — this creates the file on disk
    // and rewrites the explorer buffer (new `dirty_gen`).
    let idx = app
        .slots()
        .iter()
        .position(|s| s.is_explorer())
        .expect("explorer slot");
    let cur = app.slots()[idx].buffer().as_string();
    let newtext = format!("{cur}\n  newfile.rs");
    BufferEdit::replace_all(app.slots_mut()[idx].buffer_mut(), &newtext);
    app.reconcile_window_editors();
    app.maybe_reconcile_explorer();

    terminal.draw(|f| frame(f, &mut app)).unwrap();
    let buf = terminal.backend().buffer().clone();

    let (sx, sy) = find_run(&buf, "newfile.rs")
        .expect("the reconciled entry must render (stale cached tree otherwise)");

    // Overlay data rebuilt: the icon two cells left of the name is painted
    // and carries a definite fg. A stale `overlay_nodes` has no slot for
    // this row, so the overlay loop skips it entirely.
    let icon = buf.cell((sx - 2, sy)).expect("icon cell");
    assert_ne!(
        icon.symbol().trim(),
        "",
        "new row must get its overlay icon glyph"
    );
    assert_ne!(
        icon.fg,
        Color::Reset,
        "new row's icon must get its filetype color"
    );

    // Conceals rebuilt: the `<US><id>` tail after the name is hidden.
    let n = "newfile.rs".chars().count() as u16;
    for i in 0..4u16 {
        let sym = buf
            .cell((sx + n + i, sy))
            .map(|c| c.symbol().to_string())
            .unwrap_or_default();
        assert!(
            sym.trim().is_empty(),
            "the id tail after the new entry must stay concealed, saw {sym:?} at +{i}"
        );
    }
}

/// `:diffsplit` paints DiffChange line bands and DiffText char highlights
/// (#208 Phase 2). One line differs; its changed characters get the stronger
/// DiffText bg and the rest of the line gets the DiffChange band bg.
#[test]
fn diffsplit_paints_change_band_and_difftext() {
    use crate::app::App;
    use ratatui::{
        Terminal,
        backend::TestBackend,
    };

    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("a.txt");
    let b = tmp.path().join("b.txt");
    std::fs::write(&a, "alpha\nbeta\ngamma\n").unwrap();
    std::fs::write(&b, "alpha\nBETA\ngamma\n").unwrap();

    let mut app = App::new(Some(a), false, None, None).unwrap();
    app.dispatch_ex(&format!("diffsplit {}", b.display()));

    let backend = TestBackend::new(80, 24);
    let mut terminal = Terminal::new(backend).unwrap();
    // Draw twice so window rects/viewports settle before the overlay pass.
    terminal.draw(|f| frame(f, &mut app)).unwrap();
    terminal.draw(|f| frame(f, &mut app)).unwrap();
    let buf = terminal.backend().buffer().clone();

    let change_bg = Color::Rgb(32, 42, 60);
    let text_bg = Color::Rgb(48, 78, 110);

    let mut has_change = false;
    let mut has_text = false;
    for y in 0..24u16 {
        for x in 0..80u16 {
            if let Some(c) = buf.cell((x, y)) {
                if c.bg == change_bg {
                    has_change = true;
                }
                if c.bg == text_bg {
                    has_text = true;
                }
            }
        }
    }
    assert!(has_change, "a DiffChange band must be painted");
    assert!(has_text, "a DiffText char highlight must be painted");
}

/// Filler rows (#250) keep both diff windows aligned: a line only present in
/// one buffer pushes a blank `DiffDelete`-tinted filler into the other, so a
/// shared line below the insertion lands on the SAME screen row in both
/// windows.
#[test]
fn diffsplit_filler_aligns_shared_line() {
    use crate::app::App;
    use ratatui::{
        Terminal,
        backend::TestBackend,
    };

    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("a.txt");
    let b = tmp.path().join("b.txt");
    // `ins` exists only in b → a gets a filler row before the later lines.
    // The shared marker `zebra` sits well below the transient top-right
    // toast so the alignment check isn't occluded by it.
    std::fs::write(&a, "l0\nl1\nl2\nl3\nl4\nl5\nzebra\n").unwrap();
    std::fs::write(&b, "l0\nl1\nins\nl2\nl3\nl4\nl5\nzebra\n").unwrap();

    let mut app = App::new(Some(a), false, None, None).unwrap();
    app.dispatch_ex(&format!("diffsplit {}", b.display()));

    let backend = TestBackend::new(80, 24);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| frame(f, &mut app)).unwrap();
    terminal.draw(|f| frame(f, &mut app)).unwrap();
    let buf = terminal.backend().buffer().clone();

    let cell_sym = |x: u16, y: u16| -> String {
        buf.cell((x, y))
            .map(|c| c.symbol().to_string())
            .unwrap_or_default()
    };
    // Find both occurrences of the shared marker (one per window).
    let needle: Vec<char> = "zebra".chars().collect();
    let n = needle.len() as u16;
    let mut gamma_rows = Vec::new();
    for y in 0..24u16 {
        for x in 0..(80 - n) {
            if (0..n).all(|i| cell_sym(x + i, y) == needle[i as usize].to_string()) {
                gamma_rows.push(y);
            }
        }
    }
    assert_eq!(
        gamma_rows.len(),
        2,
        "gamma must render once per diff window; got {gamma_rows:?}"
    );
    assert_eq!(
        gamma_rows[0], gamma_rows[1],
        "filler must align `gamma` on the same screen row in both windows"
    );

    // A DiffDelete filler row must be painted (muted dark red).
    let filler_bg = Color::Rgb(60, 32, 32);
    let has_filler =
        (0..24u16).any(|y| (0..80u16).any(|x| buf.cell((x, y)).map(|c| c.bg) == Some(filler_bg)));
    assert!(has_filler, "a DiffDelete filler row must be painted");
}

// ── Audit D2: diagnostics clipped to the visible viewport ──────────────

/// `row_in_viewport` is the shared predicate `build_diag_overlays` and the
/// eol-hint builder use to skip off-screen diagnostics. `vp_top` is
/// inclusive, `vp_bot` is exclusive — matches the `top_row..top_row+height`
/// convention used everywhere else in the renderer (e.g. `visible_signs`).
#[test]
fn row_in_viewport_bounds() {
    assert!(!row_in_viewport(4, 5, 10), "row before vp_top is out");
    assert!(row_in_viewport(5, 5, 10), "vp_top is inclusive");
    assert!(row_in_viewport(9, 5, 10), "last visible row is inclusive");
    assert!(!row_in_viewport(10, 5, 10), "vp_bot is exclusive");
    assert!(!row_in_viewport(500, 5, 10), "far off-screen row is out");
}

/// The viewport clip must live in the shared `visible_diags` precompute:
/// only a diagnostic whose `start_row` is inside `[vp_top, vp_bot)` may
/// reach `build_diag_overlays` at all. This is the direct regression
/// guard for the audit D2 allocation-churn bug — a diagnostic thousands
/// of lines off-screen must neither appear in the output nor be touched
/// by the overlay `.map()`.
#[test]
fn build_diag_overlays_clips_to_viewport() {
    use crate::app::{
        App,
        LspDiag,
    };

    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("diag_clip.txt");
    let content: String = (0..500).map(|i| format!("line {i}\n")).collect();
    std::fs::write(&path, &content).unwrap();

    let mut app = App::new(Some(path), false, None, None).unwrap();
    let mk = |row: usize, msg: &str| LspDiag {
        start_row: row,
        start_col: 0,
        end_row: row,
        end_col: 3,
        severity: DiagSeverity::Error,
        message: msg.to_string(),
        source: None,
        code: None,
        range: lsp_types::Range::default(),
    };
    app.slots_mut()[0].lsp_diags = vec![
        mk(0, "top edge, in range"),
        mk(5, "middle, in range"),
        mk(49, "bottom edge, in range (vp_bot exclusive at 50)"),
        mk(50, "just past vp_bot, out"),
        mk(400, "far off-screen, out"),
    ];
    let clip = |vp_top: usize, vp_bot: usize| {
        let visible: Vec<&LspDiag> = app.slots()[0]
            .lsp_diags
            .iter()
            .filter(|d| row_in_viewport(d.start_row, vp_top, vp_bot))
            .collect();
        build_diag_overlays(&visible, &app.theme.ui)
    };

    let overlays = clip(0, 50);
    let mut rows: Vec<usize> = overlays.iter().map(|o| o.row).collect();
    rows.sort_unstable();
    assert_eq!(
        rows,
        vec![0, 5, 49],
        "only diagnostics with start_row in [0, 50) may produce an overlay"
    );

    // Scrolling the viewport down must reveal the previously off-screen
    // diagnostic and hide the ones that scrolled out — proves the clip is
    // a real viewport window, not a fixed cutoff.
    let overlays2 = clip(400, 450);
    let rows2: Vec<usize> = overlays2.iter().map(|o| o.row).collect();
    assert_eq!(rows2, vec![400]);
}

/// End-to-end regression guard: a diagnostic on a visible row must still
/// render its EOL ghost-text hint exactly as before the viewport clip —
/// the clip must be invisible for on-screen rows. `diagnostics_inline`
/// defaults to `all`, so no config is needed to enable the hint.
#[test]
fn visible_diagnostic_eol_hint_still_renders() {
    use crate::app::{
        App,
        LspDiag,
    };
    use ratatui::{
        Terminal,
        backend::TestBackend,
    };

    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("diag_eol.rs");
    // Plenty of trailing lines so a diagnostic near the end is off-screen
    // while the cursor (row 0) stays on-screen.
    let content: String = std::iter::once("let x = 1;\n".to_string())
        .chain((0..500).map(|i| format!("// filler {i}\n")))
        .collect();
    std::fs::write(&path, &content).unwrap();

    let mut app = App::new(Some(path), false, None, None).unwrap();
    app.slots_mut()[0].lsp_diags = vec![
        LspDiag {
            start_row: 0,
            start_col: 0,
            end_row: 0,
            end_col: 1,
            severity: DiagSeverity::Error,
            message: "visible unused variable".to_string(),
            source: None,
            code: None,
            range: lsp_types::Range::default(),
        },
        LspDiag {
            start_row: 450,
            start_col: 0,
            end_row: 450,
            end_col: 1,
            severity: DiagSeverity::Error,
            message: "offscreen diagnostic".to_string(),
            source: None,
            code: None,
            range: lsp_types::Range::default(),
        },
    ];

    let backend = TestBackend::new(80, 24);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| frame(f, &mut app)).unwrap();
    terminal.draw(|f| frame(f, &mut app)).unwrap();
    let buf = terminal.backend().buffer().clone();

    let mut rendered = String::new();
    for y in 0..24u16 {
        for x in 0..80u16 {
            if let Some(c) = buf.cell((x, y)) {
                rendered.push_str(c.symbol());
            }
        }
    }
    assert!(
        rendered.contains("visible unused variable"),
        "the cursor-row diagnostic's EOL hint must still render: {rendered:?}"
    );
    assert!(
        !rendered.contains("offscreen diagnostic"),
        "the far off-screen diagnostic must never reach the screen buffer"
    );
}

/// End-to-end regression guard for the shared `visible_diags` precompute:
/// a diagnostic on a visible row must still paint its underline overlay
/// at exactly the diagnostic's row/col, AND its EOL hint must render —
/// both consumers read the same pre-filtered list, so a wrong filter (or
/// a consumer that regressed to re-scanning) shows up here as a missing
/// or misplaced overlay.
#[test]
fn diag_overlay_underline_lands_on_the_diag_span_after_precompute() {
    use crate::app::{
        App,
        LspDiag,
    };
    use ratatui::{
        Terminal,
        backend::TestBackend,
    };

    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("diag_overlay.rs");
    // Row 0 is the only line: the diagnostic span covers chars 4..7
    // ("x = 1" → `x = 1;`), and its message must render as an EOL hint.
    std::fs::write(&path, "let x = 1;\n").unwrap();

    let mut app = App::new(Some(path), false, None, None).unwrap();
    app.slots_mut()[0].lsp_diags = vec![LspDiag {
        start_row: 0,
        start_col: 4,
        end_row: 0,
        end_col: 7,
        severity: DiagSeverity::Error,
        message: "overlay anchor".to_string(),
        source: None,
        code: None,
        range: lsp_types::Range::default(),
    }];

    let backend = TestBackend::new(80, 10);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| frame(f, &mut app)).unwrap();
    let buf = terminal.backend().buffer().clone();

    // Locate the 'x' of "let x = 1;" — the first cell past the gutter.
    let row0: Vec<(u16, &ratatui::buffer::Cell)> = (0..80u16)
        .filter_map(|x| buf.cell((x, 0)).map(|c| (x, c)))
        .collect();
    let x_col = row0
        .iter()
        .find(|(_, c)| c.symbol() == "x")
        .unwrap_or_else(|| panic!("row 0 must contain the 'x' of 'let x = 1;'"))
        .0;
    // The underline overlay covers doc cols 4..7 → the three cells at
    // x_col..x_col+3 ("x = 1" is 5 chars: 'x',' ','=',' ','1' — the
    // span is cols 4..7, which are 'x',' ','=' ... wait, 0-based: the
    // span covers chars 4,5,6 of "let x = 1;"). Assert exactly those
    // cells carry the UNDERLINED modifier and their neighbours do not.
    for (i, expected) in [(0, true), (1, true), (2, true), (3, false)] {
        let c = buf
            .cell((x_col + i, 0))
            .unwrap_or_else(|| panic!("cell ({}, 0) exists", x_col + i));
        assert_eq!(
            c.modifier.contains(Modifier::UNDERLINED),
            expected,
            "diag underline must cover exactly the span cells (offset {i} from 'x')"
        );
    }
    // The EOL hint for the same diagnostic must still render (it reads
    // the same pre-filtered list).
    let mut rendered = String::new();
    for y in 0..10u16 {
        for x in 0..80u16 {
            if let Some(c) = buf.cell((x, y)) {
                rendered.push_str(c.symbol());
            }
        }
    }
    assert!(
        rendered.contains("overlay anchor"),
        "the diagnostic's EOL hint must render: {rendered:?}"
    );
}

/// End-to-end: a markdown fenced code block's tint must cover whole
/// lines, and the cursorline must show through it on the cursor's row.
/// Exercises the real chain — markdown grammar → `hjkl_syntax` span table
/// → `BufferView::paint_row` — which the unit tests either side of it
/// only cover with synthetic spans.
#[test]
#[ignore = "network + compiler: fetches the markdown grammar"]
fn markdown_code_block_tint_covers_whole_lines_and_yields_to_cursorline() {
    use crate::app::App;
    use ratatui::{
        Terminal,
        backend::TestBackend,
    };

    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("block.md");
    // Cursor starts on row 0 ("# Title"), so the block rows below it are
    // all non-cursor rows; row 3 ("ls -la") is the one we then move to.
    std::fs::write(&path, "# Title\n\n```bash\nls -la\n\necho hi\n```\n").unwrap();

    let mut app = App::new(Some(path), false, None, None).unwrap();
    let backend = TestBackend::new(80, 24);
    let mut terminal = Terminal::new(backend).unwrap();
    // Draw until the grammar has loaded and spans are installed (the
    // first frames settle window rects and kick off the parse).
    let mut buf = None;
    for _ in 0..200 {
        app.poll_grammar_loads();
        app.recompute_and_install();
        terminal.draw(|f| frame(f, &mut app)).unwrap();
        let b = terminal.backend().buffer().clone();
        // Settled when the code-block row's TEXT is tinted differently
        // from a row outside the block. Comparing trailing cells instead
        // would also match a half-painted first frame.
        let block_text = b.cell((6, 3)).map(|c| c.bg);
        if block_text != b.cell((6, 0)).map(|c| c.bg) {
            buf = Some(b);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let buf = buf.expect("markdown code-block spans never reached the screen buffer");

    // Text starts after the number gutter; find it from the block's own
    // line so the assertions never straddle a gutter cell.
    let text_x = (0u16..80)
        .find(|&x| buf.cell((x, 3)).unwrap().symbol() == "l")
        .expect("row 3 renders `ls -la`");
    // Rows 2..=6 are the block (both fences included). Every cell on each
    // of them — text, trailing, and the blank row inside the block —
    // carries the same tint, and it is not the plain editor bg.
    let plain_bg = buf.cell((79, 0)).unwrap().bg;
    let block_bg = buf.cell((79, 3)).unwrap().bg;
    assert_ne!(block_bg, plain_bg, "code block must be tinted");
    for y in 2u16..=6 {
        for x in text_x..80 {
            assert_eq!(
                buf.cell((x, y)).unwrap().bg,
                block_bg,
                "row {y} col {x}: block tint must cover the whole line"
            );
        }
    }

    // Move the cursor onto the OPENING FENCE row: the cursorline owns it
    // whole, including the ``` characters (markdown captures those as
    // `@markup.raw.block` a second time, as their own narrow span).
    app.dispatch_ex("3");
    terminal.draw(|f| frame(f, &mut app)).unwrap();
    terminal.draw(|f| frame(f, &mut app)).unwrap();
    let fence_buf = terminal.backend().buffer().clone();
    let fence_bg = fence_buf.cell((79, 2)).unwrap().bg;
    assert_ne!(fence_bg, block_bg, "cursorline must own the fence row too");
    for x in (text_x + 1)..80 {
        assert_eq!(
            fence_buf.cell((x, 2)).unwrap().bg,
            fence_bg,
            "col {x}: the ``` cells must yield to the cursorline"
        );
    }

    // Move the cursor onto a block row: the cursorline now owns it.
    app.dispatch_ex("4");
    terminal.draw(|f| frame(f, &mut app)).unwrap();
    terminal.draw(|f| frame(f, &mut app)).unwrap();
    let buf = terminal.backend().buffer().clone();
    let cursor_bg = buf.cell((79, 3)).unwrap().bg;
    assert_ne!(
        cursor_bg, block_bg,
        "cursorline bg must override the block tint"
    );
    // From `text_x + 1`: the first text cell holds the cursor itself,
    // painted reversed.
    for x in (text_x + 1)..80 {
        let cell = buf.cell((x, 3)).unwrap();
        assert_eq!(
            cell.bg, cursor_bg,
            "col {x}: the whole cursor row carries the cursorline bg"
        );
    }
    // Neighbouring block rows keep the tint.
    assert_eq!(buf.cell((79, 2)).unwrap().bg, block_bg);
    assert_eq!(buf.cell((79, 4)).unwrap().bg, block_bg);
}

/// The matchparen partner must not look like a second cursor: the cursor
/// cell keeps its reversed block, the partner gets the muted matchparen
/// bg with no `REVERSED`. Before, both cells were painted
/// `BOLD | REVERSED` and `%` jumped between two identical blocks.
#[test]
fn matchparen_partner_is_muted_next_to_the_cursor_block() {
    use crate::app::App;
    use hjkl_buffer::Position;
    use ratatui::{
        Terminal,
        backend::TestBackend,
    };

    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("pair.txt");
    std::fs::write(&path, "foo(bar)baz\n").unwrap();

    let mut app = App::new(Some(path), false, None, None).unwrap();
    // Cursor on the `(` at col 3; its partner is the `)` at col 7.
    app.active_editor_mut()
        .buffer_mut()
        .set_cursor(Position::new(0, 3));
    app.sync_after_engine_mutation();
    assert_eq!(
        app.matchparen_cells(),
        Some([(0, 3), (0, 7)]),
        "precondition: the pair must resolve, or this test asserts nothing"
    );

    let backend = TestBackend::new(60, 8);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| frame(f, &mut app)).unwrap();
    terminal.draw(|f| frame(f, &mut app)).unwrap();
    let buf = terminal.backend().buffer().clone();

    // Locate both cells by their glyphs on the buffer's first screen row.
    let col_of = |ch: &str| {
        (0..60u16)
            .find(|&x| buf.cell((x, 0)).unwrap().symbol() == ch)
            .unwrap_or_else(|| panic!("no `{ch}` on row 0"))
    };
    let open = buf.cell((col_of("("), 0)).unwrap();
    let close = buf.cell((col_of(")"), 0)).unwrap();

    assert!(
        open.modifier.contains(Modifier::REVERSED),
        "the cursor's own cell keeps the reversed cursor block"
    );
    assert!(
        !close.modifier.contains(Modifier::REVERSED),
        "the partner must NOT be reversed — that is what made it read as a \
             second cursor"
    );
    assert_eq!(
        close.bg, app.theme.ui.match_paren_bg,
        "the partner carries the muted matchparen bg"
    );
    assert!(
        close.modifier.contains(Modifier::BOLD),
        "the partner stays bold so it is still easy to spot"
    );
}

/// `:set nofoldenable` shows every line again while the folds keep their
/// closed state, so `:set foldenable` puts them back exactly as they were.
/// The render path read the fold list directly, so `nofoldenable` changed
/// nothing on screen — the only way out of a fold was to open it.
#[test]
fn nofoldenable_renders_folded_lines_without_discarding_the_fold() {
    use crate::app::App;
    use ratatui::{
        Terminal,
        backend::TestBackend,
    };

    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("fold.txt");
    std::fs::write(&path, "region {{{\nhidden body\nend }}}\ntail\n").unwrap();

    let mut app = App::new(Some(path), false, None, None).unwrap();
    app.dispatch_ex("set foldmethod=marker foldlevelstart=0");
    app.recompute_and_install();
    let folds = app.active_editor().buffer().folds();
    assert_eq!(folds.len(), 1, "precondition: one marker fold");
    assert!(folds[0].closed, "precondition: it starts closed");

    let backend = TestBackend::new(40, 8);
    let mut terminal = Terminal::new(backend).unwrap();
    let screen = |t: &Terminal<TestBackend>| {
        let b = t.backend().buffer().clone();
        (0..8u16)
            .map(|y| {
                (0..40u16)
                    .map(|x| b.cell((x, y)).unwrap().symbol().to_string())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    terminal.draw(|f| frame(f, &mut app)).unwrap();
    terminal.draw(|f| frame(f, &mut app)).unwrap();
    assert!(
        !screen(&terminal).contains("hidden body"),
        "precondition: the closed fold hides its body"
    );

    app.dispatch_ex("set nofoldenable");
    terminal.draw(|f| frame(f, &mut app)).unwrap();
    terminal.draw(|f| frame(f, &mut app)).unwrap();
    assert!(
        screen(&terminal).contains("hidden body"),
        "nofoldenable must show the folded lines"
    );
    assert!(
        app.active_editor().buffer().folds()[0].closed,
        "the fold itself stays closed, so `set foldenable` restores it"
    );

    app.dispatch_ex("set foldenable");
    terminal.draw(|f| frame(f, &mut app)).unwrap();
    terminal.draw(|f| frame(f, &mut app)).unwrap();
    assert!(
        !screen(&terminal).contains("hidden body"),
        "re-enabling folds hides the body again"
    );
}

/// Render `app` at 60x12 and return the drawn buffer.
fn draw_frame(app: &mut App, w: u16, h: u16) -> ratatui::buffer::Buffer {
    use ratatui::{
        Terminal,
        backend::TestBackend,
    };
    let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
    // Twice: the first frame settles window rects / viewports.
    terminal.draw(|f| frame(f, app)).unwrap();
    terminal.draw(|f| frame(f, app)).unwrap();
    terminal.backend().buffer().clone()
}

/// Cells left on the TERMINAL's own background — the holes a theme is
/// supposed to cover.
fn reset_bg_cells(buf: &ratatui::buffer::Buffer, w: u16, h: u16) -> usize {
    (0..h)
        .flat_map(|y| (0..w).map(move |x| (x, y)))
        .filter(|&(x, y)| buf.cell((x, y)).is_some_and(|c| c.bg == Color::Reset))
        .count()
}

fn themed_app(path: Option<std::path::PathBuf>) -> App {
    let mut app = App::new(path, false, None, None).unwrap();
    // A scheme whose background is nothing like the terminal default, so a
    // missed region shows up as `Color::Reset` rather than a lucky match.
    assert!(app.apply_named_theme("dracula"), "dracula must be bundled");
    app
}

/// The theme's background belongs to the WHOLE terminal, not just the
/// editor pane. The splash screen is the clearest case: it paints no
/// background of its own, so every cell used to be the terminal's colour
/// and the theme visibly stopped at the editor.
#[test]
fn splash_screen_is_painted_on_the_theme_background() {
    let mut app = themed_app(None);
    let buf = draw_frame(&mut app, 60, 12);
    assert_eq!(
        reset_bg_cells(&buf, 60, 12),
        0,
        "no cell may fall back to the terminal background"
    );
    assert_eq!(
        buf.cell((0, 1)).unwrap().bg,
        app.theme.ui.background,
        "the splash area carries the theme background"
    );
}

/// Same for every layout that mixes chrome with buffers — tabline row,
/// explorer pane, split separator, quickfix dock, floating overlays.
#[test]
fn no_layout_leaves_terminal_background_showing() {
    use crate::keymap_actions::AppAction;
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("bg.txt");
    std::fs::write(&path, "hello\nworld\n").unwrap();

    let mut with_explorer = themed_app(Some(path.clone()));
    with_explorer.dispatch_action(AppAction::ToggleExplorer, 1);

    let mut with_split = themed_app(Some(path.clone()));
    with_split.dispatch_ex("vsp");

    let mut with_tabs = themed_app(Some(path.clone()));
    with_tabs.dispatch_ex("tabnew");

    let mut with_dock = themed_app(Some(path.clone()));
    with_dock.dispatch_ex("copen");

    let mut with_picker = themed_app(Some(path.clone()));
    with_picker.dispatch_ex("Files");

    let mut with_cmdline = themed_app(Some(path));
    with_cmdline.open_command_prompt();

    for (name, app) in [
        ("explorer", &mut with_explorer),
        ("vsplit", &mut with_split),
        ("tabs", &mut with_tabs),
        ("quickfix", &mut with_dock),
        ("picker", &mut with_picker),
        ("cmdline", &mut with_cmdline),
    ] {
        let buf = draw_frame(app, 60, 12);
        assert_eq!(
            reset_bg_cells(&buf, 60, 12),
            0,
            "{name}: cells still on the terminal background"
        );
    }
}

/// The split separator resets its cell before drawing the glyph (so no
/// wide character bleeds through), which also dropped the frame's base
/// background — it has to paint it back.
#[test]
fn split_separator_cell_carries_the_theme_background() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("sep.txt");
    std::fs::write(&path, "hello\n").unwrap();
    let mut app = themed_app(Some(path));
    app.dispatch_ex("vsp");
    let buf = draw_frame(&mut app, 60, 12);

    let sep = (0..60u16)
        .find(|&x| buf.cell((x, 0)).is_some_and(|c| c.symbol() == "│"))
        .expect("a vertical split draws a `│` separator on row 0");
    assert_eq!(
        buf.cell((sep, 0)).unwrap().bg,
        app.theme.ui.background,
        "the separator column must be on the theme background"
    );
}

/// Toasts clear their rect before drawing, so they need an explicit
/// background or they punch a terminal-coloured hole in the theme.
#[test]
fn toast_popup_is_painted_on_the_panel_background() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("toast.txt");
    std::fs::write(&path, "hello\n").unwrap();
    let mut app = themed_app(Some(path));
    // `:colorscheme` reports what it applied — a real toast from a real
    // command, rather than a hand-pushed one that could drift from how
    // the app actually notifies.
    app.dispatch_ex("colorscheme dracula");
    let buf = draw_frame(&mut app, 60, 12);

    // Find the toast's top-left border corner.
    let corner = (0..12u16)
        .flat_map(|y| (0..60u16).map(move |x| (x, y)))
        .find(|&(x, y)| buf.cell((x, y)).is_some_and(|c| c.symbol() == "┌"))
        .expect("an active toast draws a bordered box");
    assert_eq!(
        buf.cell(corner).unwrap().bg,
        app.theme.ui.panel_bg,
        "the toast border sits on the panel background"
    );
    // A cell inside the box too, not just the frame.
    let inside = (corner.0 + 1, corner.1 + 1);
    assert_eq!(
        buf.cell(inside).unwrap().bg,
        app.theme.ui.panel_bg,
        "the toast interior is filled, not left transparent"
    );
}

/// `theme.transparent` keeps the terminal's own background — the frame
/// fill must not defeat it.
#[test]
fn transparent_theme_still_shows_the_terminal_background() {
    let mut cfg = hjkl_app::config::Config::default();
    cfg.theme.transparent = true;
    let mut app = App::new(None, false, None, None).unwrap().with_config(cfg);
    assert!(app.theme_transparent, "precondition: transparency is on");
    let buf = draw_frame(&mut app, 60, 12);
    assert!(
        reset_bg_cells(&buf, 60, 12) > 400,
        "most of the screen must still be the terminal background"
    );
}

/// The start screen is a title card: it takes the whole terminal. The
/// status line used to be drawn underneath it, so the splash read as a
/// half-drawn editor with a mode badge under the art.
#[test]
fn start_screen_covers_the_whole_terminal() {
    let mut app = themed_app(None);
    assert!(app.start_screen.is_some(), "precondition: splash is up");
    let buf = draw_frame(&mut app, 60, 12);

    let screen: String = (0..12u16)
        .map(|y| {
            (0..60u16)
                .map(|x| buf.cell((x, y)).unwrap().symbol().to_string())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        !screen.contains("NORMAL") && !screen.contains("START"),
        "no mode badge may show while the splash is up:\n{screen}"
    );
    // The last row belongs to the splash too — nothing painted a status
    // line there.
    let last_row: String = (0..60u16)
        .map(|x| buf.cell((x, 11)).unwrap().symbol().to_string())
        .collect();
    assert!(
        last_row.trim().is_empty(),
        "the bottom row must be part of the splash, got {last_row:?}"
    );
}

/// Opening a file means no splash at all, so the status line is back.
#[test]
fn status_line_returns_once_the_splash_is_gone() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("s.txt");
    std::fs::write(&path, "hello\n").unwrap();
    let mut app = themed_app(Some(path));
    assert!(app.start_screen.is_none(), "precondition: no splash");
    let buf = draw_frame(&mut app, 60, 12);
    let last_row: String = (0..60u16)
        .map(|x| buf.cell((x, 11)).unwrap().symbol().to_string())
        .collect();
    assert!(
        last_row.contains("NORMAL"),
        "the status line must be drawn without a splash, got {last_row:?}"
    );
}

// ── Fix 2: screen_rect derived from the focused window's viewport ──────

/// `App::screen_rect()` must return the real terminal size even with a
/// split open. Before the fix it derived from the FOCUSED window's
/// viewport — but this render loop sets each window's viewport to its
/// PANE dims (`publish_viewport_size`, `vp.height = area.height`), so
/// with a horizontal split the old `screen_rect()` returned the
/// focused pane's height, not the terminal's. That broke the
/// status-line hit-test (mouse/hit.rs) and context-menu clamping/hover
/// (event_loop/mouse_events.rs): right-clicking the real bottom row resolved to a
/// mid-screen zone instead of `Zone::StatusLine`.
#[test]
fn screen_rect_is_real_terminal_rect_with_split() {
    use crate::app::App;
    use crate::app::mouse::{
        Zone,
        hit_test_zone,
    };
    use ratatui::{
        Terminal,
        backend::TestBackend,
    };

    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("split_screen_rect.txt");
    std::fs::write(&path, "l0\nl1\nl2\nl3\nl4\n").unwrap();

    let mut app = App::new(Some(path), false, None, None).unwrap();
    // Horizontal split: the focused window's pane is roughly half the
    // terminal height, so a bug in `screen_rect()` shows up as a wrong
    // height rather than accidentally matching by coincidence.
    app.dispatch_ex("sp");

    let backend = TestBackend::new(80, 24);
    let mut terminal = Terminal::new(backend).unwrap();
    // Draw twice: the first frame settles window rects/viewports (same
    // pattern as the other TestBackend tests in this file).
    terminal.draw(|f| frame(f, &mut app)).unwrap();
    terminal.draw(|f| frame(f, &mut app)).unwrap();

    let screen = app.screen_rect();
    assert_eq!(
        (screen.width, screen.height),
        (80, 24),
        "screen_rect() must report the real 80x24 terminal, not the \
             focused pane's shrunken dims"
    );

    // The real bottom row (23, 0-based on a 24-row terminal) must
    // hit-test as the status line. With the pre-fix `screen_rect()`
    // undercounting the height, this row is ABOVE the (wrongly
    // computed) status row, so it fell through to whatever window pane
    // occupies row 23 instead.
    let zone = hit_test_zone(&app, 10, 23);
    assert_eq!(
        zone,
        Zone::StatusLine,
        "row 23 (the real bottom row) must hit-test as the status line; got {zone:?}"
    );
}

// ── Fix 5: completion popup anchored to the stale slot-editor viewport ──

/// `completion_popup` used to read `app.slots()[slot_idx].editor.host().viewport()`
/// — the SLOT bridge editor's viewport, which stays pinned at its
/// creation `top_row` (#151: per-window editors own scroll, not the
/// slot bridge). Scroll a window deep, open a completion popup anchored
/// near the new (scrolled) cursor row, and check the popup actually
/// renders near that row instead of computing a huge/garbage row from
/// the stale `top_row=0` and vanishing off the 24-row screen entirely.
#[test]
fn completion_popup_anchors_to_scrolled_window_not_stale_slot_viewport() {
    use crate::app::App;
    use crate::completion::{
        Completion,
        CompletionItem,
    };
    use ratatui::{
        Terminal,
        backend::TestBackend,
    };

    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("completion_scroll.txt");
    let content: String = (0..100).map(|i| format!("line{i}\n")).collect();
    std::fs::write(&path, &content).unwrap();

    let mut app = App::new(Some(path), false, None, None).unwrap();

    let backend = TestBackend::new(80, 24);
    let mut terminal = Terminal::new(backend).unwrap();
    // First frame settles window rects/viewports/text_width.
    terminal.draw(|f| frame(f, &mut app)).unwrap();

    // Scroll the WINDOW's own editor deep (mirrors real scroll: #151
    // per-window editors own top_row) while leaving the SLOT bridge
    // editor's viewport at its creation value (top_row=0) — exactly the
    // divergence the bug depends on.
    let fw = app.focused_window();
    if let Some(e) = app.window_editors.get_mut(&fw) {
        e.host_mut().viewport_mut().top_row = 50;
    }

    // Anchor the popup near the NEW (scrolled) cursor row: doc row 55,
    // i.e. screen row 5 relative to the real top_row=50. Pre-fix (stale
    // top_row=0), this computes screen row 55 — off the 24-row screen,
    // and the popup's own overflow-clamp math still can't pull a
    // `y=55`-anchored popup back into a 24-row buffer, so it renders
    // nowhere on screen at all.
    app.completion = Some(Completion::new(
        55,
        0,
        vec![CompletionItem::new("uniqueitemlabel")],
    ));

    terminal.draw(|f| frame(f, &mut app)).unwrap();
    let buf = terminal.backend().buffer().clone();

    let mut found_row: Option<u16> = None;
    'scan: for y in 0..24u16 {
        for x in 0..80u16 {
            if let Some(c) = buf.cell((x, y))
                && c.symbol() == "u"
            {
                let mut s = String::new();
                for i in 0..15u16 {
                    if let Some(cc) = buf.cell((x + i, y)) {
                        s.push_str(cc.symbol());
                    }
                }
                if s.starts_with("uniqueitemlabe") {
                    found_row = Some(y);
                    break 'scan;
                }
            }
        }
    }

    let row = found_row.expect(
        "completion item must render somewhere on the 24-row screen — \
             pre-fix it anchored off-screen using the stale slot viewport",
    );
    assert!(
        row <= 10,
        "completion popup must anchor NEAR the scrolled cursor row \
             (doc row 55, window top_row 50 → screen row ~5); got row {row}, \
             too far down to be anchored correctly"
    );
}

// ── Fix 6: smooth-scroll interpolated top never reached the renderer ───

/// `render_window` computed the animated render top (`vp_top`, via
/// `scroll_anim_render_top`) but only ever used it for overlays (signs,
/// matchparen, hop, diff bands) — `viewport_owned.top_row`, the
/// viewport `BufferView` actually paints text from, stayed at the
/// FINAL target the whole time. So the feature was visually inert: the
/// TEXT never moved during a scroll anim, only the (invisible without
/// text moving too) overlay math.
///
/// With an active mid-flight anim from top 0 toward target 100, the
/// rendered text's top row must show the line at the ANIMATED top
/// (strictly between 0 and 100), not `line100` (the target).
#[test]
fn scroll_anim_render_top_reaches_the_text_renderer() {
    use crate::app::{
        App,
        ScrollAnim,
    };
    use ratatui::{
        Terminal,
        backend::TestBackend,
    };
    use std::time::{
        Duration,
        Instant,
    };

    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("scroll_anim.txt");
    let content: String = (0..200).map(|i| format!("line{i}\n")).collect();
    std::fs::write(&path, &content).unwrap();

    let mut app = App::new(Some(path), false, None, None).unwrap();

    let backend = TestBackend::new(80, 24);
    let mut terminal = Terminal::new(backend).unwrap();
    // First frame settles window rects/viewports/text_width.
    terminal.draw(|f| frame(f, &mut app)).unwrap();

    // Force the REAL (target) viewport top to 100, then arm a
    // long-duration (10s) mid-flight anim from 0 toward it, 5s in
    // (p=0.5). The long duration means the few microseconds between
    // reading `expected_top` below and the render call can't shift the
    // eased fraction enough to change the rounded row.
    let fw = app.focused_window();
    if let Some(e) = app.window_editors.get_mut(&fw) {
        e.host_mut().viewport_mut().top_row = 100;
    }
    app.scroll_anim = Some(ScrollAnim {
        win_id: fw,
        start_top: 0,
        target_top: 100,
        started_at: Instant::now() - Duration::from_secs(5),
        duration: Duration::from_secs(10),
    });

    let expected_top = app
        .scroll_anim_render_top(fw)
        .expect("mid-flight anim must return Some");
    assert!(
        expected_top > 0 && expected_top < 100,
        "test setup sanity: expected_top must be strictly between the \
             anim's start (0) and target (100); got {expected_top}"
    );

    terminal.draw(|f| frame(f, &mut app)).unwrap();
    let buf = terminal.backend().buffer().clone();

    let mut rows: Vec<String> = Vec::with_capacity(24);
    for y in 0..24u16 {
        let mut row = String::new();
        for x in 0..80u16 {
            if let Some(c) = buf.cell((x, y)) {
                row.push_str(c.symbol());
            }
        }
        rows.push(row);
    }
    let rendered = rows.join("\n");

    let needle = format!("line{expected_top}");
    assert!(
        rendered.contains(&needle),
        "rendered text must show {needle:?} (the line at the ANIMATED \
             top) somewhere on screen — pre-fix, text always drew from the \
             target top (\"line100\") regardless of the animation. \
             rendered:\n{rendered}"
    );
    assert!(
        !rows[0].trim_start().starts_with("line100"),
        "the top screen row must show the animated line, not the \
             target's — got top row {:?}",
        rows[0]
    );
}

// ── Fixed splits render where the layout crate says (#63 Phase 2) ────────

/// Build a two-window app whose tab holds a single split with `fixed`, draw
/// it, and return the app so callers can inspect the rendered rects.
///
/// Nothing in the editor constructs a fixed split yet (docks join the tree
/// in Phase 3), so the only way to test the geometry is to plant one by
/// hand.
#[cfg(test)]
fn draw_fixed_split_app(
    dir: window::SplitDir,
    fixed: hjkl_layout::Fixed,
) -> (crate::app::App, ratatui::buffer::Buffer) {
    use crate::app::App;
    use crate::app::window::{
        LayoutTree,
        Tab,
    };
    use ratatui::{
        Terminal,
        backend::TestBackend,
    };

    let mut app = App::new(None, false, None, None).unwrap();
    // Skip the splash screen — it short-circuits `frame` before the tree
    // is ever walked.
    app.start_screen = None;

    // Make a second window the normal way (so ids / editors / slots are
    // wired exactly as in a live session), then re-shape the tab's tree
    // into the fixed split under test.
    app.dispatch_ex("split");
    let leaves = app.layout().leaves();
    assert_eq!(leaves.len(), 2, ":split must produce two windows");
    app.tabs[0] = Tab::new(
        LayoutTree::split_fixed(
            dir,
            0.5,
            fixed,
            LayoutTree::Leaf(leaves[0]),
            LayoutTree::Leaf(leaves[1]),
        ),
        leaves[0],
    );

    let backend = TestBackend::new(80, 24);
    let mut terminal = Terminal::new(backend).unwrap();
    // Draw twice: the first frame settles window rects/viewports.
    terminal.draw(|f| frame(f, &mut app)).unwrap();
    terminal.draw(|f| frame(f, &mut app)).unwrap();
    let buf = terminal.backend().buffer().clone();
    (app, buf)
}

/// The renderer must place a `fixed` split exactly where
/// `LayoutTree::window_rects` places it — same function, one source of
/// truth — and record the split's full pre-separator rect in `last_rect`
/// so resizes and border drags keep working.
///
/// Before Phase 2 the renderer ignored `fixed` and used `ratio`, so every
/// one of these cases would have rendered a half-and-half split.
#[test]
fn renderer_places_fixed_splits_where_the_layout_crate_says() {
    use hjkl_layout::Fixed;
    use window::SplitDir;

    for (dir, fixed) in [
        (SplitDir::Vertical, Fixed::First(20)),
        (SplitDir::Vertical, Fixed::Second(20)),
        (SplitDir::Horizontal, Fixed::First(5)),
        (SplitDir::Horizontal, Fixed::Second(5)),
    ] {
        let (app, _buf) = draw_fixed_split_app(dir, fixed);

        // The split's own rect, as recorded during the draw.
        let area = match app.layout() {
            window::LayoutTree::Split { last_rect, .. } => {
                last_rect.expect("the renderer must record the split's rect")
            }
            _ => panic!("expected a split at the root"),
        };
        // The renderer's leaf rects must equal the headless walk's.
        let expected = app.layout().window_rects(area);
        let actual: Vec<_> = expected
            .iter()
            .map(|(id, _)| {
                (
                    *id,
                    app.windows[*id]
                        .as_ref()
                        .and_then(|w| w.last_rect)
                        .expect("every rendered window records its rect"),
                )
            })
            .collect();
        assert_eq!(
            actual, expected,
            "{dir:?}/{fixed:?}: rendered rects must match window_rects"
        );

        // …and the fixed child must actually render the requested number
        // of cells. A ratio-driven renderer would have split `area` in
        // half instead (39 columns for an 80-column frame).
        let extent = |r: window::LayoutRect| match dir.axis() {
            window::Axis::Col => r.w,
            window::Axis::Row => r.h,
        };
        let (rendered, requested) = match fixed {
            Fixed::First(n) => (extent(actual[0].1), n),
            Fixed::Second(n) => (extent(actual[1].1), n),
            _ => unreachable!("no other Fixed variants exist"),
        };
        assert_eq!(
            rendered, requested,
            "{dir:?}/{fixed:?}: the fixed child must render {requested} cells"
        );
        // The sibling takes the rest of the axis, minus the separator.
        let sibling = match fixed {
            Fixed::First(_) => extent(actual[1].1),
            _ => extent(actual[0].1),
        };
        assert_eq!(
            rendered + 1 + sibling,
            extent(area),
            "{dir:?}/{fixed:?}: children + separator must tile the split"
        );
    }
}

/// The separator glyph must be drawn in the cell `split_geometry` reserves
/// for it — the cell `mouse::hit_test_border` lets the user grab. An
/// off-by-one shows up as a divider drawn over a window's text, or a
/// border that can't be dragged.
#[test]
fn fixed_split_separator_is_drawn_in_the_reserved_cell() {
    use hjkl_layout::Fixed;
    use window::SplitDir;

    for (dir, fixed, glyph) in [
        (SplitDir::Vertical, Fixed::First(20), "│"),
        (SplitDir::Vertical, Fixed::Second(20), "│"),
        (SplitDir::Horizontal, Fixed::First(5), "─"),
    ] {
        let (app, buf) = draw_fixed_split_app(dir, fixed);
        let area = match app.layout() {
            window::LayoutTree::Split { last_rect, .. } => last_rect.unwrap(),
            _ => panic!("expected a split at the root"),
        };
        let sep = hjkl_layout::split_geometry(area, dir, 0.5, Some(fixed))
            .separator
            .expect("this geometry has room for a separator");
        assert_eq!(
            buf.cell((sep.x, sep.y)).map(|c| c.symbol()),
            Some(glyph),
            "{dir:?}/{fixed:?}: separator must be drawn at ({}, {})",
            sep.x,
            sep.y
        );
    }
}

/// Draw `app` twice (the first frame settles window rects) on an 80x24
/// backend and return the final buffer.
fn draw_twice(app: &mut crate::app::App) -> ratatui::buffer::Buffer {
    use ratatui::{
        Terminal,
        backend::TestBackend,
    };
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    terminal.draw(|f| frame(f, app)).unwrap();
    terminal.draw(|f| frame(f, app)).unwrap();
    terminal.backend().buffer().clone()
}

/// An app on a file whose first line has a Latin-1 letter and a
/// double-width CJK character, with the explorer open for bordered chrome.
fn glyph_app(dir: &std::path::Path, glyphs: capr::Glyphs) -> crate::app::App {
    use crate::keymap_actions::AppAction;
    std::fs::write(dir.join("t.txt"), "caf\u{e9} \u{65e5}x\nplain\n").unwrap();
    let mut app = crate::app::App::new(Some(dir.join("t.txt")), false, None, None)
        .unwrap()
        .with_glyphs(glyphs);
    app.dispatch_action(AppAction::ToggleExplorer, 1);
    app
}

/// Row `y` of `buf` as one cell symbol per element.
fn row_symbols(buf: &ratatui::buffer::Buffer, y: u16) -> Vec<String> {
    (0..buf.area.width)
        .map(|x| buf.cell((x, y)).unwrap().symbol().to_string())
        .collect()
}

/// In ASCII mode no cell of the frame — chrome (explorer, borders, status
/// line) or buffer text — holds a non-ASCII character, and a wide
/// character keeps its width, so the text after it does not shift.
#[test]
fn ascii_glyphs_leave_only_ascii_cells_and_keep_wide_width() {
    let tmp = tempfile::tempdir().unwrap();
    let _cwd = crate::test_cwd::CwdGuard::enter(tmp.path());
    let uni = draw_twice(&mut glyph_app(tmp.path(), capr::Glyphs::Unicode));
    let asc = draw_twice(&mut glyph_app(tmp.path(), capr::Glyphs::Ascii));

    // Guard the guard: the unicode frame really has non-ASCII cells (the
    // buffer text at least), so the ASCII assertion below has work to do.
    assert!(
        uni.content.iter().any(|c| !c.symbol().is_ascii()),
        "unicode frame should hold non-ASCII cells"
    );
    for (i, cell) in asc.content.iter().enumerate() {
        assert!(
            cell.symbol().is_ascii(),
            "cell {i} holds {:?} in an ASCII frame",
            cell.symbol()
        );
    }

    // The buffer line `café 日x`: find its row in the unicode frame, then
    // the same row in the ASCII frame must hold `?` for é and `??` for 日,
    // with `x` in the very column it had.
    let (y, uni_row) = (0..24u16)
        .map(|y| (y, row_symbols(&uni, y)))
        .find(|(_, r)| r.iter().any(|s| s == "\u{65e5}"))
        .expect("the buffer line must be drawn");
    let wide_x = uni_row.iter().position(|s| s == "\u{65e5}").unwrap();
    let x_col = wide_x + uni_row[wide_x..].iter().position(|s| s == "x").unwrap();
    assert_eq!(x_col, wide_x + 2, "wide char covers two cells");
    let asc_row = row_symbols(&asc, y);
    assert_eq!(&asc_row[wide_x..wide_x + 3], ["?", "?", "x"]);
    assert_eq!(asc_row[wide_x - 2], "?", "e-acute becomes `?`");
}

/// Unicode glyphs leave the frame exactly as it was drawn: the pass is
/// not applied, and the explorer's own Unicode survives.
#[test]
fn unicode_glyphs_leave_the_frame_untouched() {
    let tmp = tempfile::tempdir().unwrap();
    let _cwd = crate::test_cwd::CwdGuard::enter(tmp.path());
    let mut app = glyph_app(tmp.path(), capr::Glyphs::Unicode);
    let buf = draw_twice(&mut app);
    let text: String = buf.content.iter().map(|c| c.symbol()).collect();
    assert!(text.contains("caf\u{e9} \u{65e5}"), "{text:?}");

    // The same frame drawn by the unwrapped drawing code is identical.
    use ratatui::{
        Terminal,
        backend::TestBackend,
    };
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    terminal.draw(|f| draw(f, &mut app)).unwrap();
    assert_eq!(terminal.backend().buffer().content, buf.content);
}

/// The splash screen returns early from the drawing code; the ASCII pass
/// still covers it.
#[test]
fn ascii_glyphs_cover_the_splash_screen() {
    let tmp = tempfile::tempdir().unwrap();
    let _cwd = crate::test_cwd::CwdGuard::enter(tmp.path());
    let mut app = crate::app::App::new(None, false, None, None)
        .unwrap()
        .with_glyphs(capr::Glyphs::Ascii);
    app.start_screen = Some(crate::start_screen::new_with_theme(&app.theme));
    let buf = draw_twice(&mut app);
    assert!(buf.content.iter().all(|c| c.symbol().is_ascii()));
}

#[test]
fn a_finished_frame_holds_no_control_character() {
    let mut buf = ratatui::buffer::Buffer::empty(ratatui::layout::Rect::new(0, 0, 4, 1));
    buf[(0, 0)].set_symbol("\u{1b}");
    buf[(1, 0)].set_symbol("\t");
    buf[(2, 0)].set_symbol("a\u{7}");
    buf[(3, 0)].set_symbol("z");
    finish_frame(&mut buf, capr::Glyphs::Unicode);
    let symbols: Vec<&str> = buf.content.iter().map(|cell| cell.symbol()).collect();
    assert_eq!(symbols, ["\u{241b}", " ", "\u{2407}", "z"]);
}
