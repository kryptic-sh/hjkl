//! App-level trailing-newline and `'endofline'` / `'fixendofline'` tests.

use super::super::*;

// ── trailing-newline (EOL) model: vim-consistent ─────────────────────────────
//
// vim's line model excludes the file-final newline: a file `a\nb\nc\n` is 3
// lines, not 4. hjkl strips one trailing `\n` on load and re-adds it on save
// (matching vim's `fixendofline`), so the buffer never shows a phantom empty
// last line. Formatter output (prettier appends `\n`) is normalised the same
// way at the install site.

#[test]
fn trailing_newline_file_loads_without_phantom_line() {
    use hjkl_engine::Query;
    let td = tempfile::tempdir().unwrap();
    let path = td.path().join("eol.txt");
    std::fs::write(&path, "a\nb\nc\n").unwrap();
    let app = App::new(Some(path), false, None, None).unwrap();
    assert_eq!(
        app.active_editor().buffer().line_count(),
        3,
        "a file ending in `\\n` must load as 3 lines, not 4 (no phantom empty line)"
    );
}

#[test]
fn save_round_trips_trailing_newline_exactly_once() {
    let td = tempfile::tempdir().unwrap();
    let path = td.path().join("eol_rt.txt");
    std::fs::write(&path, "a\nb\nc\n").unwrap();
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();
    app.dispatch_ex("w");
    let on_disk = std::fs::read_to_string(&path).unwrap();
    assert_eq!(
        on_disk, "a\nb\nc\n",
        "save must preserve exactly one trailing newline, not drop or double it"
    );
}

#[test]
fn save_adds_trailing_newline_when_missing() {
    use hjkl_engine::Query;
    let td = tempfile::tempdir().unwrap();
    let path = td.path().join("noeol.txt");
    std::fs::write(&path, "a\nb\nc").unwrap(); // no trailing newline
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();
    // Still 3 lines (load strips nothing here — there's no trailing newline).
    assert_eq!(app.active_editor().buffer().line_count(), 3);
    app.dispatch_ex("w");
    let on_disk = std::fs::read_to_string(&path).unwrap();
    assert_eq!(
        on_disk, "a\nb\nc\n",
        "save must add a trailing newline when missing (vim `fixendofline`)"
    );
}

// ── vim `'endofline'` / `'fixendofline'` parity, byte-for-byte ───────────────
//
// Ground truth measured against nvim 0.12 — `nvim --clean --headless -c wq
// FILE`, then the same with `-c 'set nofixeol'`. These drive the REAL `:w`
// path (`save_slot` → `save::save_file_durable`); the rule itself is unit
// tested in `save::eol_state_tests`, and `apps/hjkl/tests/headless.rs` runs
// the identical rows through the `--headless` binary.
//
// The interesting row is `"\n"`: hjkl's line model strips the file-final
// newline, so a 1-byte `"\n"` file and a 0-byte file both join back to an
// empty body. Deriving the trailing newline from the body alone (as `:w` used
// to) truncated the former to 0 bytes.

/// Load `input` from a temp file, run `setup` (e.g. `:set nofixeol`), `:w`,
/// and return the exact bytes on disk. The tempdir is dropped at the end —
/// nothing outlives the assertion.
fn eol_write_round_trip(input: &str, setup: &[&str]) -> Vec<u8> {
    let td = tempfile::tempdir().unwrap();
    let path = td.path().join("eol_case.txt");
    std::fs::write(&path, input).unwrap();
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();
    for cmd in setup {
        app.dispatch_ex(cmd);
    }
    // `:w` writes a clean buffer too, so these are the bytes of this save.
    app.dispatch_ex("w");
    std::fs::read(&path).unwrap()
}

#[test]
fn write_matches_nvim_with_fixendofline_on() {
    // (loaded bytes, bytes nvim writes back with the default `fixeol`)
    for (input, want) in [
        ("", ""),
        ("\n", "\n"),
        ("abc", "abc\n"),
        ("abc\n", "abc\n"),
        ("a\n\n", "a\n\n"),
    ] {
        let got = eol_write_round_trip(input, &[]);
        assert_eq!(
            got,
            want.as_bytes(),
            "fixeol: {input:?} ({} bytes in) must save as {want:?} ({} bytes), got {:?}",
            input.len(),
            want.len(),
            String::from_utf8_lossy(&got)
        );
    }
}

#[test]
fn write_matches_nvim_with_nofixendofline() {
    // (loaded bytes, bytes nvim writes back under `:set nofixeol`)
    for (input, want) in [
        ("", ""),
        ("\n", "\n"),
        ("abc", "abc"),
        ("abc\n", "abc\n"),
        ("a\n\n", "a\n\n"),
    ] {
        let got = eol_write_round_trip(input, &["set nofixeol"]);
        assert_eq!(
            got,
            want.as_bytes(),
            "nofixeol: {input:?} ({} bytes in) must save as {want:?} ({} bytes), got {:?}",
            input.len(),
            want.len(),
            String::from_utf8_lossy(&got)
        );
    }
}

/// The regression this feature exists for: `:w` on a file holding exactly one
/// newline used to write 0 bytes, silently truncating it.
#[test]
fn lone_newline_file_is_not_truncated_by_save() {
    let got = eol_write_round_trip("\n", &[]);
    assert_eq!(got, b"\n", "a 1-byte `\\n` file must stay 1 byte");
}

/// …and `:w <other>` writes the same bytes as an in-place `:w` (nvim does).
#[test]
fn lone_newline_file_writes_one_byte_to_a_new_path_too() {
    let td = tempfile::tempdir().unwrap();
    let src = td.path().join("src.txt");
    let dst = td.path().join("dst.txt");
    std::fs::write(&src, "\n").unwrap();
    let mut app = App::new(Some(src), false, None, None).unwrap();
    app.dispatch_ex(&format!("w {}", dst.display()));
    assert_eq!(std::fs::read(&dst).unwrap(), b"\n");
}

/// `'endofline'` is derived from the file at load, matching what nvim
/// reports for `&eol` — and `:set eol?` reports it.
#[test]
fn set_eol_query_reports_the_loaded_endofline_state() {
    for (input, want) in [
        ("", "endofline=on"),
        ("\n", "endofline=on"),
        ("abc", "endofline=off"),
        ("abc\n", "endofline=on"),
        ("a\n\n", "endofline=on"),
    ] {
        let td = tempfile::tempdir().unwrap();
        let path = td.path().join("q.txt");
        std::fs::write(&path, input).unwrap();
        let mut app = App::new(Some(path), false, None, None).unwrap();
        app.dispatch_ex("set eol?");
        assert_eq!(
            app.bus.last_body_or_empty(),
            want,
            "`:set eol?` after loading {input:?}"
        );
        // The long spelling answers identically.
        app.dispatch_ex("set endofline?");
        assert_eq!(app.bus.last_body_or_empty(), want);
    }
}

/// `:set noeol` / `:set eol` override the derived state, and `:set eol!`
/// toggles — all three change what `:w` writes (verified against nvim).
#[test]
fn set_eol_overrides_change_the_written_bytes() {
    // `abc\n` + `:set noeol nofixeol` → nvim writes 3 bytes.
    assert_eq!(
        eol_write_round_trip("abc\n", &["set noeol nofixeol"]),
        b"abc"
    );
    // `abc` + `:set nofixeol eol` → nvim writes 4 bytes.
    assert_eq!(eol_write_round_trip("abc", &["set nofixeol eol"]), b"abc\n");
    // `\n` + `:set noeol nofixeol` → nvim writes 0 bytes (the single empty
    // line contributes nothing and no EOL is appended).
    assert_eq!(
        eol_write_round_trip("\n", &["set noeol nofixeol"]),
        b"" as &[u8]
    );
    // `:set eol!` toggles back on.
    assert_eq!(
        eol_write_round_trip("abc", &["set nofixeol", "set eol!"]),
        b"abc\n"
    );
}

/// A `:set` line mixing host-owned `eol` tokens with engine options must
/// apply BOTH — the residual tokens have to reach hjkl-ex.
#[test]
fn set_line_mixing_eol_and_engine_options_applies_both() {
    let td = tempfile::tempdir().unwrap();
    let path = td.path().join("mixed.txt");
    std::fs::write(&path, "abc\n").unwrap();
    let mut app = App::new(Some(path), false, None, None).unwrap();
    app.dispatch_ex("set noeol number nofixeol");
    assert!(!app.active().eol.endofline, "`noeol` must apply");
    assert!(
        app.active_editor().settings().number,
        "`number` must still reach the engine"
    );
    assert!(
        !app.active_editor().settings().fixendofline,
        "`nofixeol` must still reach the engine"
    );
}

/// `'endofline'` is buffer-local (vim semantics): setting it on one buffer
/// must not touch another.
#[test]
fn endofline_is_per_buffer_not_global() {
    let td = tempfile::tempdir().unwrap();
    let a = td.path().join("a.txt");
    let b = td.path().join("b.txt");
    std::fs::write(&a, "aaa\n").unwrap();
    std::fs::write(&b, "bbb\n").unwrap();
    let mut app = App::new(Some(a), false, None, None).unwrap();
    app.dispatch_ex(&format!("e {}", b.display()));
    app.dispatch_ex("set noeol");
    assert!(!app.active().eol.endofline, "`noeol` applies to b.txt");
    app.dispatch_ex("bprevious");
    assert!(
        app.active().eol.endofline,
        "a.txt must keep its own 'endofline' — the option is buffer-local"
    );
}

/// `:e` re-derives `'endofline'` from the bytes on disk (vim resets it on
/// reload), so a rewritten file doesn't keep a stale flag.
#[test]
fn reload_re_derives_endofline() {
    let td = tempfile::tempdir().unwrap();
    let path = td.path().join("reload.txt");
    std::fs::write(&path, "abc").unwrap(); // no trailing newline
    let mut app = App::new(Some(path.clone()), false, None, None).unwrap();
    assert!(!app.active().eol.endofline);
    std::fs::write(&path, "abc\n").unwrap();
    app.dispatch_ex("e!");
    assert!(
        app.active().eol.endofline,
        ":e must re-derive 'endofline' from the reloaded bytes"
    );
}

/// `:bd` on the only buffer leaves a scratch one, which has no file whose end
/// of line it could keep.
#[test]
fn a_scratch_buffer_is_not_saved_by_the_end_of_line_of_the_file_it_replaced() {
    for (loaded, typed, want) in [("abc", "x", "x\n"), ("abc\n", "", "")] {
        let td = tempfile::tempdir().unwrap();
        let path = td.path().join("replaced.txt");
        std::fs::write(&path, loaded).unwrap();
        let out = td.path().join("scratch.txt");
        let mut app = App::new(Some(path), false, None, None).unwrap();

        app.dispatch_ex("bd");
        app.dispatch_ex("set nofixeol");
        BufferEdit::replace_all(app.active_editor_mut().buffer_mut(), typed);
        app.settle();
        app.dispatch_ex(&format!("w {}", out.display()));

        assert_eq!(
            std::fs::read_to_string(&out).unwrap(),
            want,
            "{typed:?} typed after closing {loaded:?}"
        );
    }
}
