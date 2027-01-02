//! Loading files and piped input into buffer slots.

use super::{
    App,
    AppSession,
    BufferSlot,
    disk_baseline,
    swap_owner,
};
use crate::syntax::{
    BufferId,
    DetectOptions,
    SyntaxLayer,
};
use hjkl_buffer::View;
use hjkl_engine::{
    BufferEdit,
    Options,
};
use std::path::{
    Path,
    PathBuf,
};

/// Probe whether `path` is writable by the current process without modifying it.
///
/// Uses `OpenOptions::append` which does not truncate. Returns `true` when the
/// file can be opened for appending (writable), `false` only on
/// `PermissionDenied`, and `true` for all other errors (don't over-block on
/// non-permission failures). Returns `true` for paths that don't exist yet.
fn is_path_writable(path: &std::path::Path) -> bool {
    match std::fs::OpenOptions::new().append(true).open(path) {
        Ok(_) => true,
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => false,
        Err(_) => true,
    }
}

/// Build a [`BufferSlot`] from disk content.
///
/// - `path = None` → empty unnamed scratch buffer (used by `:bd` on the
///   last slot; today `open_new_slot`/`App::new` always pass `Some(path)`,
///   but accepting `None` lets future call sites converge here too).
/// - `path = Some(p)` and file missing → `is_new_file = true`,
///   buffer empty, filename retained.
/// - `path = Some(p)` and file unreadable → `Err`.
///
/// Both original call sites used `wait_for_initial_result(150ms)`; that
/// method is kept here as the single canonical timeout.
///
/// `live_modeline` is the running session's `('modeline', 'modelines')` pair,
/// or `None` to take them from `config`.
///
/// They are global options in vim, but settings here are per-slot, so a
/// `:set nomodeline` typed in one buffer has to be carried explicitly to the
/// next file opened — otherwise every new buffer would silently revert to the
/// config value and the option would look broken. Nothing carries it for the
/// FIRST slot (there is no editor yet), which is why this is an `Option`.
pub fn build_slot(
    syntax: &mut SyntaxLayer,
    buffer_id: BufferId,
    path: Option<PathBuf>,
    config: &hjkl_app::config::Config,
    live_modeline: Option<(bool, u32)>,
    swap_root: &hjkl_app::swap::SwapRoot,
    session: AppSession,
) -> Result<BufferSlot, String> {
    let LoadedFile {
        mut buffer,
        is_new_file,
        disk,
        eol,
        content: file_content,
    } = read_file(path.as_deref(), session)?;

    let ec_opts = layered_options(
        path.as_deref(),
        file_content.as_deref(),
        config,
        live_modeline,
    );
    let mut settings = slot_settings(&ec_opts, config);
    set_slot_language(
        syntax,
        buffer_id,
        path.as_deref(),
        file_content.as_deref(),
        &ec_opts,
        &mut settings,
    );

    // No manual "sync render for immediate paint" here (#151 Stage 2b removed
    // it): styled_spans live on the per-window Editor, and this slot has no
    // window yet. `App::new`'s `pending_recompute = true` and every
    // `switch_to` call already run `recompute_and_install` synchronously
    // before the first paint of a slot, so a pre-render here would be
    // redundant work discarded when the eventual window editor is built.

    // Compute initial swap ownership for named files (best-effort; ignore
    // errors here — the write path handles errors per-write). `swap_root`
    // names the directory: production passes the app's `SwapRoot::Xdg`, tests
    // inject an explicit one so no swap file lands under the real XDG cache.
    // With both writing (`swapfiles`) and recovery reads (`swap_recovery`)
    // off — `--headless` — skip the path computation entirely: resolving it
    // creates the swap directory. `-n` keeps recovery on, so its slots still
    // resolve the path to read a swap, while arming and writing stay gated by
    // `swapfile_enabled`.
    let swap = if (session.swapfiles || session.swap_recovery)
        && let Some(ref p) = path
    {
        let canonical = swap_owner::canonical_swap_target(p);
        match hjkl_app::swap::swap_path_in(swap_root, &canonical) {
            Ok(swap_path) => swap_owner::SwapState {
                ownership: swap_owner::SwapOwnership::Named {
                    canonical,
                    path: swap_path,
                },
                last_flushed_gen: None,
                declined_file_swap: None,
            },
            Err(_) => swap_owner::SwapState::default(),
        }
    } else {
        swap_owner::SwapState::default()
    };

    // Cross-session cursor restore. Best-effort:
    // look up the last-known cursor for this file and clamp it to the freshly
    // loaded content. Never errors, never blocks — a missing / corrupt store
    // just leaves the cursor at (0, 0). Independent of the swap/undofile: the
    // store survives external change by clamping. Skip new (nonexistent) files.
    // Seeding the cursor onto this slot's `View` here means the first window
    // editor built for the slot inherits it (see `App::make_view_editor`).
    if session.persist_state
        && config.editor.restore_cursor
        && let Some(ref p) = path
        && !is_new_file
    {
        let canonical = std::fs::canonicalize(p).unwrap_or_else(|_| p.clone());
        if let Some(st) = hjkl_app::filestate::lookup(&canonical.to_string_lossy()) {
            // Always clamp to the current buffer bounds (char columns, not
            // bytes — `clamp_position` clamps col to the line's char count). On
            // a content-hash match the stored position is in-bounds so the
            // clamp is a no-op ⇒ exact restore; on a mismatch the row/col still
            // land as close as possible, matching vim's `'"` best-effort.
            let clamped = buffer.clamp_position(hjkl_buffer::Position::new(
                st.cursor.0 as usize,
                st.cursor.1 as usize,
            ));
            buffer.set_cursor(clamped);
        }
    }

    // Cross-session persistent undo. Best-effort,
    // content-hash gated: if an undofile exists AND its stored hash matches the
    // freshly-loaded file, install the saved delta tree so `u`/`<C-r>`/`g-`/`g+`
    // walk history across the reopen. This must run BEFORE the first user edit
    // (here, at load) and after the buffer text is populated — the tree's
    // `current` node materializes to the loaded content. Any mismatch (external
    // change), corruption, version drift, or missing file ⇒ leave the fresh
    // single-node tree, never block or error. Skip new (nonexistent) files.
    if session.persist_state
        && config.editor.undofile
        && let Some(ref p) = path
        && !is_new_file
    {
        let canonical = std::fs::canonicalize(p).unwrap_or_else(|_| p.clone());
        let override_dir = config.editor.undodir.as_deref().map(std::path::Path::new);
        if let Some(loaded) = hjkl_app::undofile::read(&canonical, override_dir) {
            let hash = hjkl_app::filestate::content_hash(&buffer.as_string());
            if loaded.content_hash == hash {
                buffer.install_undo_tree(&loaded.tree);
            }
        }
    }

    let mut slot = BufferSlot {
        filename: path,
        is_new_file,
        disk,
        swap,
        eol,
        ..BufferSlot::new(buffer_id, buffer, settings)
    };
    // Again: `eol` came after `new` recorded the saved state.
    slot.snapshot_saved();
    // Auto-readonly for files that exist but aren't writable by the current user.
    if let Some(ref p) = slot.filename
        && !slot.is_new_file
        && !is_path_writable(p)
    {
        slot.settings_mut().readonly = true;
    }
    Ok(slot)
}

/// What reading a slot's file found.
struct LoadedFile {
    /// Holds the content, without the final newline.
    buffer: View,
    is_new_file: bool,
    disk: Option<disk_baseline::DiskBaseline>,
    eol: crate::save::EolState,
    /// The content as read; `None` when nothing was.
    content: Option<String>,
}

fn read_file(path: Option<&Path>, session: AppSession) -> Result<LoadedFile, String> {
    let mut buffer = View::new();
    let mut is_new_file = false;
    let mut disk = None;
    // Retained for modeline scanning after the buffer is seeded.
    let mut file_content: Option<String> = None;
    // Vim `'endofline'`: derived from the bytes read, so `:w` can round-trip a
    // file that has (or lacks) a final newline. Stays at the "no file loaded"
    // default when the path doesn't exist yet.
    let mut eol = crate::save::EolState::default();
    if let Some(p) = path {
        // Deliberately unbounded for the local user (TUI/headless): the user
        // named this file, and refusing to open one the previous version opened
        // is a regression, not a safety win. In RPC modes (`--embed` /
        // `--nvim-api`) the path comes from an untrusted client that also
        // controls the file's size, so the read is capped there — except the
        // command-line file of a script App (`--embed`), which the launcher
        // named.
        let read = if hjkl_engine::policy::fs_restricted() && session.cap_restricted_read {
            hjkl_fs::read_to_string_capped(p, hjkl_engine::policy::rpc_read_cap())
        } else {
            hjkl_fs::read_to_string_unbounded(p)
        };
        match read {
            Ok(content) => {
                // Snapshot disk metadata right after a successful read.
                disk = disk_baseline::DiskBaseline::record(p, p);
                eol = crate::save::EolState::from_loaded(&content);
                let stripped = content.strip_suffix('\n').unwrap_or(&content);
                BufferEdit::replace_all(&mut buffer, stripped);
                file_content = Some(content);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                is_new_file = true;
            }
            Err(e) => return Err(format!("E484: Can't open file {}: {e}", p.display())),
        }
    }
    Ok(LoadedFile {
        buffer,
        is_new_file,
        disk,
        eol,
        content: file_content,
    })
}

/// The slot's options: the config, the live modeline pair, `.editorconfig`,
/// then the file's modeline, each over the ones before.
fn layered_options(
    path: Option<&Path>,
    content: Option<&str>,
    config: &hjkl_app::config::Config,
    live_modeline: Option<(bool, u32)>,
) -> Options {
    // Seed Options from the user's `[options]` table — every global `:set`
    // option, not just the indent ones. `.editorconfig` (below) and then the
    // file's own modeline are layered on top, so a project's settings still
    // win for the files they cover.
    let mut ec_opts = Options::default();
    config.options.apply_to_options(&mut ec_opts);
    // A live `:set [no]modeline` / `:set modelines=N` wins over the config
    // value for every file opened after it — vim's global-option semantics,
    // reconstructed over per-slot settings.
    if let Some((modeline, modelines)) = live_modeline {
        ec_opts.modeline = modeline;
        ec_opts.modelines = modelines;
    }
    if let Some(p) = path {
        hjkl_app::editorconfig::overlay_for_path(&mut ec_opts, p);
    }
    // Modeline overlay — applied after editorconfig so per-file modelines win.
    // Only runs when `modeline` is enabled (default true).
    if ec_opts.modeline
        && let Some(content) = content
    {
        let scan_depth = ec_opts.modelines as usize;
        hjkl_app::modeline::overlay_modeline_for_content(&mut ec_opts, content, scan_depth);
    }
    ec_opts
}

fn slot_settings(ec_opts: &Options, config: &hjkl_app::config::Config) -> hjkl_engine::Settings {
    let mut settings = hjkl_engine::Settings::default();
    settings.apply_options(ec_opts);
    // The `:set` options with no `Options` counterpart (makeprg, autopair,
    // diagnostics_inline, …) go straight onto Settings, after `apply_options`
    // so it can't overwrite them from the snapshot. Neither editorconfig nor a
    // modeline can express any of them, so applying them here costs no
    // precedence.
    config.options.apply_to_settings(&mut settings);
    settings
}

/// Attach the file's grammar and set `filetype` to its language.
fn set_slot_language(
    syntax: &mut SyntaxLayer,
    buffer_id: BufferId,
    path: Option<&Path>,
    content: Option<&str>,
    ec_opts: &Options,
    settings: &mut hjkl_engine::Settings,
) {
    // Non-blocking: returns immediately; Loading case is handled by
    // poll_grammar_loads each tick. Detection runs through the filetype seam
    // (`hjkl_lang::detect`): known basename → extension → modeline `ft=` →
    // shebang. The modeline step honours the same `modeline`/`modelines`
    // settings `layered_options` used.
    if let Some(p) = path {
        let opts = DetectOptions {
            modeline: ec_opts.modeline,
            modelines: ec_opts.modelines as usize,
        };
        match syntax.detect_language(p, content, &opts) {
            Some(lang) => {
                // Mirror the detected language onto the engine's filetype
                // setting so filetype-aware features (comment-continuation,
                // `gcc` toggle, `:set commentstring` defaults, modeline knobs)
                // light up automatically on file open. Attach by name — the
                // detected name may not be derivable from the path alone.
                settings.filetype.clone_from(&lang);
                let _ = syntax.set_language_by_name(buffer_id, &lang);
            }
            None => {
                let _ = syntax.set_language_for_path(buffer_id, p);
            }
        }
    }
}

impl App {
    /// `hjkl -` (vim/nvim `-`): load piped stdin `text` into the active
    /// buffer, which stays unnamed (`[No Name]`, `filename == None`) exactly
    /// like `vim -`. Cursor lands at the top of the buffer, matching vim.
    ///
    /// Clears `start_screen` — without this the splash (rendered by
    /// `render/mod.rs` whenever `start_screen.is_some()`, covering the whole
    /// buffer area) would hide the just-loaded content until the user's
    /// first keypress dismisses it (see `event_loop::handle_key`).
    pub(crate) fn load_stdin_buffer(&mut self, text: &str) {
        self.start_screen = None;
        let idx = self.active_index();
        self.set_content_undoable_for_slot(idx, text);
        self.active_editor_mut().jump_cursor(0, 0);
        self.sync_after_engine_mutation();
    }

    /// Public entry point for loading an extra file from the CLI into a new
    /// slot without switching the active buffer. Used by `open_files` to handle
    /// `hjkl a.rs b.rs c.rs` — slots 1…N are populated here after `App::new`
    /// opens slot 0.
    pub fn open_extra(&mut self, path: PathBuf) -> Result<(), String> {
        let idx = self.open_new_slot(path)?;
        // Run the swap crash-recovery / multi-instance lock check for this
        // CLI-opened slot, same as the startup slot 0 and `:e`. Without this,
        // `hjkl a b c` skipped the check for every file after the first —
        // leaving locked secondaries editable (#185). When not locked / not
        // recovering, arm the swap so the lock exists immediately.
        let recovering = self.check_recovery_on_open(idx);
        if !recovering {
            self.arm_swap_on_open(idx);
        }
        Ok(())
    }
}
