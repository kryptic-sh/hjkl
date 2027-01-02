//! Building an [`App`]: the session switches, constructors and builders.

use super::{
    App,
    BufferSlot,
    MouseFlags,
    Origin,
    SearchDir,
    build_slot,
    explorer,
    keymap_build,
    mouse,
    picker_preview,
    window,
};
use crate::keymap_actions::AppAction;
use crate::syntax::{
    self,
    BufferId,
    SyntaxLayer,
};
use anyhow::Result;
use hjkl_app::git_worker::{
    BlameWorker,
    GitSignsWorker,
};
use hjkl_engine::CursorShape;
#[cfg(doc)]
use hjkl_engine::Options;
use hjkl_holler::HollerBus;
use hjkl_keymap::Keymap;
use std::collections::{
    HashMap,
    HashSet,
};
use std::path::PathBuf;
use std::time::Duration;

/// Session-level switches a non-interactive [`App`] can run without: swap
/// files, cross-session cursor/undo state, and the confined-policy read cap on
/// the command-line file. The TUI and `--nvim-api` keep everything on
/// ([`AppSession::FULL`]); `--headless` and `--embed` script Apps turn swap
/// and state off and read their command-line file whole
/// ([`AppSession::SCRIPT`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppSession {
    /// The App may own and write swap files.
    pub swapfiles: bool,
    /// Opening a slot reads a swap for crash recovery and live-PID locking.
    /// Independent of [`Self::swapfiles`]: vim's `-n` stops writing swaps but
    /// still reads them; `--headless` reads none.
    pub swap_recovery: bool,
    /// Loads restore and saves persist the cross-session cursor store and
    /// undofiles.
    pub persist_state: bool,
    /// Whether a slot's file read is capped by `rpc_read_cap` under the
    /// confined filesystem policy. `--embed` clears it for its command-line
    /// file (the launcher named it); every slot it opens later keeps it set.
    pub cap_restricted_read: bool,
}

impl AppSession {
    /// Everything on: the TUI and `--nvim-api`.
    pub const FULL: Self = Self {
        swapfiles: true,
        swap_recovery: true,
        persist_state: true,
        cap_restricted_read: true,
    };
    /// Swap files, swap recovery and cross-session state all off, and the
    /// command-line file read whole: `--headless` and `--embed`.
    pub const SCRIPT: Self = Self {
        swapfiles: false,
        swap_recovery: false,
        persist_state: false,
        cap_restricted_read: false,
    };
}

/// The icon set for the `icons` config value. A concrete mode applies as set;
/// `auto` (and anything unrecognized) is ASCII icons under ASCII glyphs and a
/// Nerd Font otherwise.
fn resolve_icon_mode(icons: &str, glyphs: capr::Glyphs) -> hjkl_icons::IconMode {
    hjkl_icons::IconMode::from_config(icons).unwrap_or_else(|| {
        if glyphs.is_ascii() {
            hjkl_icons::IconMode::Ascii
        } else {
            hjkl_icons::IconMode::Nerd
        }
    })
}

/// The syntax layer with the grammar directory and the theme it was built on.
/// Dropped in field order: the layer first.
struct SyntaxStack {
    syntax: SyntaxLayer,
    directory: std::sync::Arc<hjkl_lang::LanguageDirectory>,
    theme: crate::theme::AppTheme,
}

fn load_syntax_stack() -> Result<SyntaxStack> {
    // Load the app theme up front and build the syntax layer with the
    // override theme — so apps/hjkl renders with the website palette
    // (hjkl-bonsai's bundled DotFallbackTheme is left untouched
    // for other consumers).
    let theme = crate::theme::AppTheme::default_dark();
    let mut directory = hjkl_lang::LanguageDirectory::new()?;
    if hjkl_engine::policy::fs_restricted() {
        // Restricted RPC modes (`--nvim-api` / `--embed`): never let a
        // remote caller force a network clone+compile+dlopen on demand —
        // resolve grammars from the cache / on-disk tiers only.
        directory.set_allow_remote(false);
    }
    let directory = std::sync::Arc::new(directory);
    let syntax = syntax::layer_with_theme(theme.syntax.clone(), directory.clone());
    Ok(SyntaxStack {
        syntax,
        directory,
        theme,
    })
}

/// Load slot 0 from `filename`, or an empty one without it.
fn load_first_slot(
    syntax: &mut SyntaxLayer,
    buffer_id: BufferId,
    filename: Option<PathBuf>,
    swap_root: &hjkl_app::swap::SwapRoot,
    session: AppSession,
) -> Result<BufferSlot> {
    // App::new uses bundled config defaults; `build_app` in main.rs wires
    // the XDG-merged value via `with_config` after construction. For build_slot's
    // initial Options seed, the bundled defaults are correct because
    // tests never customize config and `build_app` re-applies overrides
    // via `apply_options` after `with_config`.
    let bootstrap_config = hjkl_app::config::Config::default();
    // No editor exists yet, so there is no live value to carry — the
    // config's own is the right seed for the first slot.
    build_slot(
        syntax,
        buffer_id,
        filename,
        &bootstrap_config,
        None,
        swap_root,
        session,
    )
    .map_err(|s| anyhow::anyhow!(s))
}

/// The banks window editors share: five across the whole session, and the
/// changelists, one for each buffer.
struct SharedBanks {
    registers: std::sync::Arc<std::sync::Mutex<hjkl_engine::Registers>>,
    global_marks: std::sync::Arc<std::sync::Mutex<hjkl_engine::GlobalMarks>>,
    last_substitute: std::sync::Arc<std::sync::Mutex<Option<hjkl_engine::SubstituteCmd>>>,
    abbrevs: std::sync::Arc<std::sync::Mutex<Vec<hjkl_engine::Abbrev>>>,
    search: std::sync::Arc<std::sync::Mutex<hjkl_engine::SearchBank>>,
    change_banks: HashMap<u64, std::sync::Arc<std::sync::Mutex<hjkl_engine::ChangeBank>>>,
}

impl SharedBanks {
    /// Empty banks, with the changelist of `buffer_id` already seeded.
    fn new(buffer_id: BufferId) -> Self {
        // App-wide shared banks — one `Arc` for the whole session, wired
        // into every window editor identically by `reconcile_window_editors`
        // (called by `new_inner`). No editor exists yet at this point (#151
        // Stage 2b removed the slot bridge editor), so there is nothing to wire
        // these into until then.
        let shared_registers: std::sync::Arc<std::sync::Mutex<hjkl_engine::Registers>> =
            std::sync::Arc::new(std::sync::Mutex::new(hjkl_engine::Registers::default()));

        // Same treatment for uppercase (global) marks — session-global in
        // vim, so every editor must share one bank from the start.
        let shared_global_marks: std::sync::Arc<std::sync::Mutex<hjkl_engine::GlobalMarks>> =
            std::sync::Arc::new(std::sync::Mutex::new(hjkl_engine::GlobalMarks::new()));

        // Same treatment for the last `:s` command — session-global in vim,
        // so every editor must share one bank from the start.
        let shared_last_substitute: std::sync::Arc<
            std::sync::Mutex<Option<hjkl_engine::SubstituteCmd>>,
        > = std::sync::Arc::new(std::sync::Mutex::new(None));

        // Same treatment for abbreviations — session-global in vim, so
        // every editor must share one bank from the start.
        let shared_abbrevs: std::sync::Arc<std::sync::Mutex<Vec<hjkl_engine::Abbrev>>> =
            std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));

        // Same treatment for the last search pattern (the `"/` register) —
        // session-global in vim, so every editor must share one bank from
        // the start (audit B2).
        let shared_search: std::sync::Arc<std::sync::Mutex<hjkl_engine::SearchBank>> =
            std::sync::Arc::new(std::sync::Mutex::new(hjkl_engine::SearchBank::default()));

        // Per-buffer changelist bank (audit B3). UNLIKE the banks above —
        // one Arc shared by the whole app session — this one is keyed by
        // `buffer_id`: seed the map with slot 0's bank up front so the
        // invariant "every editor's change_bank Arc == change_banks[its
        // buffer_id]" holds from the very first keystroke, before any
        // buffer switch runs `change_bank_for`.
        let mut change_banks: std::collections::HashMap<
            u64,
            std::sync::Arc<std::sync::Mutex<hjkl_engine::ChangeBank>>,
        > = std::collections::HashMap::new();
        change_banks.insert(
            buffer_id,
            std::sync::Arc::new(std::sync::Mutex::new(hjkl_engine::ChangeBank::default())),
        );
        Self {
            registers: shared_registers,
            global_marks: shared_global_marks,
            last_substitute: shared_last_substitute,
            abbrevs: shared_abbrevs,
            search: shared_search,
            change_banks,
        }
    }
}

/// Seed `"%` with the initial buffer's filename so `<C-r>%` / `"%p`
/// work from the first keystroke without requiring a buffer switch.
/// Written straight into the bank — no editor needed for a register op.
fn seed_filename_register(
    shared_registers: &std::sync::Mutex<hjkl_engine::Registers>,
    slot: &BufferSlot,
) {
    let fname = slot
        .filename
        .as_deref()
        .map(|p| p.to_string_lossy().into_owned());
    shared_registers.lock().unwrap().set_filename(fname);
}

/// The app keymap with the bundled chord timeout.
fn default_app_keymap(leader: char) -> Keymap<AppAction, hjkl_vim::Mode> {
    let mut km = keymap_build::build_app_keymap(leader);
    // Chord timeout MUST exceed the default which-key delay
    // (500 ms) or the same loop iteration that activates the
    // popup also auto-resolves the chord and clears it. The
    // canonical default is sourced from EditorConfig::default()
    // so there is a single source of truth; with_config
    // overrides this before the event loop starts.
    km.set_timeout(std::time::Duration::from_millis(
        hjkl_app::config::Config::default().editor.chord_timeout_ms,
    ));
    km
}

/// The explorer keymap with the bundled chord timeout.
fn default_explorer_keymap(leader: char) -> Keymap<AppAction, hjkl_vim::Mode> {
    let mut km = keymap_build::build_explorer_keymap(leader);
    km.set_timeout(std::time::Duration::from_millis(
        hjkl_app::config::Config::default().editor.chord_timeout_ms,
    ));
    km
}

impl App {
    /// Build a fresh [`App`], optionally loading `filename` from disk.
    ///
    /// - File found → content seeded into buffer, dirty = false.
    /// - File not found → buffer empty, filename retained, `is_new_file = true`.
    /// - Other I/O error → returns `Err` so main can print to stderr before
    ///   entering alternate-screen mode.
    ///
    /// `readonly` sets `:set readonly` on the editor options.
    /// `goto_line` (1-based) moves the cursor after load when `Some`.
    /// `search_pattern` triggers an initial search when `Some`.
    pub fn new(
        filename: Option<PathBuf>,
        readonly: bool,
        goto_line: Option<usize>,
        search_pattern: Option<String>,
    ) -> Result<Self> {
        Self::new_inner(
            filename,
            readonly,
            goto_line,
            search_pattern,
            false,
            AppSession::FULL,
        )
    }

    /// Build an [`App`] in non-interactive mode (e.g. `--nvim-api`), where no
    /// interactive crash-recovery prompt can be answered.
    pub fn new_non_interactive(filename: Option<PathBuf>) -> Result<Self> {
        Self::new_inner(filename, false, None, None, true, AppSession::FULL)
    }

    /// Build the non-interactive [`App`] for `--headless` script mode: no
    /// swap files are read or written (no recovery check on any open, no swap
    /// directory resolved) and cross-session cursor/undo state is neither
    /// read nor written. `--headless` runs one of these per file.
    pub(crate) fn new_script(filename: Option<PathBuf>) -> Result<Self> {
        Self::new_inner(filename, false, None, None, true, AppSession::SCRIPT)
    }

    /// The session switches a slot built now should use: the App's own swap
    /// switch (which `-n` / `disable_swapfiles` can turn off), its
    /// persisted-state switch and its swap-recovery switch.
    pub(super) fn session(&self) -> AppSession {
        AppSession {
            swapfiles: self.swapfile_enabled,
            swap_recovery: self.swap_recovery,
            persist_state: self.persist_state,
            // A slot opened by a command (`:e`, `:split`, …) under the
            // confined policy is client-named, so its read is capped.
            cap_restricted_read: true,
        }
    }

    fn new_inner(
        filename: Option<PathBuf>,
        readonly: bool,
        goto_line: Option<usize>,
        search_pattern: Option<String>,
        non_interactive: bool,
        session: AppSession,
    ) -> Result<Self> {
        let mut syntax_stack = load_syntax_stack()?;
        let buffer_id: BufferId = 1;
        let no_file = filename.is_none();
        // The app's default swap root: XDG, resolved per use. Tests replace
        // `app.swap_root` with an explicit root after construction; the first
        // slot's swap path (computed here) uses this same default.
        let swap_root = hjkl_app::swap::SwapRoot::Xdg;
        let mut slot = load_first_slot(
            &mut syntax_stack.syntax,
            buffer_id,
            filename,
            &swap_root,
            session,
        )?;

        let banks = SharedBanks::new(buffer_id);

        seed_filename_register(&banks.registers, &slot);

        // Apply readonly after the slot is built — override the single field
        // here when requested. Writes the settings TEMPLATE directly (no
        // editor exists yet); `reconcile_window_editors` (below) copies it
        // into the initial window's editor. Must NOT go through
        // `apply_options(&Options { readonly: true, ..default() })`: that
        // resets every other option (editorconfig/modeline overlays, the
        // detected `filetype`) back to the SPEC default.
        if readonly {
            slot.settings.readonly = true;
        }

        let start_screen = if no_file {
            Some(crate::start_screen::new_with_theme(&syntax_stack.theme))
        } else {
            None
        };

        let mut app = Self::assemble(
            slot,
            syntax_stack,
            banks,
            start_screen,
            swap_root,
            session,
            non_interactive,
        );
        // Build the per-window view editor for the initial window (#151 Phase D).
        app.reconcile_window_editors();

        app.place_initial_cursor(goto_line, search_pattern);

        // Check for crash recovery on the initial file slot (#185).
        // If no recovery prompt is needed, arm the PID-lock swap immediately so
        // a concurrent second open of the same file sees it (even on unmodified
        // buffers). Crashes/kills leave the swap behind for recovery; graceful
        // exits remove it via cleanup_swaps_on_exit.
        if session.swap_recovery && !no_file {
            let recovery = app.check_recovery_on_open(0);
            if !recovery {
                app.arm_swap_on_open(0);
            }
        }
        Ok(app)
    }

    /// The App over its already built parts, with one window on `slot` and no
    /// window editor yet.
    fn assemble(
        slot: BufferSlot,
        syntax_stack: SyntaxStack,
        banks: SharedBanks,
        start_screen: Option<crate::start_screen::StartScreen>,
        swap_root: hjkl_app::swap::SwapRoot,
        session: AppSession,
        non_interactive: bool,
    ) -> Self {
        let SyntaxStack {
            syntax,
            directory,
            theme,
        } = syntax_stack;
        let SharedBanks {
            registers: shared_registers,
            global_marks: shared_global_marks,
            last_substitute: shared_last_substitute,
            abbrevs: shared_abbrevs,
            search: shared_search,
            change_banks,
        } = banks;

        // Single window pointing at slot 0. Its view editor is built by
        // `reconcile_window_editors()` (called by `new_inner`).
        let initial_window = window::Window::new(0);

        let default_leader = hjkl_app::config::Config::default().editor.leader;
        Self {
            slots: vec![slot],
            windows: vec![Some(initial_window)],
            window_folds: std::collections::HashMap::new(),
            last_fold_sync: None,
            colorcolumn_memo: (String::new(), Vec::new()),
            window_editors: std::collections::HashMap::new(),
            tabs: vec![window::Tab::new(window::LayoutTree::Leaf(0), 0)],
            active_tab: 0,
            next_window_id: 1,
            next_buffer_id: 2,
            prev_active: None,
            // Window 0 exists and is regular at startup; recorded here so
            // opening the explorer before any focus change still has a
            // last-regular target.
            last_regular_window: Some(0),
            exit_requested: false,
            bus: HollerBus::new(),
            info_popup: None,
            command_field: None,
            command_prompt_origin: Origin::Typed,
            key_route_origin: Origin::Typed,
            in_key_feed: false,
            keymap_chord_origin: Origin::Typed,
            command_completion_range: None,
            theme_preview_restore: None,
            filter_field: None,
            filter_pending_range: None,
            search_field: None,
            picker: None,
            explorer_render_cache: explorer::ExplorerRenderCache::default(),
            config_path: None,
            git_confirm: None,
            explorer_trash: Vec::new(),
            icon_mode: hjkl_icons::IconMode::default(),
            glyphs: capr::Glyphs::Unicode,
            pending_count: hjkl_vim::CountAccumulator::new(),
            g_chord_explicit_count: false,
            search_dir: SearchDir::Forward,
            last_cursor_shape: CursorShape::Block,
            syntax,
            git_worker: GitSignsWorker::new(),
            blame_worker: BlameWorker::new(),
            format_worker: hjkl_mangler::FormatWorker::spawn(),
            format_pending: HashSet::new(),
            directory,
            theme,
            preview_highlighters: std::sync::Mutex::new(picker_preview::PreviewCache::default()),
            syntax_enabled: true,
            search_count_cache: std::cell::RefCell::new(None),
            // Seed the first-frame recompute via the event-loop's drain
            // flush so render::frame doesn't need a redundant sync parse.
            pending_recompute: true,
            // First frame must draw — the loop's gate starts dirty.
            needs_draw: true,
            last_synced_syntax_view: None,
            config: hjkl_app::config::Config::default(),
            swap_root,
            start_screen,
            lsp: None,
            lsp_state: HashMap::new(),
            lsp_next_request_id: 0,
            lsp_pending: HashMap::new(),
            lsp_pending_seen_at: HashMap::new(),
            registers: shared_registers,
            global_marks: shared_global_marks,
            last_substitute: shared_last_substitute,
            abbrevs: shared_abbrevs,
            search: shared_search,
            change_banks,
            completion: None,
            pending_code_actions: Vec::new(),
            pending_code_actions_encoding: hjkl_lsp::PositionEncoding::default(),
            pending_ctrl_x: false,
            pending_prefix_at: None,
            which_key_active: false,
            which_key_sticky: false,
            chord_history: Vec::new(),
            suppress_open_notice: false,
            non_interactive,
            which_key_enabled: true,
            which_key_delay: std::time::Duration::from_millis(500),
            user_keymap_records: Vec::new(),
            replay_depth: 0,
            suppress_user_maps: false,
            macro_replay: None,
            // Default to bundled config's value; `build_app` overrides via
            // with_config before mouse capture is enabled.
            mouse_enabled: hjkl_app::config::Config::default().editor.mouse,
            mouse_flags: MouseFlags::all(),
            app_keymap: default_app_keymap(default_leader),
            explorer_keymap: default_explorer_keymap(default_leader),
            anvil_pool: hjkl_anvil::InstallPool::new(),
            anvil_handles: HashMap::new(),
            anvil_log: HashMap::new(),
            anvil_registry: hjkl_anvil::Registry::embedded().ok(),
            pending_state: None,
            last_ex_command: None,
            ex_history: Vec::new(),
            search_history_forward: Vec::new(),
            search_history_backward: Vec::new(),
            prompt_history_index: None,
            prompt_user_input: None,
            cmdline_win: None,
            mouse_click_tracker: mouse::MouseClickTracker::new(),
            context_menu: None,
            hover_popup: None,
            hover_render_cache: hjkl_hover_tui::HoverRenderCache::new(),
            info_render_cache: hjkl_info_popup_tui::InfoRenderCache::new(),
            hover_timer: None,
            border_drag: None,
            indent_flash: None,
            force_clear_screen: false,
            debug_mode: false,
            confirming_substitute: None,
            pending_recovery: None,
            recovery_queue: std::collections::VecDeque::new(),
            discard_unsaved: false,
            pending_disk_change: None,
            diff_windows: Vec::new(),
            diff_cache: None,
            last_input_at: std::time::Instant::now(),
            blame_prev_cursor: None,
            blame_cursor_moved_at: std::time::Instant::now(),
            colorscheme: "dark".to_string(),
            theme_transparent: false,
            fs_watch: None,
            scroll_anim: None,
            hop: None,
            quickfix: hjkl_quickfix::QfList::new(),
            loclist: hjkl_quickfix::QfList::new(),
            quickfix_older: Vec::new(),
            quickfix_newer: Vec::new(),
            loclist_older: Vec::new(),
            loclist_newer: Vec::new(),
            nvim_gvars: std::collections::HashMap::new(),
            nvim_bvars: std::collections::HashMap::new(),
            nvim_wvars: std::collections::HashMap::new(),
            last_frame_rect: None,
            swapfile_enabled: session.swapfiles,
            persist_state: session.persist_state,
            swap_recovery: session.swap_recovery,
            buffer_words_cache: None,
        }
    }

    /// Apply `+N` and `+/pattern` to the initial window and reveal its cursor.
    fn place_initial_cursor(&mut self, goto_line: Option<usize>, search_pattern: Option<String>) {
        // +N line jump / +/pattern initial search — now that the initial
        // window's editor exists, drive it directly (#151 Stage 2b: this
        // used to run on the slot bridge editor before any window existed,
        // relying on `reconcile_window_editors` to copy the resulting
        // cursor/scroll into the window; now it runs after reconcile, on
        // the window editor itself, which is simpler and needs no copy).
        //
        // +N line jump — 1-based, clamp to buffer.
        if let Some(n) = goto_line {
            self.active_editor_mut().goto_line(n);
        }
        // +/pattern initial search — compile the pattern and set it.
        if let Some(pat) = search_pattern {
            match regex::Regex::new(&pat) {
                Ok(re) => {
                    self.active_editor_mut().set_search_pattern(Some(re));
                    self.active_editor_mut().search_advance_forward(false);
                    // search_advance_forward moves the cursor without
                    // going through vim::step's end-of-step scrolloff
                    // hook, so the editor's viewport stays at row 0.
                    // Reveal the cursor here so the focused window's
                    // initial top_row (read below) picks up the scroll.
                    self.active_editor_mut().ensure_cursor_in_scrolloff();
                    // Persist direction so a subsequent `n` repeats
                    // forward; without this, vim.last_search_forward
                    // stays at its bool default (false) and `n` jumps
                    // backward as if `?pat<CR>` had been typed.
                    self.active_editor_mut().set_last_search(Some(pat), true);
                }
                Err(e) => {
                    eprintln!(
                        "hjkl: bad search pattern: {}",
                        crate::printable::message(&e.to_string())
                    );
                }
            }
        }

        // Reveal the cursor on the initial window. `build_slot` may have
        // restored a cross-session cursor that sits off-screen, and
        // nothing above scrolled to it unless `+N` / `+/pat` ran. This is a
        // no-op when the cursor is already visible (the default (0,0), or after
        // a `+N` jump / initial search which reveal themselves).
        self.active_editor_mut().ensure_cursor_in_scrolloff();
    }

    /// Set the resolved glyph set. `icons = "auto"` follows it, so the icon
    /// set is re-resolved here; [`Self::with_config`] does the same from the
    /// glyphs already set, so the two calls work in either order.
    pub fn with_glyphs(mut self, glyphs: capr::Glyphs) -> Self {
        self.glyphs = glyphs;
        self.icon_mode = resolve_icon_mode(&self.config.editor.icons, glyphs);
        self
    }

    /// Replace the user config (typically loaded by `load_user_config` from
    /// the XDG path or `--config <PATH>`) and re-apply config-derived
    /// [`Options`] to every already-open slot.
    ///
    /// `App::new` constructs slot 0 with bootstrap defaults before any
    /// user config is wired, so without this re-application a user
    /// override of `editor.tab_width` / `editor.expandtab` would only
    /// affect *subsequent* slots (`:e`, `open_extra`). The re-applied
    /// `Options` seed is overlaid by `.editorconfig` per-path so project
    /// rules still take precedence over user-config fallbacks.
    ///
    /// Readonly state on each slot is preserved.
    pub fn with_config(mut self, config: hjkl_app::config::Config) -> Self {
        self.mouse_enabled = config.editor.mouse;
        self.which_key_enabled = config.which_key.enabled;
        self.which_key_delay = std::time::Duration::from_millis(config.which_key.delay_ms);
        // Rebuild the app keymap with the configured leader and timeout.
        //
        // Chord timeout (vim `timeoutlen`) must be strictly greater than
        // `which_key.delay_ms`, otherwise the same event-loop iteration
        // that activates the popup also resolves the chord and clears it
        // — the popup never paints.
        if config.editor.chord_timeout_ms <= config.which_key.delay_ms {
            tracing::warn!(
                chord_timeout_ms = config.editor.chord_timeout_ms,
                which_key_delay_ms = config.which_key.delay_ms,
                "chord_timeout_ms ({}) <= which_key.delay_ms ({}); chord-resolve race may re-emerge",
                config.editor.chord_timeout_ms,
                config.which_key.delay_ms,
            );
        }
        let leader = config.editor.leader;
        let timeout = Duration::from_millis(config.editor.chord_timeout_ms);
        self.app_keymap = keymap_build::build_app_keymap(leader);
        self.app_keymap.set_timeout(timeout);
        self.explorer_keymap = keymap_build::build_explorer_keymap(leader);
        self.explorer_keymap.set_timeout(timeout);
        // Resolve the icon set (explorer and tabline). Explicit modes apply
        // directly; `auto` (and anything unrecognized) follows the glyph mode:
        // ASCII icons on an ASCII terminal, otherwise a Nerd Font is assumed —
        // terminals can't be probed for font/glyph coverage, so
        // `icons=unicode`/`ascii` is the reliable fallback for non-Nerd setups.
        self.icon_mode = resolve_icon_mode(&config.editor.icons, self.glyphs);
        // Terminal-background painting (#303): store the transparent flag so
        // `render/mod.rs` can decide whether to fill the editor bg. The theme
        // itself is applied by `build_app` via `apply_named_theme` from
        // `config.theme.name`.
        self.theme_transparent = config.theme.transparent;
        self.config = config;
        for idx in 0..self.slots.len() {
            let slot = &mut self.slots[idx];
            let was_readonly = slot.is_readonly();
            // Read-modify-apply off the slot's LIVE settings, not
            // `Options::default()`: this runs after `build_slot` has already
            // folded in the editorconfig + modeline overlays and the detected
            // `filetype`, and `Settings::apply_options` writes every field it
            // is handed. Seeding from the default would reset all of that.
            let mut opts = slot.settings().to_options();
            self.config.options.apply_to_options(&mut opts);
            // `readonly` is buffer-local and not part of `[options]`, so it is
            // restored from the live slot rather than the config.
            opts.readonly = was_readonly;
            if let Some(p) = slot.filename.as_ref() {
                hjkl_app::editorconfig::overlay_for_path(&mut opts, p);
            }
            // Update the settings TEMPLATE so any future window opened on
            // this slot inherits the re-applied config (#151 Stage 2b — no
            // slot bridge editor to hold this anymore).
            slot.settings_mut().apply_options(&opts);
            // The `:set` options with no `Options` counterpart travel
            // separately — `apply_options` above cannot carry them.
            self.config.options.apply_to_settings(slot.settings_mut());
            // Also push it into every window ALREADY showing this slot, for
            // immediate effect (mirrors the readonly-swap-lock dual-write in
            // `recovery::check_recovery_on_open`).
            for wid in self.windows_for_slot(idx) {
                if let Some(ed) = self.window_editors.get_mut(&wid) {
                    ed.apply_options(&opts);
                    self.config.options.apply_to_settings(ed.settings_mut());
                }
            }
        }
        self
    }

    /// Record where the active config file lives (or would live), so
    /// interactive dock resizes (`<C-w><`/`<C-w>>`, border-drag) know where
    /// to persist via `hjkl_config::write_key_at`.
    ///
    /// `build_app` calls this with the same path `hjkl_app::config::load`/
    /// `load_from` resolved (the XDG default or an explicit `--config`
    /// override) right alongside `with_config`. Tests that exercise
    /// persistence call it with a tempfile path; tests that don't care about
    /// persistence can skip it — [`App::persist_dock_width`] silently no-ops
    /// without a path.
    pub fn with_config_path(mut self, path: PathBuf) -> Self {
        self.config_path = Some(path);
        self
    }

    /// Attach an `LspManager` to the app. Call after `with_config`. Iterates
    /// the existing slots and attaches each one whose filename matches a
    /// known language and whose language has a configured server — fixes the
    /// startup case where slot 0 was built before `with_lsp` was wired and
    /// would otherwise miss its `didOpen`.
    pub fn with_lsp(mut self, lsp: hjkl_lsp::LspManager) -> Self {
        self.lsp = Some(lsp);
        for idx in 0..self.slots.len() {
            self.lsp_attach_buffer(idx);
        }
        self
    }
}

#[cfg(test)]
mod icon_mode_tests {
    use super::resolve_icon_mode;
    use capr::Glyphs;
    use hjkl_icons::IconMode;

    #[test]
    fn auto_follows_the_glyphs() {
        assert_eq!(resolve_icon_mode("auto", Glyphs::Ascii), IconMode::Ascii);
        assert_eq!(resolve_icon_mode("auto", Glyphs::Unicode), IconMode::Nerd);
    }

    #[test]
    fn explicit_icons_are_unchanged_by_the_glyphs() {
        for glyphs in [Glyphs::Ascii, Glyphs::Unicode] {
            assert_eq!(resolve_icon_mode("nerd", glyphs), IconMode::Nerd);
            assert_eq!(resolve_icon_mode("unicode", glyphs), IconMode::Unicode);
            assert_eq!(resolve_icon_mode("ascii", glyphs), IconMode::Ascii);
        }
    }

    #[test]
    fn with_glyphs_after_with_config_resolves_auto_icons_too() {
        let mut cfg = hjkl_app::config::Config::default();
        cfg.editor.icons = "auto".into();
        let app = super::App::new(None, false, None, None)
            .unwrap()
            .with_config(cfg)
            .with_glyphs(Glyphs::Ascii);
        assert_eq!(app.icon_mode, IconMode::Ascii);
    }

    #[test]
    fn with_config_uses_the_glyphs_set_before_it() {
        let mut cfg = hjkl_app::config::Config::default();
        cfg.editor.icons = "auto".into();
        let app = super::App::new(None, false, None, None)
            .unwrap()
            .with_glyphs(Glyphs::Ascii)
            .with_config(cfg);
        assert_eq!(app.icon_mode, IconMode::Ascii);
    }
}
