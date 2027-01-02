//! Tests of the command line.

use super::*;
use std::path::Path;

#[test]
fn version_flag_returns_pkg_version() {
    let cmd = Cli::command();
    let version = cmd.render_version();
    assert!(
        version.contains(env!("CARGO_PKG_VERSION")),
        "render_version output {version:?} missing CARGO_PKG_VERSION"
    );
}

#[test]
fn long_help_contains_ascii_art() {
    let mut cmd = Cli::command();
    let help = cmd.render_long_help().to_string();
    assert!(
        help.contains(include_str!("../art.txt")),
        "long_help missing embedded art.txt block; got:\n{help}"
    );
}

#[test]
fn long_help_contains_pkg_version() {
    let mut cmd = Cli::command();
    let help = cmd.render_long_help().to_string();
    assert!(
        help.contains(env!("CARGO_PKG_VERSION")),
        "long_help missing CARGO_PKG_VERSION; got:\n{help}"
    );
}

#[test]
fn long_help_advertises_config_flag() {
    let mut cmd = Cli::command();
    let help = cmd.render_long_help().to_string();
    assert!(
        help.contains("--config"),
        "long_help should advertise --config; got:\n{help}"
    );
}

#[test]
fn split_vim_tokens_separates_plus_args() {
    let raw: Vec<String> = ["hjkl", "src/main.rs", "+42", "+/foo", "+picker", "-R"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let (clap_argv, vim) = split_vim_tokens(raw);
    assert_eq!(clap_argv, vec!["hjkl", "src/main.rs", "-R"]);
    assert_eq!(vim, vec!["+42", "+/foo", "+picker"]);
}

/// `+debug` is an unrecognised `+cmd` token → queued as the `:debug` ex
/// command, run at startup (enables debug mode).
#[test]
fn apply_vim_tokens_plus_debug_queues_ex_command() {
    let mut args = blank_args();
    let warnings = apply_vim_tokens(&mut args, &["+debug".into()]);
    assert_eq!(args.commands, vec!["debug".to_string()]);
    assert!(warnings.is_empty());
}

#[test]
fn apply_vim_tokens_sets_line_pattern_picker() {
    let mut args = blank_args();
    let warnings = apply_vim_tokens(
        &mut args,
        &["+42".into(), "+/needle".into(), "+picker".into()],
    );
    assert_eq!(args.line, Some(42));
    assert_eq!(args.pattern.as_deref(), Some("needle"));
    assert!(args.picker);
    assert!(warnings.is_empty());
}

/// A bare `+` (length 1) is not a vim token — it survives into the
/// clap stream as a positional, equivalent to opening a file literally
/// named `+`. Vim has the same behavior.
#[test]
fn split_vim_tokens_passes_bare_plus_to_clap() {
    let raw: Vec<String> = ["hjkl", "+", "file.txt"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let (clap_argv, vim) = split_vim_tokens(raw);
    assert_eq!(clap_argv, vec!["hjkl", "+", "file.txt"]);
    assert!(vim.is_empty());
}

/// `--` ends vim-token processing. Anything after — including
/// `+`-prefixed tokens — is passed to clap verbatim. This lets users
/// open a file literally named `+42` via `hjkl -- +42`.
#[test]
fn split_vim_tokens_honors_dashdash_separator() {
    let raw: Vec<String> = ["hjkl", "+10", "--", "+42", "+/notapattern"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let (clap_argv, vim) = split_vim_tokens(raw);
    assert_eq!(clap_argv, vec!["hjkl", "--", "+42", "+/notapattern"]);
    assert_eq!(vim, vec!["+10"]);
}

/// Repeated `+N` / `+/PAT` overwrite — last write wins. Matches vim's
/// behavior when both `+10` and `+20` are given.
#[test]
fn apply_vim_tokens_last_write_wins() {
    let mut args = blank_args();
    let _ = apply_vim_tokens(
        &mut args,
        &[
            "+10".into(),
            "+20".into(),
            "+/first".into(),
            "+/second".into(),
        ],
    );
    assert_eq!(args.line, Some(20));
    assert_eq!(args.pattern.as_deref(), Some("second"));
}

/// Unknown `+cmd` tokens are pushed onto `args.commands` for the TUI /
/// headless dispatcher to run as ex commands (vim/nvim parity). The
/// leading `:` is stripped, so `+:vsp` and `+vsp` produce the same
/// command. Errors surface at the ex layer rather than as warnings.
#[test]
fn apply_vim_tokens_unknown_token_pushes_ex_command() {
    let mut args = blank_args();
    args.line = Some(7); // pre-existing state must survive
    let warnings = apply_vim_tokens(
        &mut args,
        &["+vsp".into(), "+:wq".into(), "+set nomouse".into()],
    );
    assert!(
        warnings.is_empty(),
        "no warnings expected, got: {warnings:?}"
    );
    assert_eq!(
        args.commands,
        vec![
            "vsp".to_string(),
            "wq".to_string(),
            "set nomouse".to_string()
        ],
        "unknown +cmd tokens should land on args.commands with leading `:` stripped"
    );
    // Pre-existing state untouched.
    assert_eq!(args.line, Some(7));
    assert_eq!(args.pattern, None);
    assert!(!args.picker);
}

/// `+/` with empty pattern currently sets `pattern = Some("")`. This
/// is a documented quirk of the current implementation — a downstream
/// search-engine layer will treat the empty pattern as a no-op. If the
/// behavior changes, this test pins the new contract.
#[test]
fn apply_vim_tokens_empty_pattern_is_some_empty_string() {
    let mut args = blank_args();
    let _ = apply_vim_tokens(&mut args, &["+/".into()]);
    assert_eq!(args.pattern.as_deref(), Some(""));
}

/// End-to-end `parse_argv`: clap-handled flags + vim tokens work
/// together; unknown +cmd tokens land on args.commands for the TUI /
/// headless dispatcher.
#[test]
fn parse_argv_round_trip_mixed_args() {
    let raw: Vec<String> = ["hjkl", "-R", "+42", "src/main.rs", "+/foo", "+vsp"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let (args, warnings) = parse_argv(raw).expect("parse_argv");
    assert!(args.readonly);
    assert_eq!(args.line, Some(42));
    assert_eq!(args.pattern.as_deref(), Some("foo"));
    assert_eq!(args.files, vec![PathBuf::from("src/main.rs")]);
    assert!(!args.picker);
    assert!(
        warnings.is_empty(),
        "no warnings expected, got: {warnings:?}"
    );
    assert_eq!(args.commands, vec!["vsp".to_string()]);
}

/// `--clean` parses into `args.clean` and defaults to `false` when
/// absent. The main config path keys off this flag to skip the user
/// file and disable disk write-back.
#[test]
fn parse_argv_clean_flag() {
    let raw: Vec<String> = ["hjkl", "--clean", "src/main.rs"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let (args, _) = parse_argv(raw).expect("parse_argv");
    assert!(args.clean, "--clean must set args.clean");
    assert_eq!(args.files, vec![PathBuf::from("src/main.rs")]);

    let raw: Vec<String> = ["hjkl", "src/main.rs"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let (args, _) = parse_argv(raw).expect("parse_argv");
    assert!(!args.clean, "clean defaults to false without the flag");
}

/// `-u <PATH>` is a clap alias for `--config <PATH>`; `-u NONE` / `-u NORC`
/// (nvim's "skip init" sentinels) collapse onto `--clean` instead, since
/// hjkl has no plugin system and a single config file. Case-sensitive,
/// matching nvim.
#[test]
fn parse_argv_dash_u_config_alias_and_sentinels() {
    let raw: Vec<String> = ["hjkl", "-u", "/some/path.toml", "f.txt"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let (args, _) = parse_argv(raw).expect("parse_argv");
    assert_eq!(args.config, Some(PathBuf::from("/some/path.toml")));
    assert!(!args.clean);

    let raw: Vec<String> = ["hjkl", "-u", "NONE", "f.txt"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let (args, _) = parse_argv(raw).expect("parse_argv");
    assert!(args.clean);
    assert_eq!(args.config, None);

    let raw: Vec<String> = ["hjkl", "-u", "NORC"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let (args, _) = parse_argv(raw).expect("parse_argv");
    assert!(args.clean);
    assert_eq!(args.config, None);
}

/// `-q [ERRORFILE]` (nvim "quickfix mode" alias): absent → `None`; bare
/// `-q` (nothing else follows to be consumed as its value) defaults to
/// `"errors.err"` (clap's `default_missing_value`); `-q errs.txt`
/// captures the explicit path — and does NOT swallow a subsequent FILE
/// positional.
#[test]
fn parse_argv_dash_q_quickfix_flag() {
    let raw: Vec<String> = ["hjkl", "-q", "errs.txt", "f.txt"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let (args, _) = parse_argv(raw).expect("parse_argv");
    assert_eq!(args.quickfix.as_deref(), Some(Path::new("errs.txt")));
    assert_eq!(args.files, vec![PathBuf::from("f.txt")]);

    // Bare `-q` with nothing after it to consume as a value.
    let raw: Vec<String> = ["hjkl", "-q"].iter().map(|s| s.to_string()).collect();
    let (args, _) = parse_argv(raw).expect("parse_argv");
    assert_eq!(args.quickfix.as_deref(), Some(Path::new("errors.err")));

    let raw: Vec<String> = ["hjkl", "f.txt"].iter().map(|s| s.to_string()).collect();
    let (args, _) = parse_argv(raw).expect("parse_argv");
    assert_eq!(args.quickfix, None);
}

/// `-o` / `-O` / `-p` parse into `args.file_layout`; absent defaults to
/// `Buffers` (today's bufferline behavior).
#[test]
fn parse_argv_file_layout_flags() {
    let raw: Vec<String> = ["hjkl", "-o", "a.txt", "b.txt"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let (args, _) = parse_argv(raw).expect("parse_argv");
    assert_eq!(args.file_layout, FileLayout::HSplit);

    let raw: Vec<String> = ["hjkl", "-O", "a.txt", "b.txt"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let (args, _) = parse_argv(raw).expect("parse_argv");
    assert_eq!(args.file_layout, FileLayout::VSplit);

    let raw: Vec<String> = ["hjkl", "-p", "a.txt", "b.txt"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let (args, _) = parse_argv(raw).expect("parse_argv");
    assert_eq!(args.file_layout, FileLayout::Tabs);

    let raw: Vec<String> = ["hjkl", "a.txt", "b.txt"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let (args, _) = parse_argv(raw).expect("parse_argv");
    assert_eq!(args.file_layout, FileLayout::Buffers);
}

/// `-o` / `-O` / `-p` are mutually exclusive — nvim treats these as
/// distinct layout choices, not composable flags. Use `Cli::try_parse_from`
/// directly (not `parse_argv`) since a parse error there calls
/// `std::process::exit`.
#[test]
fn cli_file_layout_flags_are_mutually_exclusive() {
    assert!(Cli::try_parse_from(["hjkl", "-o", "-O", "f.txt"]).is_err());
    assert!(Cli::try_parse_from(["hjkl", "-o", "-p", "f.txt"]).is_err());
    assert!(Cli::try_parse_from(["hjkl", "-O", "-p", "f.txt"]).is_err());
}

/// `hjkl -` (vim/nvim convention): a bare `-` FILE arg means "read the
/// buffer from stdin". `is_stdin_arg` recognises only that exact literal.
#[test]
fn is_stdin_arg_recognises_bare_dash_only() {
    assert!(is_stdin_arg(std::path::Path::new("-")));
    assert!(!is_stdin_arg(std::path::Path::new("foo")));
    assert!(!is_stdin_arg(std::path::Path::new("-R")));
    assert!(!is_stdin_arg(std::path::Path::new("")));
}

#[test]
fn completions_and_man_refuse_other_arguments() {
    for args in [
        &["hjkl", "--completions", "bash", "--man"][..],
        &["hjkl", "--completions", "bash", "f.txt"],
        &["hjkl", "--completions", "zsh", "-R"],
        &["hjkl", "--man", "-c", "wq"],
        &["hjkl", "--man", "--headless"],
    ] {
        let err = Cli::try_parse_from(args).unwrap_err();
        assert_eq!(
            err.kind(),
            clap::error::ErrorKind::ArgumentConflict,
            "{args:?}"
        );
    }
}

#[test]
fn man_page_leaves_out_the_ascii_banner() {
    assert!(
        include_str!("../art.txt").contains('\u{2588}'),
        "art.txt no longer draws with the full block"
    );
    let mut page = Vec::new();
    write_man(&mut page).expect("render the man page");
    let page = String::from_utf8(page).expect("utf-8 page");
    assert!(!page.contains('\u{2588}'), "{page}");
    // roff writes a hyphen as `\-`.
    let description = env!("CARGO_PKG_DESCRIPTION").replace('-', r"\-");
    assert!(page.contains(&description), "{page}");
}

fn blank_args() -> Args {
    Args {
        files: vec![],
        line: None,
        pattern: None,
        readonly: false,
        picker: false,
        config: None,
        clean: false,
        headless: false,
        embed: false,
        nvim_api: false,
        commands: vec![],
        quickfix: None,
        file_layout: FileLayout::Buffers,
        no_swap: false,
        recover: None,
        script_in: None,
        allow_shell: false,
        glyph_mode: None,
        completions: None,
        man: false,
    }
}

/// `-n` (no swap file): absent → `false`; present → `true`. Mirrors
/// `vim -n` / `nvim -n`.
#[test]
fn parse_argv_dash_n_no_swap_flag() {
    let raw: Vec<String> = ["hjkl", "f.txt"].iter().map(|s| s.to_string()).collect();
    let (args, _) = parse_argv(raw).expect("parse_argv");
    assert!(!args.no_swap);

    let raw: Vec<String> = ["hjkl", "-n", "f.txt"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let (args, _) = parse_argv(raw).expect("parse_argv");
    assert!(args.no_swap);
    assert_eq!(args.files, vec![PathBuf::from("f.txt")]);
}

/// `--glyph-mode`: absent → `None`; a valid mode parses; anything else is
/// a clap error.
#[test]
fn parse_argv_glyph_mode_flag() {
    let parse = |extra: &[&str]| {
        let raw: Vec<String> = ["hjkl"]
            .iter()
            .chain(extra)
            .chain(&["f.txt"])
            .map(|s| s.to_string())
            .collect();
        parse_argv(raw)
    };
    assert_eq!(parse(&[]).unwrap().0.glyph_mode, None);
    assert_eq!(
        parse(&["--glyph-mode", "ascii"]).unwrap().0.glyph_mode,
        Some(capr::GlyphMode::Ascii)
    );
    // `parse_argv` exits the process on a clap error, so the rejection is
    // checked on `Cli` directly (as the `-o`/`-O` conflict test does).
    assert!(Cli::try_parse_from(["hjkl", "--glyph-mode", "fancy", "f.txt"]).is_err());
}

/// `-r [FILE]` (vim `-r`): absent → `None`; bare `-r` (list-swaps mode)
/// → `Some("")`; `-r foo.txt` → `Some("foo.txt")`.
#[test]
fn parse_argv_dash_r_recover_flag() {
    let raw: Vec<String> = ["hjkl", "f.txt"].iter().map(|s| s.to_string()).collect();
    let (args, _) = parse_argv(raw).expect("parse_argv");
    assert_eq!(args.recover, None);

    let raw: Vec<String> = ["hjkl", "-r"].iter().map(|s| s.to_string()).collect();
    let (args, _) = parse_argv(raw).expect("parse_argv");
    assert_eq!(args.recover.as_deref(), Some(""));

    let raw: Vec<String> = ["hjkl", "-r", "foo.txt"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let (args, _) = parse_argv(raw).expect("parse_argv");
    assert_eq!(args.recover.as_deref(), Some("foo.txt"));
}

/// `-r <FILE>` (non-empty value): `parse_argv` folds `FILE` into
/// `args.files` so it becomes the active buffer that `App::new` opens —
/// the existing on-open recovery prompt then does the actual recovery
/// (covered end-to-end by `tests/pty_harness/recovery.rs`). If the user
/// also passed other FILEs, the recover target is prepended so it's
/// slot 0, not appended after them.
#[test]
fn parse_argv_dash_r_recover_file_becomes_active_buffer() {
    let raw: Vec<String> = ["hjkl", "-r", "crashed.txt"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let (args, _) = parse_argv(raw).expect("parse_argv");
    assert_eq!(args.files, vec![PathBuf::from("crashed.txt")]);

    // Also passed other FILEs on the command line — the recover target
    // must still end up first (the active buffer).
    let raw: Vec<String> = ["hjkl", "-r", "crashed.txt", "other.txt"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let (args, _) = parse_argv(raw).expect("parse_argv");
    assert_eq!(
        args.files,
        vec![PathBuf::from("crashed.txt"), PathBuf::from("other.txt")]
    );

    // Bare `-r` (list mode, empty value) must NOT touch `args.files`.
    let raw: Vec<String> = ["hjkl", "-r", "-R"].iter().map(|s| s.to_string()).collect();
    let (args, _) = parse_argv(raw).expect("parse_argv");
    assert_eq!(args.recover.as_deref(), Some(""));
    assert!(args.files.is_empty());
}

/// `-s <SCRIPTIN>` parses into `args.script_in`; absent → `None`.
#[test]
fn parse_argv_dash_s_scriptin_flag() {
    let raw: Vec<String> = ["hjkl", "-s", "foo.txt", "file.rs"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let (args, _) = parse_argv(raw).expect("parse_argv");
    assert_eq!(args.script_in, Some(PathBuf::from("foo.txt")));
    assert_eq!(args.files, vec![PathBuf::from("file.rs")]);

    let raw: Vec<String> = ["hjkl", "file.rs"].iter().map(|s| s.to_string()).collect();
    let (args, _) = parse_argv(raw).expect("parse_argv");
    assert_eq!(args.script_in, None);
}
