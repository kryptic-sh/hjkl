//! `hjkl` — Vim-modal terminal editor built on the hjkl engine.

// mimalloc as the global Rust allocator. Tree-sitter parsing dominates
// the hot path and is heavily allocation-bound (every subtree node is a
// short-lived `malloc`); mimalloc's segmented free-list outperforms
// glibc's ptmalloc on this exact workload. The TS C core allocates
// through its own callbacks, which `main` reroutes to mimalloc with
// `hjkl_bonsai::install_mimalloc_allocator`.
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

mod app;
mod cli;
mod completion;
mod embed;
mod glyph_mode;
mod headless;
mod host;
mod keymap_actions;
mod keymap_translate;
pub(crate) mod menu;
mod non_tty;
mod nvim_api;
mod picker;
mod picker_action;
mod picker_git;
mod picker_sources;
mod render;
mod save;
mod scriptin;
mod set_tokens;
mod start_screen;
mod swap_list;
mod syntax;
mod theme;

#[cfg(test)]
pub(crate) mod test_cwd;

use anyhow::Result;
use cli::{
    Args,
    FileLayout,
    is_stdin_arg,
    parse_args,
    write_completions,
    write_man,
};
use ratatui::Terminal;
use scriptin::scriptin_char_to_key;
use std::io::{
    self,
    Stdout,
    Write as _,
    stdout,
};
use std::path::PathBuf;
use swap_list::list_swap_files;
use tracing_subscriber::EnvFilter;
use ttyr::backend::TtyrBackend;
use ttyr::event::KeyboardEnhancementFlags;
use ttyr::reader::Reader;
use ttyr::terminal::{
    self,
    Mode,
};

/// Prepend the anvil `bin/` directory to `$PATH` so any tool installed via
/// `:Anvil install <name>` is visible to LSP spawners and shell invocations.
///
/// # Safety
///
/// `set_var` is `unsafe` in Rust 2024 because it is not thread-safe. This
/// function is called near the top of `main`, strictly before any threads
/// are spawned (tracing subscriber, LSP manager, etc.), so the invariant is
/// upheld here.
fn prepend_anvil_path() {
    let Ok(bin_dir) = hjkl_anvil::store::bin_dir() else {
        return; // no $HOME — give up silently
    };
    if !bin_dir.exists() {
        let _ = std::fs::create_dir_all(&bin_dir);
    }
    let existing = std::env::var_os("PATH").unwrap_or_default();
    let mut entries = std::env::split_paths(&existing).collect::<Vec<_>>();
    // Deduplicate: remove any stale prepend from a previous hjkl session.
    entries.retain(|p| p != &bin_dir);
    entries.insert(0, bin_dir);
    if let Ok(joined) = std::env::join_paths(&entries) {
        // SAFETY: single-threaded at this call site — no threads have been
        // spawned yet. The OS process environment is mutable without risk.
        unsafe {
            std::env::set_var("PATH", joined);
        }
    }
}

fn main() -> Result<()> {
    // Route tree-sitter's C-side allocations through mimalloc. This must be
    // the first statement: it overwrites process-global allocator callbacks,
    // and any tree-sitter object allocated before the swap would later be
    // freed through the new `free`.
    //
    // SAFETY: nothing in this process has called tree-sitter yet, and no
    // thread has been started.
    unsafe { hjkl_bonsai::install_mimalloc_allocator() };

    let args = parse_args()?;

    // Answered before anything below runs, so they read no config and create
    // no directory or log: packagers run them while building.
    if let Some(shell) = args.completions {
        write_completions(shell, &mut stdout().lock())?;
        return Ok(());
    }
    if args.man {
        write_man(&mut stdout().lock())?;
        return Ok(());
    }

    // Prepend the anvil bin dir to PATH before any threads (tracing, LSP) start.
    prepend_anvil_path();

    init_tracing();

    // `-r` (bare, no value): vim `-r` — list swap files and exit. A terminal
    // action like `--version`/`--help`, not an editing mode, so it runs
    // before any App/TUI/headless setup. `-r <FILE>` (non-empty) is NOT
    // handled here — `parse_argv` already folded it into `args.files`, so it
    // falls through to the normal TUI open below.
    if args.recover.as_deref() == Some("") {
        list_swap_files()?;
        std::process::exit(0);
    }

    if args.nvim_api || args.embed || args.headless {
        non_tty::prepare(&args)?;
        std::process::exit(run_without_terminal(args)?);
    }

    let user_config = load_user_config(&args);
    // `hjkl -` (vim/nvim `-`): read the buffer from stdin instead of opening
    // a file. Only recognised here in the TUI path — `--headless -` falls
    // through to headless's own file-loading, which treats `-` as a literal
    // filename (out of scope for this feature).
    let read_stdin = args.files.first().is_some_and(|p| is_stdin_arg(p));

    // Build app state (may read file from disk) before entering alternate screen
    // so we can print errors to the normal terminal if the file is unreadable.
    // When reading stdin, pass no initial file — `-` is not a real path, and
    // the unnamed scratch buffer App::new builds is exactly what the stdin
    // content gets loaded into below.
    let initial_file = if read_stdin {
        None
    } else {
        args.files.first().cloned()
    };
    let mut app = build_app(
        initial_file,
        args.readonly,
        args.line,
        args.pattern,
        args.glyph_mode,
        user_config,
    )?;
    // `-n`: disable swap files for the rest of the session. Must run before
    // `open_files` loads stdin and the extra files so nothing opened this
    // session ever arms or writes a swap. This also removes the swap `new()`
    // already armed on slot 0 (a fresh session always arms it before this
    // flag can take effect).
    if args.no_swap {
        app.disable_swapfiles();
    }
    open_files(&mut app, args.files, args.file_layout, read_stdin);
    finish_opening(&mut app, args.picker, args.quickfix.as_deref());
    // Run any +cmd / -c CMD tokens before entering raw mode. Errors surface
    // as toasts on the notification bus and become visible on the first frame.
    // Matches vim/nvim: `nvim +vsp file.txt` opens the file then runs `:vsp`.
    for cmd in &args.commands {
        if app.dispatch_ex_from(cmd, crate::app::Origin::Script).exit {
            // A `+wq` / `+q!` style command requested exit before the loop
            // even runs — honour it without entering the alternate screen.
            // `with_lsp` may already have attached a manager above, so it
            // still needs a clean shutdown here.
            app.shutdown();
            return Ok(());
        }
    }

    // `-s <SCRIPTIN>`: replay the file's characters as startup keystrokes,
    // as if the user had typed them interactively. Runs AFTER `-c`/`+cmd`
    // (so those set up state first — e.g. `-c 'set ...'` before a script
    // that depends on it) and BEFORE raw mode, so a script ending in `:wq`
    // can exit cleanly without ever opening the alternate screen. Threaded
    // through `App::handle_keypress` — the SAME app-level input path
    // `App::run_event_loop`'s event loop below drives every interactive keystroke
    // through — rather than the lower-level `hjkl_engine`/`hjkl_vim`
    // dispatch, because that engine-level path does not execute `:` ex
    // commands, and scriptin files routinely end in one (`:wq`, `:x`, …).
    // A missing/unreadable scriptin file is a warning, not a fatal error —
    // matches vim's tolerant behavior for a bad `-s` path.
    if let Some(path) = &args.script_in {
        match std::fs::read_to_string(path) {
            Ok(script) => {
                for c in script.chars() {
                    let key = scriptin_char_to_key(c);
                    // Mirror `App::run_event_loop`'s primary key-read arm: `handle_keypress`
                    // consumes overlay/prefix/`:`-command keys inline, but
                    // Insert-mode text and Normal/Visual-mode motions return
                    // `FallThrough` and must be driven through
                    // `dispatch_fallthrough_key` the same way `run()` does —
                    // otherwise scripted inserts would never actually reach
                    // the buffer.
                    match app.handle_keypress(key.clone()) {
                        app::event_loop::KeyOutcome::FallThrough => {
                            app.dispatch_fallthrough_key(key);
                        }
                        app::event_loop::KeyOutcome::Continue
                        | app::event_loop::KeyOutcome::Break => {}
                    }
                    if app.exit_requested {
                        // A scripted `:wq` / `:q!` requested exit — honour it
                        // before entering the alternate screen, same as the
                        // `-c`/`+cmd` loop above.
                        app.shutdown();
                        return Ok(());
                    }
                }
            }
            Err(e) => {
                eprintln!("hjkl: -s {}: {e}", path.display());
            }
        }
    }

    // The one reader of the terminal's input: it reads `/dev/tty` on Unix
    // (the console on Windows), not fd 0, so a stdin drained above never
    // steals input the TUI needs.
    let mut reader = Reader::open()?;
    // Every mode goes through ttyr's restore guard, so the panic hook and
    // the exit path below turn off exactly what was turned on, in reverse —
    // including a `:set mouse` toggled since startup. A setup step that fails
    // part way restores what the steps before it turned on.
    terminal::restore_on_panic();
    let mut terminal = match enter_terminal(app.mouse_enabled, &mut reader) {
        Ok(terminal) => terminal,
        Err(e) => {
            let _ = terminal::restore(&mut io::stdout());
            return Err(e.into());
        }
    };

    // Start event-driven autoreload (#242). Best-effort: on failure the
    // poll-based `:checktime` / focus-regain path still autoreloads.
    app.enable_fs_watch();

    let result = app.run_event_loop(&mut terminal, &mut reader);

    // Restore the terminal regardless of outcome: every mode the guard
    // recorded is turned off in reverse, the cursor shown, and raw mode off.
    reader.set_kitty_keyboard(false);
    let _ = terminal::restore(&mut io::stdout());

    // Shut the LSP subsystem down on every normal exit path — including the
    // error path — so a spawned language server (rust-analyzer, gopls,
    // tsserver, …) is never orphaned. `App` has no `Drop` impl; without this
    // call the process would exit while `Drop for LspManager` only
    // fire-and-forgets a shutdown notification on a background thread that
    // the process exit races (audit finding B1).
    app.shutdown();

    result
}

/// Run the mode with no terminal that `args` asks for, and return its exit
/// code. One of `--nvim-api`, `--embed` and `--headless` is set.
fn run_without_terminal(args: Args) -> Result<i32> {
    // nvim-api mode (msgpack-rpc server, nvim-compatible) — check FIRST since
    // it is the most specific. +cmd / -c CMD are silently ignored.
    if args.nvim_api {
        return nvim_api::run(args.files);
    }

    // Embed mode (JSON-RPC 2.0 server) — check BEFORE headless since it is
    // more specific. +cmd / -c CMD are silently ignored in this mode.
    if args.embed {
        return embed::run(args.files);
    }

    // Headless script mode — no TUI, no terminal, no ratatui.
    headless::run(args.files, args.commands)
}

/// The user config the TUI starts with.
struct UserConfig {
    config: hjkl_app::config::Config,
    /// Where runtime changes are written back; `None` under `--clean`, or
    /// when no default path resolves.
    path: Option<PathBuf>,
}

/// Load and validate the user config, or exit with status 2.
fn load_user_config(args: &Args) -> UserConfig {
    // `--clean` and `--config` are mutually exclusive intents: clean starts
    // from the bundled defaults only, so an explicit `--config` path would be
    // silently ignored. Warn rather than fail so `--clean` stays a drop-in.
    if args.clean && args.config.is_some() {
        eprintln!("hjkl: warning: --clean ignores --config");
    }

    // Load user config. `--clean` uses the bundled defaults and reads NO file.
    // Otherwise `--config <PATH>` reads an explicit file, and the bare form
    // uses the XDG path — in both of those the bundled `src/config.toml`
    // defaults are applied first and the user file is deep-merged on top.
    let cfg = if args.clean {
        Ok((
            hjkl_app::config::Config::default(),
            hjkl_config::ConfigSource::Defaults,
        ))
    } else {
        match args.config.as_deref() {
            Some(path) => hjkl_app::config::load_from(path)
                .map(|c| (c, hjkl_config::ConfigSource::File(path.to_path_buf()))),
            None => hjkl_app::config::load(),
        }
    };
    let (cfg, cfg_source) = match cfg {
        Ok(pair) => pair,
        Err(e) => {
            eprintln!("hjkl: config error: {e}");
            std::process::exit(2);
        }
    };
    // Resolved config file path, for dock-resize write-back
    // (`App::persist_dock_width`). `ConfigSource::Defaults` means no file
    // exists yet at the default XDG path — resolve that path anyway (rather
    // than leaving `config_path` unset) so the FIRST interactive resize can
    // still create a minimal file there, matching `write_key_at`'s
    // create-if-missing behavior.
    //
    // Under `--clean` we deliberately leave the path UNSET: a clean session
    // must never touch the user's config on disk, so runtime changes (dock
    // resizes, `:set` write-back) stay in-memory only.
    let cfg_path = if args.clean {
        None
    } else {
        match cfg_source {
            hjkl_config::ConfigSource::File(p) => Some(p),
            hjkl_config::ConfigSource::Defaults => {
                hjkl_config::config_path::<hjkl_app::config::Config>().ok()
            }
        }
    };
    // Bounds-check the parsed config (tab_width range, etc.). Schema-level
    // validation already ran during parse; this catches semantic values that
    // parsed cleanly but would break the editor.
    {
        use hjkl_config::Validate;
        if let Err(e) = cfg.validate() {
            eprintln!("hjkl: config validation: {e}");
            std::process::exit(2);
        }
    }
    UserConfig {
        config: cfg,
        path: cfg_path,
    }
}

/// Build the TUI's app on `initial_file`, with the glyph set, the user config,
/// the language servers and the colorscheme applied.
fn build_app(
    initial_file: Option<PathBuf>,
    readonly: bool,
    line: Option<usize>,
    pattern: Option<String>,
    glyph_flag: Option<capr::GlyphMode>,
    user_config: UserConfig,
) -> Result<app::App> {
    let UserConfig {
        config: cfg,
        path: cfg_path,
    } = user_config;
    // Glyph set, resolved once at startup: flag > `HJKL_GLYPH_MODE` > config >
    // auto.
    let (glyph_mode, glyph_warnings) = glyph_mode::pick(
        glyph_flag,
        std::env::var(glyph_mode::ENV_VAR).ok().as_deref(),
        &cfg.editor.glyph_mode,
    );
    for w in glyph_warnings {
        eprintln!("{w}");
    }
    let base_app = app::App::new(initial_file, readonly, line, pattern)?
        .with_glyphs(glyph_mode.resolve())
        .with_config(cfg.clone());
    let base_app = match cfg_path {
        Some(p) => base_app.with_config_path(p),
        None => base_app,
    };

    let mut app = if cfg.lsp.enabled {
        let mgr = hjkl_lsp::LspManager::spawn(cfg.lsp.clone());
        base_app.with_lsp(mgr)
    } else {
        base_app
    };
    // Apply the configured colorscheme (#303). `App::new` seeds the dark theme;
    // resolve the config name to a bundled scheme (`tokyonight`/`dark`/`light`)
    // and install its UI chrome + syntax. Unknown non-empty names warn and keep
    // the dark fallback rather than aborting, so a typo still opens the editor.
    if !app.apply_named_theme(&cfg.theme.name) {
        eprintln!(
            "hjkl: warning: theme.name = {:?} is not a bundled colorscheme; falling back to \"dark\"",
            cfg.theme.name
        );
    }
    Ok(app)
}

/// Load stdin into the first buffer when `-` asked for it, and open the files
/// after the first as `layout` asks.
fn open_files(app: &mut app::App, files: Vec<PathBuf>, layout: FileLayout, read_stdin: bool) {
    // `hjkl -`: read all of stdin into the unnamed active buffer `build_app` made.
    // Safe to consume fd 0 here even though we're about to go interactive —
    // ttyr's `Reader` reads keystrokes from `/dev/tty` on Unix, not
    // fd 0, so draining stdin never steals input the TUI needs. When stdin
    // is a real TTY (no pipe) this blocks until EOF (Ctrl-D), same as vim.
    // The 256 MiB cap (security fix H3 — `hjkl - < /dev/zero` must not allocate
    // until OOM) now comes from the `hjkl-fs` seam. Same limit, cleaner failure:
    // exceeding it is a `FileTooLarge` error instead of a silent truncation that
    // could land mid-UTF-8-character and surface as `InvalidData`.
    if read_stdin {
        match hjkl_fs::read_to_string_capped_from(
            std::io::stdin().lock(),
            hjkl_fs::read::caps::STDIN,
        ) {
            Ok(stdin_text) => app.load_stdin_buffer(&stdin_text),
            Err(e) => eprintln!("hjkl: reading stdin: {e}"),
        }
    }
    // Load any additional files (argv order beyond the first). By default
    // they become extra buffers (bufferline); `-o`/`-O`/`-p` instead lay
    // each one out in its own horizontal split / vertical split / tab page,
    // mirroring nvim's layout flags. Errors are printed to stderr but do not
    // abort — the editor opens with whatever could be loaded. This only
    // affects the TUI path — headless/embed/nvim-api already exited in `main`.
    let extra_files: Vec<PathBuf> = files.into_iter().skip(1).collect();
    match layout {
        FileLayout::Buffers => {
            for path in extra_files {
                if let Err(e) = app.open_extra(path) {
                    eprintln!("hjkl: {e}");
                }
            }
        }
        FileLayout::HSplit => {
            for path in &extra_files {
                app.dispatch_ex_from(
                    &format!("split {}", path.display()),
                    crate::app::Origin::Script,
                );
            }
            if !extra_files.is_empty() {
                // Return focus to the first file's window (id 0, allocated
                // by `App::new` before any splits ran), matching nvim's
                // "first file ends up top-left" behavior.
                app.switch_focus(0);
            }
        }
        FileLayout::VSplit => {
            for path in &extra_files {
                app.dispatch_ex_from(
                    &format!("vsplit {}", path.display()),
                    crate::app::Origin::Script,
                );
            }
            if !extra_files.is_empty() {
                app.switch_focus(0);
            }
        }
        FileLayout::Tabs => {
            for path in &extra_files {
                app.dispatch_ex_from(
                    &format!("tabnew {}", path.display()),
                    crate::app::Origin::Script,
                );
            }
            if !extra_files.is_empty() {
                // Return focus to the first tab (index 0), matching nvim's
                // "first file ends up in the first tab" behavior.
                app.switch_tab(0);
            }
        }
    }
}

/// What startup adds once the files are open: the picker, the explorer dock,
/// recovered scratch buffers and the quickfix list.
fn finish_opening(app: &mut app::App, picker: bool, quickfix: Option<&str>) {
    if picker {
        app.open_picker();
    }
    // Reopen the left explorer dock if the user asked for it to start open
    // (#63 Phase C — `explorer.open` in config, written only by
    // `:set explorer.open=…`). Runs after `with_config`/`with_config_path` (needs
    // the loaded config) and after the CLI files are open (so the dock's
    // initial reveal-cursor lands on the file the user is actually editing,
    // same as an interactive `<leader>e` would). The bottom quickfix/
    // location-list dock is never restored — see
    // `dock::restore_dock_state_from_config`'s doc comment for why.
    app.restore_dock_state_from_config();
    // Recover any orphan scratch swaps from a previous crashed session.
    // This runs after all CLI files are open so recovered unnamed buffers
    // come last in the slot list; it does NOT run inside App::new so that
    // tests and headless/embed modes are free of real-XDG scanning.
    app.recover_orphan_scratch_buffers();
    // `-q [ERRORFILE]` (nvim "quickfix mode"): read the errorfile through
    // `&errorformat`, populate the quickfix list, and jump to the first
    // error. Runs BEFORE `-c`/`+cmd` — nvim populates the quickfix list
    // during startup, then runs `-c`/`+cmd` afterward, so a `-c cnext` or
    // similar can act on the list `-q` just built. `:cfile` already
    // implements exactly this read-parse-populate-jump sequence (see
    // `App::qf_run_from_file`), so `-q` just dispatches it as an ex command.
    if let Some(errfile) = quickfix {
        app.dispatch_ex_from(&format!("cfile {errfile}"), crate::app::Origin::Script);
    }
}

/// Puts the terminal in the state the editor runs in: raw mode, the
/// alternate screen, focus reports, bracketed paste, on Windows VT input and
/// win32-input-mode, mouse capture when `mouse` is on, and the kitty
/// keyboard flags, each recorded by ttyr's restore guard. Returns the
/// ratatui terminal drawing to stdout.
fn enter_terminal(mouse: bool, reader: &mut Reader) -> io::Result<Terminal<TtyrBackend<Stdout>>> {
    terminal::enable_raw_mode()?;
    let mut out = stdout();
    // Bracketed paste: the terminal wraps pasted text in ESC[200~ … ESC[201~
    // so it arrives as one atomic `Event::Paste(text)` with real newlines.
    // Without it, a pasted `\n` (0x0A) arrives in raw mode as Ctrl+J — which
    // the insert dispatcher drops — so pasted lines bunch together.
    for mode in [
        Mode::AlternateScreen,
        Mode::FocusChange,
        Mode::BracketedPaste,
    ] {
        terminal::enable(&mut out, mode)?;
    }
    // The Windows console's key records carry no paste, so a paste would
    // arrive as keystrokes. VT input hands over the terminal's bytes
    // instead, where bracketed paste comes through; win32-input-mode keeps
    // keys the bytes alone cannot tell apart (Tab and <C-i>, Esc and <C-[>)
    // distinct, and a host that does not know it ignores it.
    #[cfg(windows)]
    for mode in [Mode::VirtualTerminalInput, Mode::Win32Input] {
        terminal::enable(&mut out, mode)?;
    }
    if mouse {
        terminal::enable(&mut out, app::MOUSE_MODE)?;
    }
    // Push kitty keyboard enhancement (DISAMBIGUATE_ESCAPE_CODES)
    // unconditionally. Non-supporting terminals silently ignore this escape;
    // no blocking query needed. The reader is told, as it decides what
    // modifier bit 8 means (Super under kitty, Meta otherwise).
    terminal::enable(
        &mut out,
        Mode::KeyboardFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES),
    )?;
    reader.set_kitty_keyboard(true);
    out.flush()?;
    Terminal::new(TtyrBackend::new(out))
}

fn init_tracing() {
    let data_dir = match hjkl_config::data_dir("hjkl") {
        Ok(dir) => dir,
        Err(e) => {
            eprintln!("hjkl: tracing disabled (data_dir): {e}");
            return;
        }
    };

    let log_dir = data_dir.join("logs");
    if let Err(e) = std::fs::create_dir_all(&log_dir) {
        eprintln!(
            "hjkl: tracing disabled (create log dir {}): {e}",
            log_dir.display()
        );
        return;
    }

    let log_path = log_dir.join("hjkl.log");
    let file = match std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
    {
        Ok(f) => f,
        Err(e) => {
            eprintln!(
                "hjkl: tracing disabled (open log file {}): {e}",
                log_path.display()
            );
            return;
        }
    };

    let env_filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));

    let subscriber = tracing_subscriber::fmt()
        .with_env_filter(env_filter)
        .with_ansi(false)
        .with_writer(move || file.try_clone().expect("clone hjkl.log file handle"))
        .finish();

    if let Err(e) = tracing::subscriber::set_global_default(subscriber) {
        eprintln!("hjkl: tracing disabled (set global subscriber): {e}");
    }
}
