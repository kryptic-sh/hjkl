//! `App` — owns the editor + host, drives the event loop.

use hjkl_buffer::View;
use hjkl_engine::Host;
use hjkl_engine::{
    CoarseMode,
    CursorShape,
    Editor,
};
use hjkl_form::TextFieldEditor;
use hjkl_holler::HollerBus;
use hjkl_keymap::Keymap;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

/// How long the animated start screen stays up when nothing is typed.
///
/// Long enough to read the version and the `:e <file>` hint, short enough that
/// it is out of the way before anyone reaches for a key. A keypress still
/// dismisses it at once — this only bounds the do-nothing case.
pub const START_SCREEN_TTL: Duration = Duration::from_secs(2);

use crate::keymap_actions::AppAction;

use crate::host::TuiHost;
use crate::render::SearchCountCache;
use crate::syntax::{
    self,
    BufferId,
    SyntaxLayer,
};
use hjkl_app::git_worker::{
    BlameWorker,
    GitSignsWorker,
};
use std::collections::HashSet;

mod anvil_jobs;
mod banks;
mod buffer_ops;
mod buffer_slot;
pub mod chord_routing;
mod colorscheme;
mod command_table;
mod confirm_substitute;
pub mod count_prefix;
mod diff;
pub mod diff_mode;
mod disk_baseline;
mod disk_change;
mod dispatch;
pub mod dock;
mod engine_actions;
pub mod event_loop;
mod ex_dispatch;
pub mod explorer;
mod focus;
mod format;
mod fs_watch;
pub mod git_hunks;
mod git_refresh;
pub mod hop;
mod indent_flash;
mod key_route;
pub mod keymap;
pub mod keymap_build;
mod load;
pub mod lsp_glue;
mod lsp_info;
mod macro_replay;
pub mod mappings_dispatch;
mod menu_actions;
pub mod mouse;
mod mouse_flags;
mod nvim_access;
mod origin;
mod outcome;
mod pending_actions;
mod picker_glue;
mod picker_preview;
mod pre_route;
mod prompt;
pub mod quickfix;
mod recovery;
mod run;
mod scroll_anim;
mod settle;
mod slot_removal;
mod startup;
mod swap_owner;
mod sync;
mod syntax_glue;
#[cfg(test)]
mod tests;
mod viewport_sync;
pub mod window;
mod window_editors;

use crate::completion::Completion;
use hjkl_info_popup::InfoPopup;

pub use buffer_slot::{
    BufKind,
    BufferFeatures,
    BufferSlot,
};
pub use confirm_substitute::ConfirmingSubstitute;
use diff_mode::DiffCacheEntry;
pub use disk_change::{
    DiskState,
    PendingDiskChange,
};
#[cfg(doc)]
pub use indent_flash::INDENT_FLASH_DURATION;
pub use indent_flash::IndentFlash;
pub use load::build_slot;
pub use lsp_glue::{
    DiagSeverity,
    HoverTimer,
    LspDiag,
    LspPendingRequest,
    LspServerInfo,
};
pub use mouse::{
    BorderDrag,
    SPLIT_MIN_SIZE_COLS,
    SPLIT_MIN_SIZE_ROWS,
};
pub use mouse_flags::{
    MouseFlags,
    mouse_enabled_for,
};
pub use origin::Origin;
pub use outcome::{
    BusMark,
    Outcome,
};
pub use prompt::CmdLineKind;
use prompt::CmdLineWindow;
pub use recovery::PendingRecovery;
pub use scroll_anim::ScrollAnim;
pub use startup::AppSession;

/// Height reserved for the status line at the bottom of the screen.
pub const STATUS_LINE_HEIGHT: u16 = 1;

/// Height of the unified top bar (buffers left, tabs right) at the top of the
/// screen, when shown (either more than one slot or more than one tab).
pub const TOP_BAR_HEIGHT: u16 = 1;

/// The mouse reports hjkl turns on: every press, release, drag, motion and
/// wheel event, in SGR's form — what crossterm's `EnableMouseCapture` turned
/// on, which the hover popups' motion tracking relies on.
pub const MOUSE_MODE: ttyr::terminal::Mode = ttyr::terminal::Mode::Mouse {
    tracking: ttyr::terminal::MouseTracking::Any,
    sgr: true,
};

/// Close glyph appended to every tab and buffer-line entry. 1 display column,
/// 3 UTF-8 bytes — all width math must use `.chars().count()`.
pub const TAB_CLOSE_GLYPH: char = '✕';

/// Resolve a path for buffer-list matching. Two paths that point to
/// the same file should compare equal here even when one is relative
/// and the other absolute. We try `canonicalize` first (only works for
/// files that exist on disk) and fall back to lexical absolutization
/// for new-file paths.
fn canon_for_match(p: &std::path::Path) -> PathBuf {
    if let Ok(c) = std::fs::canonicalize(p) {
        return c;
    }
    if p.is_absolute() {
        p.to_path_buf()
    } else if let Ok(cwd) = std::env::current_dir() {
        cwd.join(p)
    } else {
        p.to_path_buf()
    }
}

/// Re-exported from `hjkl_app::keymap_actions` — source of truth moved there.
pub use hjkl_app::keymap_actions::NavDir;
/// Re-exported from `hjkl_app::keymap_actions` — source of truth moved there.
pub use hjkl_app::keymap_actions::SearchDir;

/// Top-level application state. Everything the event loop and renderer need.
pub struct App {
    /// All open buffer slots. Never empty — always at least one slot.
    slots: Vec<BufferSlot>,
    /// Window list. Indexed by `WindowId`. Entries are `Option<AppWindow>`;
    /// closed windows are set to `None` so ids stay stable.
    /// Each `AppWindow` stores the per-window cursor/scroll snapshot
    /// (authoritative at all times). The slot editor's cursor/scroll are only
    /// synced on focus changes, not before every keypress.
    pub windows: Vec<Option<window::AppWindow>>,
    /// Per-window fold open/closed state, keyed by `WindowId` (window-level
    /// folds). The shared slot buffer only ever holds the *focused* window's
    /// fold set — it is installed on focus-in and saved back after dispatch via
    /// `sync_viewport_to_editor` / `sync_viewport_from_editor`. Unfocused
    /// windows render against their snapshot here. Kept app-side (not on the
    /// renderer-agnostic layout `Window`) so `hjkl-layout` stays buffer-free.
    /// `WindowId`s are monotonic and never reused, so stale entries can't
    /// collide; closed windows are pruned on the main close paths.
    pub window_folds: std::collections::HashMap<window::WindowId, Vec<hjkl_buffer::Fold>>,
    /// Cache key for the last `window_folds` snapshot taken by
    /// [`Self::sync_viewport_from_editor`]: `(window, buffer, fold_gen)` at
    /// the moment `window_folds[window]` was made to agree with that
    /// buffer's fold set. While the key still matches, the post-dispatch
    /// snapshot is provably redundant and is skipped — otherwise every
    /// keystroke paid a content lock plus a `Vec<Fold>` clone.
    ///
    /// Only ever holds the *focused* window's key, so no pruning is needed
    /// on window close: `WindowId`s are monotonic and never reused, so a
    /// key for a dead window can only ever miss, never falsely hit. The
    /// `BufferId` component is what makes `:e <other-file>` in the same
    /// window a miss even if the new buffer's `fold_gen` happens to match.
    last_fold_sync: Option<(window::WindowId, BufferId, u64)>,
    /// Memo for `colorcolumn`: the raw setting string it was parsed from and
    /// the sorted 1-based columns it parsed to. `colorcolumn` has no
    /// generation counter, so the string itself is the key — a short `String`
    /// comparison per window per frame instead of a re-split/parse/sort/dedup
    /// plus a fresh `Vec`. Single-entry: windows with differing values fall
    /// back to today's per-window parse, never worse.
    pub(crate) colorcolumn_memo: (String, Vec<u16>),
    /// Per-window editor, keyed by `WindowId` (#151 Phase D). Each is a
    /// [`View::new_view`] of its slot's shared `Buffer`, so it owns an
    /// independent cursor / viewport / vim FSM while editing the same document.
    /// Invariant: a key exists here iff `windows[id]` is `Some`. Content reads
    /// via any window editor on the same slot agree because they share the
    /// same `Arc<Mutex<Buffer>>` as [`BufferSlot::view`].
    pub(crate) window_editors: std::collections::HashMap<window::WindowId, Editor<View, TuiHost>>,
    /// All open tabs. Each tab owns its own layout tree + focused window.
    /// Never empty — always at least one tab.
    pub tabs: Vec<window::Tab>,
    /// Index of the currently active tab into `tabs`.
    pub active_tab: usize,
    /// Counter for the next fresh `WindowId`.
    next_window_id: window::WindowId,
    /// Monotonic counter for fresh `BufferId`s. Slot 0 takes id 1; new
    /// slots created via `:e <new-path>` or replacements after `:bd` on
    /// the last slot consume the next value.
    next_buffer_id: BufferId,
    /// `buffer_id` of the alternate buffer, the one shown before the most
    /// recent `switch_to`. `<C-^>` / `:b#` jump to it.
    pub prev_active: Option<u64>,
    /// The most recently focused REGULAR editor window (see
    /// [`Self::window_is_regular`]). Buffer-open paths triggered from a
    /// special pane (picker while the explorer is focused, explorer tree
    /// open) route the file here so special windows never get hijacked by
    /// file buffers. May be stale (closed window / other tab) —
    /// [`Self::editor_target_window`] validates before use.
    pub(crate) last_regular_window: Option<window::WindowId>,
    /// Set to `true` when the FSM or Ctrl-C wants to quit.
    pub exit_requested: bool,
    /// Notification bus — collects all info/warn/error toasts pushed during
    /// this session. Replaces the old single-slot `status_message` field.
    /// Rendered as a floating stack in the top-right corner by
    /// `hjkl_holler_tui::render_active`.
    pub bus: HollerBus,
    /// Multi-line info popup (e.g. from `:reg`, `:marks`, `:jumps`,
    /// `:changes`, or the K-key LSP hover path). When `Some`, rendered as a
    /// centered overlay; any keypress dismisses it without dispatching to the
    /// editor.
    pub info_popup: Option<InfoPopup>,
    /// Active `:` command input. `Some` while the user is typing an ex
    /// command. Backed by a vim-grammar [`TextFieldEditor`] so motions
    /// (h/l/w/b/dw/diw/...) work inside the prompt.
    pub command_field: Option<TextFieldEditor>,
    /// Who opened the active `:` command field: [`Origin::Typed`] for a typed
    /// `:`, [`Origin::Mapping`] or [`Origin::Macro`] for one a mapping's rhs or
    /// a macro replay opened. The line runs with this origin on Enter, and the
    /// field resets it to `Typed` when it closes.
    pub(crate) command_prompt_origin: Origin,
    /// Origin of the key [`Self::feed_key`] is routing right now. Prompt-opening
    /// actions stamp it on the prompt they open, so the prompt runs its line as
    /// the origin whose keys answer it (typed keys stay typed, a mapping stays
    /// a mapping, a macro stays a macro) even though a typed key's keymap
    /// action runs as `Internal`.
    pub(crate) key_route_origin: Origin,
    /// Whether [`Self::feed_key`] is routing a key right now. A prompt opened
    /// during a key feed is driven by the keys of the feed origin
    /// ([`Self::key_route_origin`]); outside a feed the action's own origin
    /// decides.
    pub(crate) in_key_feed: bool,
    /// The origin of the key that left a keymap chord prefix pending (the
    /// last key that resolved to `Pending`/`Ambiguous`). A chord resolved by
    /// the which-key timeout runs its action with this origin instead of the
    /// `Internal` origin of the completion path, so a timed-out `/` or `:`
    /// binding still opens its prompt as the key that typed it. Reset to
    /// `Typed` when the prefix clears.
    pub(crate) keymap_chord_origin: Origin,
    /// Byte replace-range in the command field for the active `:` completion
    /// popup. Set whenever the popup is populated; cleared when the prompt
    /// closes or the popup is dismissed. The accept path uses this to know
    /// which token to replace in the field text.
    pub(crate) command_completion_range: Option<std::ops::Range<usize>>,
    /// Colorscheme in effect before the `:colorscheme` completion popup began
    /// previewing, so leaving the prompt without running the command puts it
    /// back. `Some` only while a preview is applied.
    pub(crate) theme_preview_restore: Option<String>,
    /// Active `!` filter prompt. `Some` while the user is typing a shell
    /// command after a `!{motion}` or `!!` operator. Paired with
    /// `filter_pending_range` which holds the row range to filter.
    pub(crate) filter_field: Option<hjkl_form::TextFieldEditor>,
    /// Row range `(top, bot)` (inclusive) waiting for a shell command from
    /// the `!` filter prompt. Set when `filter_field` opens; cleared on
    /// submit or cancel.
    pub(crate) filter_pending_range: Option<(usize, usize)>,
    /// Active `/` (forward) / `?` (backward) search prompt.
    pub search_field: Option<TextFieldEditor>,
    /// Active picker overlay (file, buffer, grep, …).
    pub picker: Option<crate::picker::Picker>,
    /// `dirty_gen`-keyed cache of the explorer's text-derived render data
    /// (whole-buffer text, line index, conceals, parsed overlay tree). Without
    /// it the renderer redid all four whole-buffer passes on every frame the
    /// explorer was visible. See [`explorer::ExplorerRenderCache`].
    ///
    /// Stays app-level (not per-tab) deliberately: it is a pure `dirty_gen`
    /// memo of one explorer buffer's render derivation, so at worst a tab
    /// switch between two open explorers costs one rebuild.
    pub(crate) explorer_render_cache: explorer::ExplorerRenderCache,
    /// Resolved path of the user's config file, as loaded by `main` (either
    /// the XDG default or an explicit `--config <PATH>`). `None` when no
    /// config file exists yet (bundled-defaults-only) or in tests that never
    /// call `with_config_path`. Used to write back interactive dock resizes
    /// via `hjkl_config::write_key_at` — set once via `with_config_path`,
    /// same lifecycle as `with_config`.
    pub(crate) config_path: Option<PathBuf>,
    /// Pending explorer git-discard confirmation. `None` when not confirming.
    /// Carries the absolute path of the node whose worktree changes will be
    /// discarded when the user presses `y`.
    pub(crate) explorer_git_discard_confirm: Option<std::path::PathBuf>,
    /// Entries the explorers moved to the trash, as `(original_file_name,
    /// trash_path)`. A create of that name restores the newest, which makes
    /// `dd` + `p` a move. One for the app, so that a cut can be pasted into
    /// another tab's explorer, or into one opened again.
    pub(crate) explorer_trash: Vec<(String, std::path::PathBuf)>,
    /// Resolved icon set for the explorer and the tabline (Nerd / Unicode /
    /// Ascii), from the `icons` config setting; `auto` follows [`Self::glyphs`].
    pub(crate) icon_mode: hjkl_icons::IconMode,
    /// Resolved glyph set (`--glyph-mode` / `HJKL_GLYPH_MODE` / `glyph_mode`).
    /// When ASCII, `render::frame` maps every drawn cell to ASCII as its last
    /// step, and `icons = "auto"` picks the ASCII icon set.
    pub(crate) glyphs: capr::Glyphs,
    /// Buffered digit-prefix count for an app-level count prefix (e.g. `5` in
    /// `5gt`). Accumulated in Normal mode when no chord prefix is active.
    /// Digits are replayed to the engine when the non-digit key is
    /// engine-handled, or consumed when the key is app-handled.
    pub pending_count: hjkl_vim::CountAccumulator,
    /// True iff the in-flight `g<x>` chord was preceded by an explicit
    /// digit-prefix count (e.g. the `2` in `2gt`), as opposed to no count at
    /// all (bare `gt`). `{count}gt` in vim is an *absolute* tab-page jump
    /// while bare `gt` is *relative* (next, with wrap) — by the time the
    /// second chord key resolves, `pending_count` has already been consumed
    /// into `PendingState::AfterG`'s count field (which defaults explicit-1
    /// and implicit-none to the same `1`), so this flag is captured earlier,
    /// at `BeginPendingAfterG` time, to preserve the distinction (#audit-r2).
    pub(crate) g_chord_explicit_count: bool,
    /// Direction of the active `search_field`.
    pub search_dir: SearchDir,
    /// Last cursor shape we emitted to the terminal.
    last_cursor_shape: CursorShape,
    /// Tree-sitter syntax highlighting layer. Owns the worker thread + the
    /// active theme. Multiplexed by BufferId.
    syntax: SyntaxLayer,
    /// Background worker for git diff-sign computation.
    git_worker: GitSignsWorker,
    /// Background worker for git blame computation.
    pub(crate) blame_worker: BlameWorker,
    /// Background worker for external formatter invocations (`=` / `==`).
    /// Moves blocking subprocess calls off the UI thread (#118).
    pub(crate) format_worker: hjkl_mangler::FormatWorker,
    /// View ids for which a format job is currently in-flight.
    /// Used to show a "formatting…" status indicator and to skip redundant
    /// submits (the worker's per-buffer dedup is the hard guarantee; this
    /// set is advisory UI state).
    pub(crate) format_pending: HashSet<BufferId>,
    /// Shared grammar resolver. `Arc` so the syntax layer and every picker
    /// source point at the same in-memory `Grammar` cache (one dlopen +
    /// query parse per language, app-wide).
    pub directory: std::sync::Arc<hjkl_lang::LanguageDirectory>,
    /// App-wide theme (UI chrome + syntax). Loaded once at startup from
    /// `themes/{ui,syntax}-dark.toml` baked via include_str!.
    pub theme: crate::theme::AppTheme,
    /// When `true`, the editor text-area + gutter are left unpainted so the
    /// terminal's own background shows through (`[theme] transparent = true`).
    /// Threaded into `BufferView::background` by `render/text_view.rs`. Set from config in
    /// [`Self::with_config`]; default `false`.
    pub theme_transparent: bool,
    /// Per-language `Highlighter` cache used by the picker preview pane
    /// (computed via [`Self::preview_spans_for`]), plus the retained parse
    /// for the preview currently on screen. Centralised here so every
    /// preview source — files, rg results, open buffers, git diff rows —
    /// shares one parser per language for the session. The editor's own
    /// syntax pipeline lives on `syntax`; this is for the preview-only
    /// highlight path.
    pub(crate) preview_highlighters: std::sync::Mutex<picker_preview::PreviewCache>,
    /// Toggled by `:syntax on|off`. When false, the bonsai syntax pipeline
    /// is bypassed: spans stay empty, no render_viewport fires, and
    /// `recompute_and_install` returns immediately. Re-enabling re-attaches
    /// the language for every slot's path and triggers a fresh recompute.
    /// Default `true` — vim parity.
    pub syntax_enabled: bool,
    /// Cache for `render::status_line::search_count` — keyed by buffer id, dirty_gen and
    /// pattern text (NOT the cursor), so the document scan re-runs only on
    /// an edit, a buffer switch or a pattern change. Without this the status
    /// line scans the whole document on every render — 50 %+ of CPU on big
    /// files with an active `/` pattern (per samply).
    pub(crate) search_count_cache: std::cell::RefCell<Option<SearchCountCache>>,
    /// Set when an event handler decided a `recompute_and_install` is
    /// needed but deferred it to coalesce. The main event loop runs the
    /// recompute once after the event-drain loop ends, so a burst of
    /// mouse-scroll events fires one sync query instead of N.
    pub(crate) pending_recompute: bool,
    /// Repaint gate for the event loop. Set whenever anything the renderer
    /// reads changed — an input event (key/mouse/resize/paste/focus), async
    /// poll output (LSP events, git signs/blame, grammar loads, format
    /// results, anvil jobs, fs-watch reloads), a timeout-triggered UI change
    /// (which-key popup, chord resolution, hover popup show/expiry, indent
    /// flash end, start-screen expiry), a viewport/size change, or the
    /// per-tick recompute flush. The loop draws only when this is set (or a
    /// wall-clock-driven element is animating — see
    /// `App::frame_is_time_animated`), so a purely idle poll with no state
    /// change skips the terminal redraw entirely, then clears the flag.
    pub(crate) needs_draw: bool,
    /// `(buffer_id, viewport top_row, viewport height, content dirty_gen)` at
    /// the last syntax recompute driven by [`App::settle`]. Lets that hot path
    /// skip the tree-sitter viewport query on a pure cursor move (e.g. a mouse
    /// selection drag), which changes none of these — re-querying dominated the
    /// profile during mouse drags. `None` forces a recompute.
    pub(crate) last_synced_syntax_view: Option<(hjkl_lsp::BufferId, usize, u16, u64)>,
    /// User config (bundled defaults + optional XDG overrides). Tests
    /// receive `Config::default()` (the bundled values); main wires the
    /// XDG-merged value via [`Self::with_config`] before entering the
    /// event loop.
    pub config: hjkl_app::config::Config,
    /// Explicit swap directory (mirrors [`hjkl_app::trash::TrashRoot`]).
    /// Production default is [`hjkl_app::swap::SwapRoot::Xdg`] —
    /// `<XDG_CACHE_HOME>/hjkl/swap/`, resolved on each use. Tests inject
    /// [`hjkl_app::swap::SwapRoot::At`] so the swap dir never touches the
    /// process-global `XDG_CACHE_HOME` environment variable.
    pub swap_root: hjkl_app::swap::SwapRoot,
    /// Animated start screen shown when no file argument was given.
    /// Cleared (set to `None`) on the first keypress, or by
    /// [`Self::expire_start_screen`] once [`START_SCREEN_TTL`] has passed.
    pub start_screen: Option<crate::start_screen::StartScreen>,
    /// LSP subsystem handle. `None` when `config.lsp.enabled = false` (default).
    pub lsp: Option<hjkl_lsp::LspManager>,
    /// Tracks the state of running LSP servers. Populated/updated by
    /// `drain_lsp_events` on `ServerInitialized` / `ServerExited`.
    pub lsp_state: HashMap<hjkl_lsp::ServerKey, LspServerInfo>,
    /// Monotonic counter for allocating request ids sent to the LSP runtime.
    pub lsp_next_request_id: i64,
    /// Maps app-allocated request id → what the request was for, so the
    /// response handler knows how to act on the result.
    pub lsp_pending: HashMap<i64, LspPendingRequest>,
    /// First time each pending request id was observed by the timeout sweep.
    /// Lets `drain_lsp_events` drop requests whose server exited / never
    /// answered, so the "LSP:…" spinner can't hang forever.
    pub lsp_pending_seen_at: HashMap<i64, std::time::Instant>,
    /// Global yank/delete registers (#151). One shared bank: every `Editor`
    /// (slots + window views) points at this same `Arc<Mutex<_>>`, so `yy` in
    /// one buffer/window pastes with `p` in any other — no copy-on-switch.
    pub registers: std::sync::Arc<std::sync::Mutex<hjkl_engine::Registers>>,
    /// Global (uppercase) vim marks — `mA`..`mZ` / `'A`..`'Z` (#279 slice 1).
    /// One shared bank, wired into every `Editor` exactly like [`App::registers`]:
    /// vim's uppercase marks are session-global, so setting `mA` in one split and
    /// jumping `'A` from another must see the same map.
    pub global_marks: std::sync::Arc<std::sync::Mutex<hjkl_engine::GlobalMarks>>,
    /// Last `:s` command, for `:&` / `:&&` (#279 slice 2). One shared bank,
    /// wired into every `Editor` exactly like [`App::global_marks`]: vim's
    /// last substitute is session-global, so `:s` in one split and `:&` in
    /// another must see the same command.
    pub last_substitute: std::sync::Arc<std::sync::Mutex<Option<hjkl_engine::SubstituteCmd>>>,
    /// Vim abbreviations (`:iabbrev` / `:abbreviate`) (#279 slice 3). One
    /// shared bank, wired into every `Editor` exactly like
    /// [`App::last_substitute`]: vim's abbreviations are session-global, so
    /// `:iabbrev foo bar` defined in one split must expand in every other
    /// split.
    pub abbrevs: std::sync::Arc<std::sync::Mutex<Vec<hjkl_engine::Abbrev>>>,
    /// Last committed search pattern + direction + history — the `"/`
    /// register (audit B2). One shared bank, wired into every `Editor`
    /// exactly like [`App::abbrevs`]: vim's last search is session-global,
    /// so `/foo<Enter>` in one split and `n` in another must see the same
    /// pattern.
    pub search: std::sync::Arc<std::sync::Mutex<hjkl_engine::SearchBank>>,
    /// Per-buffer changelist banks — `g;`/`g,` history and the `'.`/`` `. ``
    /// last-change mark (audit B3), keyed by `buffer_id`. UNLIKE the five
    /// banks above (one Arc shared by every editor in the app session),
    /// vim's changelist is per-BUFFER: two windows/splits on the SAME
    /// buffer must share one changelist, but windows on DIFFERENT buffers
    /// must stay isolated. Fetch-or-create via [`App::change_bank_for`];
    /// wired into an editor via `Editor::set_change_bank_arc` at every point
    /// that also sets `Editor::set_current_buffer_id` (mirrors the other
    /// banks' wiring at slot/window-editor creation and
    /// `reconcile_window_editors`). Pruned on buffer close (`:bd`/`:bw`) so
    /// this map can't grow without bound across a long session.
    pub(crate) change_banks:
        std::collections::HashMap<u64, std::sync::Arc<std::sync::Mutex<hjkl_engine::ChangeBank>>>,
    /// Active completion popup, if any.
    pub completion: Option<Completion>,
    /// Code actions from the most recent `textDocument/codeAction` response.
    /// The picker uses `ApplyCodeAction(i)` to index into this list.
    pub pending_code_actions: Vec<lsp_types::CodeActionOrCommand>,
    /// The `positionEncoding` negotiated with the server that produced
    /// `pending_code_actions`, snapshotted alongside it — by the time the
    /// user picks an entry from the code-action picker, the response's
    /// positions have long since been received, so `apply_code_action_or_command`
    /// can't re-derive "which server answered this" from current state
    /// (audit R2, UTF-16 fix).
    pub pending_code_actions_encoding: hjkl_lsp::PositionEncoding,
    /// Tracks the first key of the `<C-x><C-o>` omni-completion chord.
    /// Set to `true` after `Ctrl-x`; cleared after the next key.
    pub pending_ctrl_x: bool,
    /// Monotonic instant at which the current prefix was set.
    /// `None` when no prefix is pending.
    pub pending_prefix_at: Option<std::time::Instant>,
    /// `true` when the which-key idle timeout has expired and the popup
    /// should be rendered.
    pub which_key_active: bool,
    /// `true` when the which-key popup is sticky-visible after a Backspace
    /// emptied the chord buffer. Stays open showing root entries until any
    /// non-Backspace key is pressed.
    pub(crate) which_key_sticky: bool,
    /// Raw keys of the chord currently being built in Normal mode, accumulated
    /// while any chord is pending (app keymap trie, app `pending_state`, or the
    /// engine's own pending). Cleared when the chord commits/cancels. Used by
    /// Backspace to pop one level: cancel all pending, then replay all-but-last.
    pub(crate) chord_history: Vec<ttyr::event::KeyEvent>,
    /// Suppresses the `"file" NL` open notice for the next `do_edit` call. Set
    /// by the explorer when opening a file under the cursor — the buffer visibly
    /// changes, so the toast is just noise.
    pub(crate) suppress_open_notice: bool,
    /// `true` in non-interactive App modes (`--headless`, `--nvim-api`) where
    /// no user can answer a crash-recovery prompt or a prompt at all.
    pub(crate) non_interactive: bool,
    /// Whether this App reads and writes cross-session state (the cursor
    /// store and undofiles). Off for `--headless` script Apps, which must
    /// leave the user's XDG state untouched.
    pub(crate) persist_state: bool,
    /// Whether opening a slot reads its swap for recovery / live-PID locking.
    /// Off only for `--headless`; `-n` (`disable_swapfiles`) stops writing
    /// swaps but keeps this on, as vim does.
    pub(crate) swap_recovery: bool,
    /// Whether the which-key feature is enabled (from config).
    pub which_key_enabled: bool,
    /// Idle delay before the which-key popup appears (from config).
    pub which_key_delay: std::time::Duration,
    /// Side-table of user-registered runtime key maps (for `:map` listing).
    /// The trie `app_keymap` owns the actual dispatch; this records what was
    /// registered so listing commands don't expose built-in bindings.
    pub(crate) user_keymap_records: Vec<keymap::UserKeymapRecord>,
    /// Active recursion depth of `AppAction::Replay { recursive: true }`
    /// dispatches. Used to bail out of cyclic user maps (`:nmap a a`) before
    /// stack overflow. The per-Replay-frame `steps` counter only catches
    /// horizontal cycles; this catches vertical (re-entrant) cycles too.
    pub(crate) replay_depth: usize,
    /// `true` while a non-recursive (`:noremap`) mapping replays its keys:
    /// the key route resolves only built-in keymap bindings and ignores user
    /// mappings, so the rhs cannot expand another mapping.
    pub(crate) suppress_user_maps: bool,
    /// Active `@{reg}` macro-replay work queue. `Some` only while the
    /// top-level `PlayMacro` commit arm is draining a replay; nested
    /// `@{reg}` inputs splice into this queue instead of recursing
    /// (audit R2 — see `macro_replay::MacroReplayState`).
    pub(crate) macro_replay: Option<macro_replay::MacroReplayState>,
    /// Mouse-capture state. Mirrors the terminal's
    /// EnableMouseCapture / DisableMouseCapture mode. Initialised from
    /// `config.editor.mouse`; runtime-togglable via `:set [no]mouse`.
    /// When false, wheel events fall through to the terminal as
    /// synthesised arrow keys.
    pub mouse_enabled: bool,
    /// Per-mode mouse flags (`:set mouse=<flags>`). Controls which vim modes
    /// process mouse events. Default: all modes enabled (`mouse=a`).
    pub mouse_flags: MouseFlags,
    /// Application-level chord dispatch. Holds Normal-mode bindings for all
    /// leader / g / ] / [ / <C-w> sequences.
    pub(crate) app_keymap: Keymap<AppAction, hjkl_vim::Mode>,
    /// Explorer-context chord dispatch. Holds Normal-mode bindings that are
    /// active only when the file-explorer sidebar window is focused. Consulted
    /// by `route_chord_key_inner` before `app_keymap` when `explorer_buf_focused()`.
    pub(crate) explorer_keymap: Keymap<AppAction, hjkl_vim::Mode>,
    /// Background install worker pool shared across all `:Anvil install` calls.
    pub anvil_pool: hjkl_anvil::InstallPool,
    /// In-flight install handles keyed by tool name.
    pub anvil_handles: HashMap<String, hjkl_anvil::InstallHandle>,
    /// Per-tool install log lines accumulated from status messages.
    pub anvil_log: HashMap<String, Vec<String>>,
    /// Embedded anvil tool registry (built once at startup from the baked-in
    /// `anvil.toml`; `None` only when the embedded catalog fails to parse).
    pub anvil_registry: Option<hjkl_anvil::Registry>,
    /// App-level pending chord state. `Some` while a second-key chord (e.g.
    /// `r<x>`) is in flight and being driven by `hjkl_vim::step`. Cleared
    /// when the reducer emits `Commit` or `Cancel`. When `Some`, the event
    /// loop routes the next key through `hjkl_vim::step` instead of the trie.
    pub(crate) pending_state: Option<hjkl_vim::PendingState>,
    /// Last successfully-dispatched ex command (text body, no leading `:`),
    /// used by `@:` to repeat. Phase 5d of kryptic-sh/hjkl#71.
    pub(crate) last_ex_command: Option<String>,
    /// Ex command history ring (Phase 1, issue #37). Capped at 100 entries
    /// (oldest dropped). Consecutive duplicates are collapsed (vim semantics).
    pub ex_history: Vec<String>,
    /// Forward-search (`/`) history ring. Capped at 100, deduplicated.
    pub search_history_forward: Vec<String>,
    /// Backward-search (`?`) history ring. Capped at 100, deduplicated.
    pub search_history_backward: Vec<String>,
    /// Index into the active prompt's history ring while `<C-p>`/`<C-n>`
    /// history recall is active. `None` = not scrolling history.
    pub(crate) prompt_history_index: Option<usize>,
    /// The text the user had typed before the first `<C-p>` press — restored
    /// on `<C-n>` past the most-recent entry.
    pub(crate) prompt_user_input: Option<String>,
    /// Cmdline-window state: when `Some`, the focused window is a `q:`/`q/`/`q?`
    /// transient buffer. Carries the kind so `<CR>` knows how to re-dispatch.
    pub(crate) cmdline_win: Option<CmdLineWindow>,
    /// Double/triple-click state for mouse support (Phase 1 — issue #114).
    pub(crate) mouse_click_tracker: mouse::MouseClickTracker,
    /// Active right-click context menu (Phase 2, Round A — issue #114).
    /// `None` when no menu is open. Floated above all other content by the
    /// renderer. Dismissed on Esc, click-outside, or action invocation.
    pub(crate) context_menu: Option<crate::menu::ContextMenu>,
    /// Floating LSP hover popup (Phase 5 mouse support).
    /// Shown after the mouse rests on a Code zone for [`HOVER_DELAY`].
    /// Dismissed by mouse move, any key press, or 8-second auto-fade.
    pub(crate) hover_popup: Option<hjkl_hover::HoverState>,
    /// Render caches for the hover / info popups — parsed markdown + wrapped
    /// lines are content- and width-keyed, so steady repaints skip both.
    pub(crate) hover_render_cache: hjkl_hover_tui::HoverRenderCache,
    pub(crate) info_render_cache: hjkl_info_popup_tui::InfoRenderCache,
    /// "Mouse has been resting at this cell since `started_at`" tracker.
    /// Reset on any cell change; fires the LSP hover RPC after [`HOVER_DELAY`].
    pub(crate) hover_timer: Option<HoverTimer>,
    /// Active split-border drag state (Phase 9). `Some` while the user is
    /// dragging a split border; `None` otherwise.
    pub(crate) border_drag: Option<BorderDrag>,
    /// Brief visual flash painted over rows touched by the most recent
    /// auto-indent (`=`) operator. `None` when no flash is pending or
    /// after [`INDENT_FLASH_DURATION`] has elapsed. Drained by
    /// [`Self::indent_flash_active`].
    pub(crate) indent_flash: Option<IndentFlash>,
    /// Set by `:redraw!` to force `terminal.clear()` before the next draw.
    /// Cleared immediately after the clear is issued so subsequent frames
    /// draw normally. `:redraw` (no `!`) leaves this `false` — ratatui's
    /// diff-based renderer already issues a repaint on the next tick.
    pub(crate) force_clear_screen: bool,
    /// Global debug mode, toggled by the `:debug` ex command. A catch-all flag
    /// for diagnostic rendering across features. Currently: when on, the
    /// explorer renders its raw buffer text with NO glyph/color overlay so the
    /// actual on-disk buffer contents are visible. Off by default.
    pub(crate) debug_mode: bool,
    /// Active interactive substitute confirm session (`:s/pat/rep/c`).
    /// While `Some`, keypresses are routed to the confirm-substitute handler
    /// rather than the editor engine. Cleared when the session finishes
    /// (all matches processed, or the user pressed `q`/`Esc`).
    pub(crate) confirming_substitute: Option<ConfirmingSubstitute>,
    /// Pending crash-recovery prompt (issue #185).
    /// Set when a file open finds a swap file newer than the on-disk content.
    /// While `Some`, keypresses route to [`App::handle_recovery_key`] rather
    /// than the engine.
    pub(crate) pending_recovery: Option<PendingRecovery>,
    /// Recoveries to offer once `pending_recovery` is answered.
    pub(crate) recovery_queue: std::collections::VecDeque<PendingRecovery>,
    /// Set by a forced quit, which gives up unsaved text and so its swaps.
    pub(crate) discard_unsaved: bool,
    /// Pending dirty-buffer disk-change prompt (issue #241). Set when the
    /// focused, modified buffer's file changes on disk. While `Some`, keypresses
    /// route to [`App::handle_disk_change_key`] (keep / reload / diff) rather
    /// than the engine.
    pub(crate) pending_disk_change: Option<PendingDiskChange>,
    /// Window ids currently in diff mode (issue #208 Phase 2). Diff
    /// highlighting engages when at least two distinct-buffer windows are
    /// present. Managed by `:diffthis` / `:diffsplit` / `:diffoff`.
    pub(crate) diff_windows: Vec<window::WindowId>,
    /// Cached line alignment for the active diff pair, invalidated when either
    /// buffer's `dirty_gen` or the participating windows change. Recomputed by
    /// [`App::refresh_diff_alignment`].
    pub(crate) diff_cache: Option<DiffCacheEntry>,
    /// Instant of the last keystroke / input event.  Used together with the
    /// active slot's `dirty_gen` to decide when the `updatetime` idle deadline
    /// has elapsed for swap-file writes.
    pub(crate) last_input_at: std::time::Instant,
    /// `(focused slot, cursor)` seen at the previous draw, used to detect
    /// cursor movement from any source. `None` before the first draw.
    pub(crate) blame_prev_cursor: Option<(usize, (usize, usize))>,
    /// Instant the focused cursor last moved (any source: keyboard, mouse,
    /// macro, LSP jump). Drives the inline git-blame idle debounce so the
    /// blame ghost only engages once the cursor has been still for
    /// `BLAME_IDLE_DELAY` — independent of what moved it or the editor mode.
    pub(crate) blame_cursor_moved_at: std::time::Instant,
    /// Name of the active colorscheme (`"dark"` / `"light"`). Set by
    /// `:colorscheme {name}` and `:set background=`; reported by bare
    /// `:colorscheme` / `:colorscheme?`. Default `"dark"`.
    pub(crate) colorscheme: String,
    /// Event-driven autoreload watcher (#242). `None` until `enable_fs_watch`
    /// is called (the real binary wires it after config; tests drive
    /// `apply_fs_events` directly). When `None`, the poll path still autoreloads
    /// on focus-regain / `:checktime`.
    fs_watch: Option<fs_watch::FsWatch>,
    /// Active smooth-scroll animation (#195). `None` = instant (default).
    pub(crate) scroll_anim: Option<ScrollAnim>,
    /// Active hop/easymotion label-jump overlay (#197). `None` when not active.
    /// While `Some`, all keypresses are routed to the hop handler instead of
    /// the editor engine.
    pub(crate) hop: Option<hop::HopState>,
    /// Quickfix list (#184): file+line locations from `:grep` (and later `:make`
    /// / LSP). Navigated via `:cnext`/`:cprev`/`]q`/`[q`; shown by `:copen` as
    /// a real bottom-dock window/buffer (see `Tab::bottom_dock` /
    /// `App::quickfix_open()`, which derives open/closed from the dock's kind
    /// rather than tracking a separate bool). The LIST itself stays app-level
    /// while the window showing it is per-tab — same as vim, where `:copen` in
    /// two tab pages shows one shared quickfix list.
    pub(crate) quickfix: hjkl_quickfix::QfList,
    /// Location list (#184 phase 3): the `:l*` analogue of the quickfix list.
    /// Populated by `:lgrep` / `:lmake` and LSP references; navigated via
    /// `:lnext`/`:lprev`/`]l`/`[l`; shown by `:lopen` (see `App::loclist_open()`).
    pub(crate) loclist: hjkl_quickfix::QfList,
    /// Older quickfix lists for `:colder` (#261 Phase 5b). Index 0 is the oldest
    /// kept, last element is the most-recently-pushed (popped first by `:colder`).
    /// Capped at 9 entries (together with the current list → vim's 10-list max).
    pub(crate) quickfix_older: Vec<hjkl_quickfix::QfList>,
    /// Newer quickfix lists for `:cnewer`. Populated when `:colder` moves the
    /// current list back; cleared whenever a fresh population replaces the list.
    pub(crate) quickfix_newer: Vec<hjkl_quickfix::QfList>,
    /// Older location lists for `:lolder` (#261 Phase 5b).
    pub(crate) loclist_older: Vec<hjkl_quickfix::QfList>,
    /// Newer location lists for `:lnewer`.
    pub(crate) loclist_newer: Vec<hjkl_quickfix::QfList>,
    /// Global variable store (`g:` namespace). Keyed by variable name.
    /// Populated by `nvim_set_var` / `nvim_get_var` / `nvim_del_var`.
    pub(crate) nvim_gvars: std::collections::HashMap<String, rmpv::Value>,
    /// View-local variable store (`b:` namespace). Keyed by `(buffer_id, name)`.
    /// Populated by `nvim_buf_set_var` / `nvim_buf_get_var` / `nvim_buf_del_var`.
    pub(crate) nvim_bvars: std::collections::HashMap<(u64, String), rmpv::Value>,
    /// Window-local variable store (`w:` namespace). Keyed by `(window_id, name)`.
    /// Populated by `nvim_win_set_var` / `nvim_win_get_var` / `nvim_win_del_var`.
    pub(crate) nvim_wvars: std::collections::HashMap<(u64, String), rmpv::Value>,
    /// Full terminal `Rect` from the most recent `render::frame` call
    /// (`frame.area()`). `None` before the first frame is drawn.
    ///
    /// `screen_rect()` used to derive this from the FOCUSED window's
    /// viewport, but the renderer sets each window's viewport to its PANE
    /// dims (not the terminal) — so with any split open, that derivation
    /// returned the focused pane's size instead of the real screen. This
    /// is the actual terminal geometry, recorded where it's known for free.
    pub(crate) last_frame_rect: Option<ratatui::layout::Rect>,
    /// `false` disables swap-file writing for the whole session (`-n`, vim /
    /// nvim `-n` parity). Default `true` — every `App::new` starts with
    /// swap enabled (so the constructor's own `arm_swap_on_open(0)` behaves
    /// normally); `main` flips this off post-construction via
    /// [`Self::disable_swapfiles`] when `-n` is passed. Gates
    /// `write_swap_for_slot` and `arm_swap_on_open` (issue #185).
    pub(crate) swapfile_enabled: bool,
    /// Cache of [`Self::buffer_word_items`]'s harvest, keyed by a
    /// fingerprint of every open buffer's identity and `dirty_gen` — rebuilt
    /// only when an open buffer changes. The hot completion paths call
    /// `buffer_word_items` on every identifier keystroke and every LSP
    /// response; without this cache each call rescans up to `MAX_SCAN_BYTES`
    /// per buffer and clones a String per unique word. `None` until the
    /// first harvest runs.
    buffer_words_cache: Option<lsp_glue::BufferWordsCache>,
}

pub use prompt::prompt_cursor_shape;

// build_app_keymap and engine_input_to_key_event moved to keymap_build.rs.

impl App {
    /// `true` when a blocking overlay is on top of the editor — context
    /// menu, picker, command/search field, info popup. Used to gate
    /// background features that shouldn't fire while the user is
    /// interacting with the overlay (notably the LSP hover popup, which
    /// would otherwise show through the menu for whatever doc text the
    /// mouse cell happens to sit over).
    ///
    /// The quickfix/location-list dock is intentionally NOT included here
    /// (#63 Phase B): it's a real window now, not a blocking overlay drawn on
    /// top of everything — same as the left explorer dock, which was never
    /// part of this check either.
    pub(crate) fn overlay_active(&self) -> bool {
        self.context_menu.is_some()
            || self.picker.is_some()
            || self.command_field.is_some()
            || self.filter_field.is_some()
            || self.search_field.is_some()
            || self.info_popup.is_some()
            || self.hop.is_some()
    }

    /// Full-screen rect for clamping popups / context menus to the
    /// terminal area.
    ///
    /// Returns `last_frame_rect` — the real terminal `Rect` recorded by
    /// `render::frame` on the most recent draw — when available. Before the
    /// first frame (no draw has happened yet, e.g. in some unit tests) falls
    /// back to the old derivation from the focused window's viewport,
    /// matching the layout `render::frame` computes: optional top bar
    /// (tabs and buffer line, when multiple slots OR tabs are open) plus
    /// the editor viewport plus the bottom status line.
    ///
    /// That fallback derivation is WRONG once any split exists: the
    /// renderer sets each window's viewport to its PANE dims, not the
    /// terminal (render/pane.rs `publish_viewport_size`), so it silently returns the
    /// focused pane's size instead of the screen's. `last_frame_rect` is
    /// always correct because it's the actual `frame.area()` the renderer
    /// drew into, regardless of how many splits are open.
    ///
    /// MUST include the top bar when it's visible — otherwise this
    /// underestimates total height by 1 row and a popup anchored near
    /// the bottom flips one row too soon, putting the
    /// `Moved`-handler's row→item math out of sync with what
    /// `bounding_rect` produces at render time.
    pub(crate) fn screen_rect(&self) -> ratatui::layout::Rect {
        if let Some(rect) = self.last_frame_rect {
            return rect;
        }
        let vp = self.active_editor().host().viewport();
        // Same visibility rule as `render::frame` and `mouse::hit_test_zone`,
        // through the same helper. This site used to count `!is_explorer()`
        // slots while those two counted `!slot_is_special()`, so with `:copen`
        // (or `q:`) open and one file, they disagreed: the renderer drew no
        // top bar and this said there was one, over-reporting the screen
        // height by a row and flipping a bottom-anchored popup one row early.
        let show_top_bar = self.tabs.len() > 1 || self.real_slot_count() > 1;
        let top_bar_h = if show_top_bar { TOP_BAR_HEIGHT } else { 0 };
        ratatui::layout::Rect {
            x: 0,
            y: 0,
            width: vp.width,
            height: top_bar_h + vp.height + STATUS_LINE_HEIGHT,
        }
    }

    /// When `matchparen` is on and the cursor sits on a C-style bracket with
    /// a matching partner, return `[(cursor_row, cursor_col), (match_row, match_col)]`.
    /// Otherwise returns `None`.
    ///
    /// Display-only: char-col indices (not byte offsets), suitable for
    /// direct screen column math after adding gutter width.
    /// Tag-pair matching (`<tag>…</tag>`) is handled by `matchparen_tag_cells`
    /// via char-scan (not tree-sitter) as of #243.
    ///
    /// Focused-window only: matchparen highlights the bracket under the live
    /// editor cursor, so it is not rendered for unfocused windows.
    pub fn matchparen_cells(&self) -> Option<[(usize, usize); 2]> {
        let editor = self.active_editor();
        if !editor.settings().matchparen {
            return None;
        }
        let cur = editor.buffer().cursor();
        let (row, col) = (cur.row, cur.col); // hjkl_buffer::Position fields are usize
        let match_pos = hjkl_engine::motions::matching_bracket_pos(editor.buffer(), row, col)?;
        Some([(row, col), match_pos])
    }

    /// Tag-name pair under the cursor for matchparen highlight (#243). Returns
    /// the per-cell char-col positions covering BOTH the open and close tag
    /// names, or `None` when matchparen is off or the cursor is not on a
    /// paired tag name.
    pub fn matchparen_tag_cells(&self) -> Option<Vec<(usize, usize)>> {
        let editor = self.active_editor();
        if !editor.settings().matchparen {
            return None;
        }
        let cur = editor.buffer().cursor();
        let pair = hjkl_engine::matching_tag_pair(editor.buffer(), cur.row, cur.col)?;
        let mut cells = Vec::new();
        for (row, start, end) in pair {
            for col in start..end {
                cells.push((row, col));
            }
        }
        Some(cells)
    }

    /// `'fixendofline'` in force for slot `idx`.
    pub(crate) fn slot_fixendofline(&self, idx: usize) -> bool {
        self.slots[idx].settings().fixendofline
    }

    /// Whether slot `idx` is modified.
    pub(crate) fn is_dirty(&self, idx: usize) -> bool {
        self.slots[idx].is_dirty_given(self.slot_fixendofline(idx))
    }

    /// [`Self::is_dirty`] of the focused buffer.
    pub(crate) fn active_is_dirty(&self) -> bool {
        self.is_dirty(self.focused_slot_idx())
    }

    // flush_pending_count_to_engine moved to count_prefix.rs
    // focus_below/above/left/right/next/previous, only_focused_window,
    // swap_with_sibling, move_window_to_new_tab, close_focused_window,
    // resize_height/width, equalize_layout, resize_split_to,
    // maximize_height, maximize_width moved to window.rs

    /// Toggle terminal mouse capture at runtime. Turns ttyr's
    /// [`MOUSE_MODE`] on or off through its restore guard, against stdout,
    /// so the change takes effect on the next event poll and is undone on
    /// exit. Idempotent —
    /// flipping to the current state is a no-op for the terminal but
    /// still updates `mouse_enabled` so the field remains the source of
    /// truth.
    pub fn set_mouse_capture(&mut self, on: bool) {
        // A non-interactive App (`--headless`, `--nvim-api`) has no terminal on
        // stdout to send capture sequences to — there stdout may even be a
        // protocol pipe. Keep `mouse_enabled` as the source of truth and skip
        // the terminal I/O.
        if self.non_interactive {
            self.mouse_enabled = on;
            return;
        }
        if self.mouse_enabled == on {
            self.bus.info(if on { "mouse" } else { "nomouse" });
            return;
        }
        let mut out = std::io::stdout();
        let res = if on {
            ttyr::terminal::enable(&mut out, MOUSE_MODE)
        } else {
            ttyr::terminal::disable(&mut out, MOUSE_MODE)
        }
        .and_then(|()| std::io::Write::flush(&mut out));
        match res {
            Ok(()) => {
                self.mouse_enabled = on;
                self.bus.info(if on { "mouse" } else { "nomouse" });
            }
            Err(e) => {
                self.bus
                    .error(format!("E: failed to toggle mouse capture: {e}"));
            }
        }
    }

    /// Drop the start screen once it has been up for [`START_SCREEN_TTL`].
    ///
    /// The event loop calls this before each draw. A keypress still dismisses
    /// it immediately (`handle_keypress`); this is the path for someone who
    /// starts `hjkl` and just looks at it. The clock is the screen's own
    /// animation anchor, captured when it was built, so there is no second
    /// timestamp to keep in sync.
    pub(crate) fn expire_start_screen(&mut self) {
        if self
            .start_screen
            .as_ref()
            .is_some_and(|s| s.anchor.elapsed() >= START_SCREEN_TTL)
        {
            self.start_screen = None;
        }
    }

    /// How long the start screen stays up with no input.
    ///
    /// Remaining time until it expires, or `None` when no start screen is
    /// showing. The event loop folds this into its poll timeout so the splash
    /// disappears on time instead of waiting for the next idle wake.
    pub(crate) fn start_screen_remaining(&self) -> Option<std::time::Duration> {
        self.start_screen
            .as_ref()
            .map(|s| START_SCREEN_TTL.saturating_sub(s.anchor.elapsed()))
    }

    /// Mode label for the status line.
    pub fn mode_label(&self) -> &'static str {
        if self.start_screen.is_some() {
            return "START";
        }
        // The read-only git blame view is its own mode (engine-owned, masked
        // to Normal by `is_blame`).
        if self.active_editor().is_blame() {
            return "BLAME";
        }
        // Vim projects its precise mode onto the discipline-agnostic CoarseMode;
        // the badge text is the discipline's concern. Read CoarseMode rather
        // than VimMode so it stays behind the engine's discipline seam.
        match self.active_editor().coarse_mode() {
            CoarseMode::Normal => "NORMAL",
            CoarseMode::Insert => "INSERT",
            CoarseMode::Select => "VISUAL",
            CoarseMode::SelectLine => "VISUAL LINE",
            CoarseMode::SelectBlock => "VISUAL BLOCK",
        }
    }

    /// Dismiss the active completion popup (if any).
    pub fn dismiss_completion(&mut self) {
        self.completion = None;
        self.pending_ctrl_x = false;
    }

    // km_to_ttyr, replay_to_engine, route_chord_key, route_chord_key_inner moved to chord_routing.rs

    /// Push `entry` into a history ring (cap 100, skip consecutive duplicates).
    /// Delegates to [`hjkl_prompt::push_history`].
    pub(crate) fn push_history(ring: &mut Vec<String>, entry: &str) {
        hjkl_prompt::push_history(ring, entry);
    }

    /// `@:` — replay the last ex command. No-op when nothing has been
    /// dispatched yet. Phase 5d of kryptic-sh/hjkl#71.
    ///
    /// The replay runs as [`Origin::Internal`], so it does not rewrite
    /// `last_ex_command` or the ex history.
    pub(crate) fn replay_last_ex(&mut self) -> Outcome {
        match self.last_ex_command.clone() {
            Some(cmd) => self.dispatch_ex_from(&cmd, Origin::Internal),
            None => Outcome::default(),
        }
    }
}
