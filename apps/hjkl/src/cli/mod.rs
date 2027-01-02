//! What `hjkl` accepts on its command line.

use anyhow::Result;
use clap::{
    CommandFactory,
    Parser,
};
use clap_complete::Shell;
use std::io;
use std::path::PathBuf;

/// ASCII-art banner. Regenerate with:
///
/// ```sh
/// figlet -f "ANSI Regular" hjkl > apps/hjkl/src/art.txt
/// ```
const LONG_ABOUT: &str = concat!(
    "\n",
    include_str!("../art.txt"),
    "\n",
    env!("CARGO_PKG_DESCRIPTION"),
    " · v",
    env!("CARGO_PKG_VERSION"),
);

/// Pre-flight CLI surface. clap handles `--help` / `--version` / `-R`
/// natively; vim-style `+N`, `+/pattern`, `+picker` are
/// pre-processed out of `argv` before clap sees it (see [`split_vim_tokens`]).
#[derive(Parser, Debug)]
#[command(
    name = "hjkl",
    version,
    about,
    long_about = LONG_ABOUT,
    after_help = "Vim-style tokens (interspersed with FILEs):\n  +N           jump to 1-based line N on open\n  +/PATTERN    search for PATTERN on open\n  +picker      open the file picker\n  +CMD         run any other text as an ex command (e.g. +vsp, +'vsp other.rs', +set\\ nomouse)",
)]
struct Cli {
    /// Open files read-only.
    #[arg(short = 'R', long)]
    readonly: bool,

    /// Override the user config path (default: $XDG_CONFIG_HOME/hjkl/config.toml).
    /// Bundled defaults are still applied; the file is layered on top.
    /// `-u <PATH>` is an nvim-compatible alias for this flag; `-u NONE` and
    /// `-u NORC` (case-sensitive, matching nvim) behave like `--clean`.
    #[arg(short = 'u', long, value_name = "PATH")]
    config: Option<PathBuf>,

    /// Start from the bundled defaults only: ignore the user config file at
    /// the default location (and any `--config` path), and do not persist
    /// runtime changes (e.g. dock resizes) back to disk. Mirrors
    /// `nvim --clean`.
    #[arg(long)]
    clean: bool,

    /// Run without a terminal: load FILEs, dispatch any +cmd / -c CMD ex
    /// commands in order, write back to disk if a command asks (e.g. +':wq'),
    /// then exit. No ratatui, no terminal. Useful for scripted edits in CI.
    #[arg(long)]
    headless: bool,

    /// Run without a terminal: speak JSON-RPC 2.0 over stdin/stdout.
    /// Requests: one JSON object per line. Responses: one JSON object per line.
    /// See `docs/embed-rpc.md` for what a client may do. Implies --headless;
    /// if both are passed it is a no-op. Note: +cmd / -c CMD flags are ignored
    /// in embed mode — commands come over RPC instead.
    #[arg(long)]
    embed: bool,

    /// Run without a terminal: speak msgpack-rpc over stdin/stdout using
    /// nvim-compatible method names. The wire protocol matches the neovim
    /// msgpack-rpc spec so existing nvim-rs clients can drive hjkl unchanged.
    /// See `docs/embed-rpc.md` for its conventions.
    /// Implies headless; +cmd / -c CMD are ignored.
    #[arg(long = "nvim-api")]
    nvim_api: bool,

    /// Ex command to run after loading FILEs (without leading ':'). Repeatable.
    /// All -c commands run first, then all +cmd tokens in argv order. Works
    /// in both TUI and headless mode (e.g. `hjkl -c 'vsp other.rs' main.rs`).
    #[arg(short = 'c', long = "command", value_name = "CMD", action = clap::ArgAction::Append)]
    commands: Vec<String>,

    /// Quickfix mode: read <ERRORFILE> (default: errors.err) through
    /// 'errorformat', populate the quickfix list, and jump to the first
    /// error. Mirrors `nvim -q`.
    #[arg(short = 'q', value_name = "ERRORFILE", num_args = 0..=1, default_missing_value = "errors.err")]
    quickfix: Option<PathBuf>,

    /// Open each file in a horizontal split (nvim `-o`).
    #[arg(short = 'o', conflicts_with_all = ["open_vsplit", "open_tabs"])]
    open_hsplit: bool,

    /// Open each file in a vertical split (nvim `-O`).
    #[arg(short = 'O', conflicts_with_all = ["open_hsplit", "open_tabs"])]
    open_vsplit: bool,

    /// Open each file in a tab page (nvim `-p`).
    #[arg(short = 'p', conflicts_with_all = ["open_hsplit", "open_vsplit"])]
    open_tabs: bool,

    /// No swap file: edits live only in memory for this session, with no
    /// crash-recovery file written or updated. Mirrors `vim -n` / `nvim -n`.
    #[arg(short = 'n')]
    no_swap: bool,

    /// Recovery mode. Bare `-r` lists swap files and exits; `-r <FILE>`
    /// opens <FILE> and recovers it from its swap (via the on-open
    /// recovery prompt). Mirrors `vim -r`.
    #[arg(short = 'r', value_name = "FILE", num_args = 0..=1, default_missing_value = "")]
    recover: Option<String>,

    /// Replay keystrokes from <SCRIPTIN> at startup, as if typed (Normal-mode
    /// keys, inserts, and `:` ex commands all run). Mirrors `vim -s`.
    #[arg(short = 's', value_name = "SCRIPTIN")]
    script_in: Option<PathBuf>,

    /// Allow shell-out commands (`:!cmd`, `:r !cmd`, `:[range]!cmd`, range
    /// filters) in `--embed` / `--nvim-api` / `--headless` modes. Those modes
    /// disable shell-out by default because the driving client may not be the
    /// local user. No effect in interactive TUI, where shell-out is always on.
    #[arg(long = "allow-shell")]
    allow_shell: bool,

    /// Glyph set to draw with: `auto`, `unicode` or `ascii`. Overrides the
    /// `HJKL_GLYPH_MODE` environment variable and the `glyph_mode` config key.
    /// `auto` draws ASCII on a terminal that cannot show Unicode (`TERM` of
    /// `dumb`, `linux` or `vt<N>`, or a non-UTF-8 locale).
    #[arg(long = "glyph-mode", value_name = "MODE")]
    glyph_mode: Option<capr::GlyphMode>,

    /// Print the completion script for SHELL and exit.
    #[arg(long, value_enum, value_name = "SHELL", exclusive = true)]
    completions: Option<Shell>,

    /// Print the roff man page and exit.
    #[arg(long, exclusive = true)]
    man: bool,

    /// Files to open. First is the active buffer; the rest are loaded into
    /// additional slots in argv order. If empty, a fresh buffer is started.
    files: Vec<PathBuf>,
}

/// Write the completion script for `shell` to `out`.
pub fn write_completions(shell: Shell, out: &mut impl io::Write) -> io::Result<()> {
    // `generate` panics on a failed write, such as a closed pipe, so it
    // writes into a buffer.
    let mut script = Vec::new();
    clap_complete::generate(shell, &mut Cli::command(), "hjkl", &mut script);
    out.write_all(&script)
}

/// Write the roff man page `hjkl.1` to `out`.
pub fn write_man(out: &mut impl io::Write) -> io::Result<()> {
    // The ASCII-art banner in the long help comes out garbled in roff, so the
    // page describes hjkl with the one-line `about`.
    clap_mangen::Man::new(Cli::command().long_about(None)).render(out)
}

/// How CLI files beyond the first are laid out on startup.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum FileLayout {
    #[default]
    Buffers, // default: extra files become buffers (bufferline)
    HSplit, // -o: horizontal splits
    VSplit, // -O: vertical splits
    Tabs,   // -p: tab pages
}

/// Parsed arguments after pre-processing the `+N` / `+/pattern` tokens.
pub struct Args {
    pub files: Vec<PathBuf>,
    pub line: Option<usize>,
    pub pattern: Option<String>,
    pub readonly: bool,
    pub picker: bool,
    pub config: Option<PathBuf>,
    /// Ignore the user config file (default location and `--config`) and start
    /// from the bundled defaults, without persisting runtime changes to disk.
    /// Mirrors `nvim --clean`.
    pub clean: bool,
    /// Run without a terminal (no ratatui). Phase 1 of issue #26.
    pub headless: bool,
    /// Run as JSON-RPC 2.0 server over stdin/stdout. Phase 2 of issue #26.
    /// Implies headless; +cmd / -c CMD are ignored in this mode.
    pub embed: bool,
    /// Run as msgpack-rpc server with nvim-compatible methods. Phase 3 of issue #26.
    /// Implies headless; +cmd / -c CMD are ignored in this mode.
    pub nvim_api: bool,
    /// Ex commands to dispatch in headless mode. `-c` commands precede `+cmd`
    /// tokens; argv interleaving within each group is preserved.
    pub commands: Vec<String>,
    /// `-q [ERRORFILE]`: read `ERRORFILE` (default `errors.err`) through
    /// `&errorformat`, populate the quickfix list, and jump to the first
    /// error at startup. Mirrors `nvim -q`. `None` when the flag is absent.
    pub quickfix: Option<PathBuf>,
    /// `-o` / `-O` / `-p`: how files beyond the first are laid out on
    /// startup. Mirrors nvim's layout flags (bare form only — no `-o2`
    /// window-count variant).
    pub file_layout: FileLayout,
    /// `-n`: disable swap-file writes for the session (memory only).
    /// Mirrors `vim -n` / `nvim -n`.
    pub no_swap: bool,
    /// `-r [FILE]`: `None` when absent. `Some("")` (bare `-r`) means "list
    /// swap files and exit" — handled entirely in `main()` before any
    /// `App` is built. `Some(path)` (non-empty) means "recover `path`";
    /// `parse_argv` folds `path` into `files` so it becomes the file that
    /// gets opened, and the existing on-open recovery prompt
    /// (`App::check_recovery_on_open`) does the rest. Mirrors `vim -r`.
    pub recover: Option<String>,
    /// `-s <SCRIPTIN>`: replay the file's characters as startup keystrokes
    /// (Normal-mode keys, inserts, and `:` ex commands), then continue
    /// interactively. Mirrors `vim -s` / `nvim -s`. TUI mode only; runs
    /// after `-c`/`+cmd` and before raw mode is entered.
    pub script_in: Option<PathBuf>,
    /// `--allow-shell`: permit shell-out in `--embed`/`--nvim-api`/`--headless`
    /// modes (off by default in those modes; always on in the TUI).
    pub allow_shell: bool,
    /// `--glyph-mode`: the flag's value, `None` when absent.
    pub glyph_mode: Option<capr::GlyphMode>,
    /// `--completions <SHELL>`: print that completion script and exit.
    pub completions: Option<Shell>,
    /// `--man`: print the man page and exit.
    pub man: bool,
}

/// `true` when `p` is the literal `-` (vim/nvim convention: read the buffer
/// from stdin instead of opening a file). `split_vim_tokens` never treats a
/// bare `-` specially, so it survives into `args.files` as a normal
/// positional `PathBuf("-")` — this just tests for that sentinel.
pub fn is_stdin_arg(p: &std::path::Path) -> bool {
    p.as_os_str() == "-"
}

/// Split raw `argv` into (tokens-clap-handles, vim-style-`+`-prefixed-tokens).
/// Preserves the binary name in the clap stream so clap's prog detection
/// stays correct.
///
/// Conventions:
/// - The argv\[0\] (binary name) is never treated as a vim token.
/// - A bare `+` (length 1) is *not* a vim token — it falls through to clap
///   as a positional (treated as a literal filename `+`).
/// - `--` ends vim-token processing: everything after stays in the clap
///   stream verbatim, matching POSIX end-of-options semantics. This lets
///   `hjkl -- +42` open a file literally named `+42`.
fn split_vim_tokens(raw: Vec<String>) -> (Vec<String>, Vec<String>) {
    let mut clap_args: Vec<String> = Vec::with_capacity(raw.len());
    let mut vim_tokens: Vec<String> = Vec::new();
    let mut after_dashdash = false;
    for (i, arg) in raw.into_iter().enumerate() {
        if !after_dashdash && i > 0 && arg == "--" {
            after_dashdash = true;
            clap_args.push(arg);
            continue;
        }
        if !after_dashdash && i > 0 && arg.starts_with('+') && arg.len() > 1 {
            vim_tokens.push(arg);
        } else {
            clap_args.push(arg);
        }
    }
    (clap_args, vim_tokens)
}

/// Apply parsed `+`-prefixed tokens onto an `Args` builder. Returns a list
/// of warnings (reserved — currently always empty). The caller decides how
/// to surface them; `main` prints to stderr.
///
/// Last-write-wins: repeated `+N` overwrites `args.line`; repeated `+/PAT`
/// overwrites `args.pattern`.
///
/// Unrecognised `+<text>` tokens (and `+:<text>` with a leading colon) are
/// treated as ex commands and pushed onto `args.commands` regardless of
/// `args.headless`. TUI dispatch runs them after files are loaded; headless
/// dispatch runs them in the existing scripted-mode path. Errors surface at
/// the ex layer (unknown commands, bad ranges) rather than here, matching
/// vim's `+cmd` behaviour. The leading `:` is stripped so `+vsp` and `+:vsp`
/// work identically.
fn apply_vim_tokens(args: &mut Args, vim_tokens: &[String]) -> Vec<String> {
    let warnings: Vec<String> = Vec::new();
    for tok in vim_tokens {
        let rest = &tok[1..];
        if let Some(pat) = rest.strip_prefix('/') {
            args.pattern = Some(pat.to_string());
        } else if let Ok(n) = rest.parse::<usize>() {
            args.line = Some(n);
        } else if rest == "picker" {
            args.picker = true;
        } else {
            // Strip the optional leading colon so `+:vsp` and `+vsp` both work.
            let cmd = rest.strip_prefix(':').unwrap_or(rest).to_string();
            args.commands.push(cmd);
        }
    }
    warnings
}

/// Parse a raw `argv` (including `argv[0]` binary name) into `(args, warnings)`.
/// Pure function — no env, no stderr — so tests can drive every branch.
///
/// Ordering of ex commands in headless mode: all `-c` flags (from clap) come
/// first, then all `+cmd` tokens in the order they appear in argv. This
/// simplifies the implementation at the cost of strict argv interleaving;
/// document this in your scripts if ordering matters.
fn parse_argv(raw: Vec<String>) -> Result<(Args, Vec<String>)> {
    let (clap_argv, vim_tokens) = split_vim_tokens(raw);
    // clap's errors quote the arguments, so a command line it refuses is
    // reported from a second parse, with control characters shown as symbols.
    let cli = Cli::try_parse_from(&clap_argv).unwrap_or_else(|_| {
        Cli::parse_from(clap_argv.iter().map(|arg| crate::printable::name(arg)))
    });
    // Seed headless flag + -c commands before apply_vim_tokens so that the
    // `args.headless` check inside it can route unknown +cmd tokens correctly.
    let mut args = Args {
        files: cli.files,
        line: None,
        pattern: None,
        readonly: cli.readonly,
        picker: false,
        config: cli.config,
        clean: cli.clean,
        headless: cli.headless || cli.embed || cli.nvim_api,
        embed: cli.embed,
        nvim_api: cli.nvim_api,
        // -c commands come first; +cmd tokens are appended by apply_vim_tokens.
        commands: cli.commands,
        quickfix: cli.quickfix,
        // clap's `conflicts_with_all` on the three flags guarantees at most
        // one of these bools is set.
        file_layout: if cli.open_tabs {
            FileLayout::Tabs
        } else if cli.open_vsplit {
            FileLayout::VSplit
        } else if cli.open_hsplit {
            FileLayout::HSplit
        } else {
            FileLayout::Buffers
        },
        no_swap: cli.no_swap,
        recover: cli.recover,
        script_in: cli.script_in,
        allow_shell: cli.allow_shell,
        glyph_mode: cli.glyph_mode,
        completions: cli.completions,
        man: cli.man,
    };
    // `-r <FILE>` (non-empty value only — bare `-r` is list mode, handled in
    // `main()` before this function's caller ever gets here): hjkl already
    // shows a crash-recovery prompt on open whenever a newer swap exists
    // (`App::check_recovery_on_open`, run from `App::new`), so `-r <FILE>`
    // needs nothing new for the recovery itself — it just has to make
    // `FILE` the file that gets opened. Prepend it so it lands in slot 0
    // (the active buffer) even if the user also passed other FILEs.
    if let Some(path) = args.recover.as_deref()
        && !path.is_empty()
    {
        args.files.insert(0, PathBuf::from(path));
    }
    // nvim compatibility: `-u NONE` disables plugins + config, `-u NORC` skips
    // just the init file. hjkl has no plugin system and a single TOML config,
    // so both sentinels collapse onto the same thing: bundled defaults only,
    // no user file, no write-back — i.e. `--clean`. Case-sensitive, matching
    // nvim's own sentinel handling.
    if let Some(path) = args.config.as_deref().and_then(|p| p.to_str())
        && (path == "NONE" || path == "NORC")
    {
        args.clean = true;
        args.config = None;
    }
    let warnings = apply_vim_tokens(&mut args, &vim_tokens);
    Ok((args, warnings))
}

pub fn parse_args() -> Result<Args> {
    let raw: Vec<String> = std::env::args().collect();
    let (args, warnings) = parse_argv(raw)?;
    for w in warnings {
        eprintln!("{}", crate::printable::message(&w));
    }
    Ok(args)
}

#[cfg(test)]
mod tests;
