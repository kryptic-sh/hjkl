//! Shared types: per-mode mouse flags, disk state, LSP structs, and buffer slot.

use super::disk_baseline::{
    DiskBaseline,
    OnDisk,
};
use std::cell::Cell;
use std::path::{
    Path,
    PathBuf,
};
use std::time::{
    Instant,
    SystemTime,
};

use hjkl_buffer::View;
use hjkl_buffer_tui::Sign;
use hjkl_engine::{
    Settings,
    VimMode,
    types::ContentEdit,
};

use crate::syntax::BufferId;

/// Per-mode mouse-enable flags — mirrors Vim's `:set mouse=<flags>`.
///
/// Default (all enabled) corresponds to `mouse=a`.  Set individual fields to
/// `false` to disable mouse in that mode.  The event loop checks
/// [`App::mouse_flags`] via [`mouse_enabled_for`] before processing any mouse
/// event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MouseFlags {
    /// Mouse active in Normal mode (`n`).
    pub normal: bool,
    /// Mouse active in Visual / VisualLine / VisualBlock mode (`v`).
    pub visual: bool,
    /// Mouse active in Insert mode (`i`).
    pub insert: bool,
    /// Mouse active in Command-line / prompt mode (`c`).
    pub command: bool,
    /// Mouse active in Help buffers (`h`). Parsed for compatibility but unused today.
    pub help: bool,
}

impl MouseFlags {
    /// All modes enabled — equivalent to `mouse=a`.
    pub fn all() -> Self {
        Self {
            normal: true,
            visual: true,
            insert: true,
            command: true,
            help: true,
        }
    }

    /// All modes disabled — equivalent to `set nomouse` / `mouse=`.
    pub fn none() -> Self {
        Self {
            normal: false,
            visual: false,
            insert: false,
            command: false,
            help: false,
        }
    }

    /// Parse a Vim-style flags string (`"a"`, `"nvi"`, `""`, …).
    ///
    /// - `"a"` → all modes on.
    /// - Each char `n/v/i/c/h` enables the corresponding mode.
    /// - Unknown chars are silently ignored (forward-compat).
    /// - Empty string → all modes off.
    pub fn from_flags(s: &str) -> Self {
        if s == "a" {
            return Self::all();
        }
        let mut f = Self::none();
        for c in s.chars() {
            match c {
                'n' => f.normal = true,
                'v' => f.visual = true,
                'i' => f.insert = true,
                'c' => f.command = true,
                'h' => f.help = true,
                'a' => {
                    // 'a' anywhere in string still means all.
                    return Self::all();
                }
                _ => {}
            }
        }
        f
    }

    /// Return a canonical flags string suitable for `:set mouse?` display.
    pub fn as_flags_str(&self) -> String {
        if self.normal && self.visual && self.insert && self.command && self.help {
            return "a".into();
        }
        let mut s = String::new();
        if self.normal {
            s.push('n');
        }
        if self.visual {
            s.push('v');
        }
        if self.insert {
            s.push('i');
        }
        if self.command {
            s.push('c');
        }
        if self.help {
            s.push('h');
        }
        s
    }
}

impl Default for MouseFlags {
    fn default() -> Self {
        Self::all()
    }
}

/// Return `true` when mouse events should be processed for the given Vim mode.
///
/// Used by the event loop at the top of `Event::Mouse` to gate events by mode.
/// Extracted as a pure function so it can be unit-tested without a running App.
pub fn mouse_enabled_for(mode: VimMode, flags: &MouseFlags) -> bool {
    match mode {
        VimMode::Normal => flags.normal,
        VimMode::Visual | VimMode::VisualLine | VimMode::VisualBlock => flags.visual,
        VimMode::Insert => flags.insert,
    }
}

/// Whether the on-disk file is in sync with what was last loaded/saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiskState {
    /// File matches what we loaded/saved last.
    Synced,
    /// File changed on disk since last load/save (and buffer is dirty — no auto-reload).
    ChangedOnDisk,
    /// File no longer exists on disk.
    DeletedOnDisk,
}

/// LSP diagnostic severity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DiagSeverity {
    Error = 1,
    Warning = 2,
    Info = 3,
    Hint = 4,
}

/// A single LSP diagnostic stored on a `BufferSlot`.
#[derive(Debug, Clone)]
pub struct LspDiag {
    /// 0-based start row.
    pub start_row: usize,
    /// 0-based start char-column.
    pub start_col: usize,
    /// 0-based end row.
    pub end_row: usize,
    /// 0-based end char-column.
    pub end_col: usize,
    pub severity: DiagSeverity,
    pub message: String,
    pub source: Option<String>,
    pub code: Option<String>,
    /// The range as the server sent it, in its own units. A code action's
    /// context sends it back: the columns above cannot name every position.
    pub range: lsp_types::Range,
}

/// Snapshot of a running LSP server's state, tracked by the app.
pub struct LspServerInfo {
    pub initialized: bool,
    pub capabilities: serde_json::Value,
}

/// Tracks an in-flight LSP request so the response handler knows what to do.
/// Each variant carries the buffer context and cursor origin so the result can
/// be acted on (jump, picker, popup) without re-reading app state at response
/// time (the active buffer may have changed by then).
///
/// Variants whose response carries a `Position`/`Range`/`WorkspaceEdit` that
/// gets converted back into hjkl's internal (char-indexed) columns also carry
/// the server's negotiated `encoding` at request-send time, for the same
/// reason `buffer_id`/`origin` are snapshotted rather than re-read from
/// `self.lsp_state` at response time — the server could have restarted or the
/// buffer's language mapping could (in principle) have changed in between
/// (audit R2, UTF-16 fix).
#[derive(Debug, Clone)]
pub enum LspPendingRequest {
    GotoDefinition {
        buffer_id: hjkl_lsp::BufferId,
        /// 0-based (row, col) of the cursor when the request was sent.
        origin: (usize, usize),
        encoding: hjkl_lsp::PositionEncoding,
    },
    GotoDeclaration {
        buffer_id: hjkl_lsp::BufferId,
        origin: (usize, usize),
        encoding: hjkl_lsp::PositionEncoding,
    },
    GotoTypeDefinition {
        buffer_id: hjkl_lsp::BufferId,
        origin: (usize, usize),
        encoding: hjkl_lsp::PositionEncoding,
    },
    GotoImplementation {
        buffer_id: hjkl_lsp::BufferId,
        origin: (usize, usize),
        encoding: hjkl_lsp::PositionEncoding,
    },
    GotoReferences {
        buffer_id: hjkl_lsp::BufferId,
        origin: (usize, usize),
        encoding: hjkl_lsp::PositionEncoding,
    },
    Hover {
        buffer_id: hjkl_lsp::BufferId,
        origin: (usize, usize),
    },
    /// Mouse-hover variant of `Hover` — result goes to the floating
    /// [`hjkl_hover::HoverState`] instead of `info_popup`. Phase 5 mouse support.
    HoverAtMouse {
        buffer_id: hjkl_lsp::BufferId,
        origin: (usize, usize),
    },
    Completion {
        buffer_id: hjkl_lsp::BufferId,
        /// 0-based cursor position when the request was sent.
        anchor_row: usize,
        anchor_col: usize,
        /// `true` when fired implicitly as the user types (identifier / trigger
        /// char), `false` when invoked manually (`<C-n>`/`<C-p>`). Auto requests
        /// stay silent when the server returns nothing.
        auto: bool,
    },
    /// `textDocument/codeAction` — Phase 5.
    CodeAction {
        buffer_id: hjkl_lsp::BufferId,
        anchor_row: usize,
        anchor_col: usize,
        encoding: hjkl_lsp::PositionEncoding,
    },
    /// `textDocument/rename` — Phase 5.
    Rename {
        buffer_id: hjkl_lsp::BufferId,
        anchor_row: usize,
        anchor_col: usize,
        new_name: String,
        encoding: hjkl_lsp::PositionEncoding,
    },
    /// `textDocument/formatting` — Phase 5.
    Format {
        buffer_id: hjkl_lsp::BufferId,
        /// `None` = full document; `Some((sr, sc, er, ec))` = range (Phase 5 always None).
        range: Option<(usize, usize, usize, usize)>,
        encoding: hjkl_lsp::PositionEncoding,
    },
}

/// What a buffer is compared with to tell it is modified.
#[derive(Debug, Clone)]
pub(super) struct SavedState {
    /// The content. The clone shares the buffer's nodes until an edit.
    text: ropey::Rope,
    /// Vim `'endofline'`.
    endofline: bool,
}

/// Per-buffer feature switches. Lets special buffers (e.g. the file explorer
/// scratch buffer) opt out of editor features they don't want. All on by default.
#[derive(Debug, Clone, Copy)]
pub struct BufferFeatures {
    /// Tree-sitter syntax highlighting.
    pub syntax: bool,
    /// LSP attach + hover/diagnostics for this buffer.
    pub lsp: bool,
    /// Hover popups (mouse-idle hover and `K`).
    pub hover: bool,
    /// End-of-buffer `~` markers (vim's `fillchars=eob:`).
    pub end_of_buffer: bool,
}
impl Default for BufferFeatures {
    fn default() -> Self {
        Self {
            syntax: true,
            lsp: true,
            hover: true,
            end_of_buffer: true,
        }
    }
}

/// Context carried on a commit-message buffer slot opened by `gc`.
///
/// When the buffer's window is closed, the app reads this context to run
/// `git commit --cleanup=strip -F <msg_file>` and refresh the explorer.
#[derive(Debug, Clone)]
pub struct CommitCtx {
    /// The git workdir root (`repo_root` output), passed as `-C` to git.
    pub root: PathBuf,
    /// Absolute path to `COMMIT_EDITMSG` that was opened for editing.
    pub msg_file: PathBuf,
}

/// Who owns a [`BufferSlot`]'s swap file on disk.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum SwapOwnership {
    /// No swap file is currently claimed by this slot.
    #[default]
    None,
    /// Slot owns the file's canonical swap (`<swap_root>/<hash>.swp`).
    Named { canonical: PathBuf, path: PathBuf },
    /// Slot owns a session-private scratch swap (`scratch_<pid>_<bufid>.swp`).
    Scratch { path: PathBuf },
}

impl SwapOwnership {
    /// Path to the owned swap file, if any.
    pub fn path(&self) -> Option<&PathBuf> {
        match self {
            Self::None => None,
            Self::Named { path, .. } | Self::Scratch { path } => Some(path),
        }
    }

    /// `true` when this slot owns a scratch swap.
    #[cfg(test)]
    pub fn is_scratch(&self) -> bool {
        matches!(self, Self::Scratch { .. })
    }

    /// `true` when no swap is currently owned.
    pub fn is_none(&self) -> bool {
        matches!(self, Self::None)
    }
}

/// Swap-file ownership and flush tracking for a [`BufferSlot`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SwapState {
    /// Currently owned swap file, if any.
    pub ownership: SwapOwnership,
    /// `dirty_gen` of the last attempted swap flush (both `Ok` and `Err`),
    /// so a failed write never busy-spins the event loop.
    pub last_flushed_gen: Option<u64>,
    /// Swap path for this buffer's file whose recovery was declined (`q`/`N`
    /// or non-interactive open) or left intact, so `:w` / idle / exit never
    /// overwrite or delete it.
    pub declined_file_swap: Option<PathBuf>,
}

impl SwapState {
    /// Path to the currently owned swap file, if any.
    pub fn path(&self) -> Option<&PathBuf> {
        self.ownership.path()
    }
}

/// What a [`BufferSlot`] *is* — this editor's `buftype` (#63 Phase 4).
///
/// Everything that is not [`BufKind::Normal`] is a programmatic scratch
/// buffer that must never appear as a user buffer: it is excluded from `:ls`,
/// from `:bn`/`:bp` and `H`/`L` cycling, from the buffer line, from the nvim
/// buffer list, and from [`crate::app::App::real_slot_count`].
///
/// This lives on the SLOT, not on whatever window happens to point at it.
/// The pre-Phase-4 derivation asked "which slot does some dock window
/// currently show?", which is positional: per-tab docks (#63 Phase 3) meant
/// scanning every tab, and any scan can find the wrong slot after a slot
/// insertion/removal shifts indices. A field travels with the slot through
/// those shifts and cannot drift.
///
/// There is deliberately no `Loclist` variant. Vim gives the quickfix window
/// and the location-list window the SAME `buftype=quickfix`; which list a
/// dock shows is a property of the dock
/// ([`DockKind`](crate::app::dock::DockKind)), and `:copen`/`:lopen` retarget
/// one dock window/slot pair between the two. Mirroring that distinction here
/// would mean a second place to update on every retarget — the same
/// keep-two-facts-in-sync hazard this enum exists to delete.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BufKind {
    /// An ordinary user buffer: a file, or the unnamed scratch buffer the
    /// editor starts with. The only kind `:ls` and buffer cycling see.
    #[default]
    Normal,
    /// The file-explorer tree's scratch buffer (#55).
    Explorer,
    /// The bottom dock's quickfix / location-list scratch buffer (#63 Phase B).
    Quickfix,
    /// The command-line window's history scratch buffer (`q:` / `q/`, #37).
    CmdLine,
}

/// Per-buffer state. Phase B: App holds `Vec<BufferSlot>` + `active: usize`.
/// Phase C will add bnext / bdelete / switch-or-create.
///
/// #151 Phase D moved the per-window cursor/scroll/vim-FSM onto each
/// window's own `Editor` in [`crate::app::App::window_editors`]; Stage 2b
/// finished the split by removing `BufferSlot`'s own `Editor` entirely.
/// What's left here is document-level state only:
///
/// - [`BufferSlot::view`] — the document handle (content, undo/redo, folds,
///   dirty flag, edit channels) via the `Arc<Mutex<Buffer>>` shared with
///   every window's `View`. LSP / syntax / save paths that need buffer
///   content with no specific window in scope read/write through this.
/// - [`BufferSlot::settings`] — the buffer-local `:set`-style options
///   template, seeded from editorconfig / modeline / user config at slot
///   creation. `App::make_view_editor` copies it into a freshly (re)targeted
///   window's `Editor::settings`; call sites that must change a
///   buffer-local option while the slot may not be focused (e.g. the
///   swap-lock readonly flip) write here so future windows inherit it,
///   alongside a direct write to any currently-live window editor for
///   immediate effect.
pub struct BufferSlot {
    /// Stable id used to multiplex the SyntaxLayer / Worker.
    pub buffer_id: BufferId,
    /// What this buffer *is* — vim's `buftype` (#63 Phase 4).
    /// Drives: key interception, buffer-cycle exclusion, gutterless render.
    /// Set once at slot construction and carried through every slot
    /// insertion/removal; never re-derived from what a window points at.
    pub(crate) kind: BufKind,
    /// Per-buffer feature opt-outs. Default: all enabled.
    pub(crate) features: BufferFeatures,
    /// Document handle: content, undo/redo, folds, dirty flag, and edit
    /// channels — shared with every window's `View` onto the same `Buffer`
    /// (see the struct doc). Carries its own `cursor` field (part of the
    /// `View` type) but that cursor is not meaningful here: it is only ever
    /// read as a last-resort default for a freshly created window editor
    /// ([`crate::app::App::make_view_editor`]) or as a defensive fallback
    /// when no window shows this slot. Window editors are the per-window
    /// cursor/viewport/vim-FSM source of truth.
    pub(crate) view: View,
    /// Buffer-local settings template — see the struct doc.
    pub(crate) settings: Settings,
    /// Vim `'endofline'` (+ the zero-line `ML_EMPTY` bit), derived from the
    /// bytes this buffer was loaded with and consulted by `:w` to decide the
    /// trailing newline — see [`crate::save::EolState::trailing_newline`].
    ///
    /// Buffer-local, exactly like vim's `'endofline'`: it lives here rather
    /// than in [`BufferSlot::settings`] (which every window's `Editor` copies,
    /// so window copies would diverge from the document's real on-disk state)
    /// and rather than on the per-window `Editor` (a buffer has one end-of-line
    /// state no matter how many windows show it). Re-derived on every load of
    /// this slot: `build_slot`, `:e` reload, and the autoreload path.
    pub eol: crate::save::EolState,
    /// File path shown in status line and used for `:w` saves.
    pub filename: Option<PathBuf>,
    /// True when a file was requested but not found on disk — shows
    /// "[New File]" annotation in the status line until the first edit
    /// or successful `:w`.
    pub is_new_file: bool,
    /// `true` when the current file is in a git repo but not in HEAD —
    /// drives the `[Untracked]` status-line tag. Refreshed alongside
    /// `git_signs`.
    pub is_untracked: bool,
    /// Diagnostic gutter signs (tree-sitter ERROR / MISSING) for the
    /// current viewport. Refreshed by `recompute_and_install`; read by
    /// `render::buffer_pane`.
    pub diag_signs: Vec<Sign>,
    /// LSP diagnostic gutter signs. Separate from `diag_signs` so the
    /// oracle/syntax source can be cleared independently of LSP.
    pub diag_signs_lsp: Vec<Sign>,
    /// Full LSP diagnostic list for the buffer. Replaced wholesale each
    /// time `textDocument/publishDiagnostics` arrives (server is source
    /// of truth — empty notification clears all diags).
    pub lsp_diags: Vec<LspDiag>,
    /// `dirty_gen` of the buffer the last time we sent `textDocument/didChange`
    /// to the LSP. `None` = never sent.
    pub(crate) last_lsp_dirty_gen: Option<u64>,
    /// How the text last sent for a language server to hold ends. Set on attach
    /// and cleared on detach only, so it stays when the server has exited or
    /// never started.
    pub(crate) lsp_sent_end: Option<super::lsp_glue::ServerTextEnd>,
    /// Buffer `dirty_gen` at the last [`App::settle`](super::App::settle).
    /// Settle asks each slot what changed since this generation, so it needs
    /// no flag from the handler that made the edit.
    pub(crate) settled_gen: u64,
    /// Buffer `fold_gen` at the last settle. `fold_gen` bumps only on a fold
    /// mutation, so comparing it tells a fold-only `dirty_gen` bump (no LSP
    /// notification) from an unreported content edit (do notify).
    pub(crate) settled_fold_gen: u64,
    /// Git diff signs (`+` / `~` / `_`) against HEAD. Recomputed
    /// whenever the buffer's `dirty_gen` advances so unsaved edits
    /// show in the gutter live. Filtered to the viewport per-frame
    /// in the renderer.
    pub git_signs: Vec<Sign>,
    /// `dirty_gen` of the buffer when `git_signs` was last rebuilt.
    /// `None` = stale, force recompute on next render.
    pub(super) last_git_dirty_gen: Option<u64>,
    /// Wall-clock time of the last successful git_signs refresh — used
    /// to throttle the libgit2 diff to ~4 Hz during active typing on
    /// large files.
    pub(super) last_git_refresh_at: Instant,
    /// The buffer as last saved or loaded. `None` for content no file holds:
    /// see [`App::is_dirty`](super::App::is_dirty).
    pub(super) saved: Option<SavedState>,
    /// Whether the text at a `dirty_gen` differs from the saved one. Comparing
    /// equal lengths reads the whole document, so it runs once per content
    /// change. Cleared when `saved` takes a new text.
    pub(super) differs_cache: Cell<Option<(u64, bool)>>,
    /// The file as last read or written. `None` when it never was.
    pub(crate) disk: Option<DiskBaseline>,
    /// What the UI shows of the file and what decides one-shot warnings. No
    /// save goes by it: see [`Self::on_disk`].
    pub disk_state: DiskState,
    /// Who owns this slot's swap file on disk, plus flush/decline state.
    pub(crate) swap: SwapState,
    /// `(dirty_gen, foldmethod)` at which auto-folds were last applied.
    /// `None` = never applied. Keying on the method too means switching
    /// `'foldmethod'` re-runs the fold pass at the same text generation.
    /// Used to skip re-extraction when neither the tree nor the method changed.
    pub(super) last_fold_applied: Option<(u64, hjkl_engine::types::FoldMethod)>,
    /// Cached result of `hjkl_app::git::path_in_repo` for this slot's file.
    /// `None` = not yet probed (probe runs lazily on first git-signs refresh).
    /// `Some(false)` = outside a repo — git-sign jobs are skipped entirely.
    /// Reset to `None` when the slot's filename changes.
    pub(crate) git_repo_present: Option<bool>,
    /// Cached per-row git blame. `blame[row]` is `None` when the row has no
    /// attribution (new file, untracked, or row past blame output).
    /// Cleared when `blame_inline` is toggled off.
    pub(crate) blame: Vec<Option<hjkl_app::git::BlameInfo>>,
    /// `dirty_gen` of the buffer when `blame` was last rebuilt.
    /// `None` = stale or never computed.
    pub(crate) last_blame_dirty_gen: Option<u64>,
    /// Wall-clock time of the last successful blame refresh — used
    /// to throttle the libgit2 blame call to ~4 Hz during active typing.
    pub(crate) last_blame_refresh_at: Instant,
    /// Set when this slot holds a commit message opened by `gc`. On window
    /// close the app reads this to run `git commit -F <msg_file>` and refresh
    /// the explorer. `None` for all normal buffers.
    pub(crate) commit_ctx: Option<CommitCtx>,
}

/// Walk up from `start` looking for a project-root marker file.
///
/// Markers: `.git`, `Cargo.toml`, `package.json`, `go.mod`, `pyproject.toml`,
/// `setup.py`, `composer.json`, `.hg`.  Returns the first directory that
/// contains one of these files, or `start` itself as a fallback.
pub fn find_project_root(start: &std::path::Path) -> PathBuf {
    const MARKERS: &[&str] = &[
        ".git",
        "Cargo.toml",
        "package.json",
        "go.mod",
        "pyproject.toml",
        "setup.py",
        "composer.json",
        ".hg",
    ];
    hjkl_lsp::workspace::find_root(start, MARKERS).unwrap_or_else(|| start.to_owned())
}

impl BufferSlot {
    /// Build a slot around a document handle + settings template, with every
    /// other field at its "freshly created, nothing observed yet" default:
    /// an ordinary user buffer, all features on, no filename, clean, tracked,
    /// no signs/diagnostics/blame, no cached disk metadata, disk in sync,
    /// no swap file, no commit context.
    ///
    /// The ~11 slot-creation sites across the app differ in only a handful of
    /// fields; they all go through here and override their distinct fields
    /// with struct-update syntax (`..BufferSlot::new(..)`) or a follow-up
    /// assignment. Keeping the defaults in one place means a new field is a
    /// one-line change here instead of ~11 easy-to-desync literals.
    ///
    /// Note the `Instant::now()` timestamps: they mark the git-sign / blame
    /// throttles as "just refreshed", which combined with the `None`
    /// dirty-gens (= stale) means the first refresh happens on the next
    /// render tick rather than immediately.
    pub(super) fn new(buffer_id: BufferId, view: View, settings: Settings) -> Self {
        // A new slot starts unmodified, whatever content it was handed.
        let text = view.rope();
        let settled_gen = view.dirty_gen();
        let settled_fold_gen = view.fold_gen();
        Self {
            buffer_id,
            kind: BufKind::Normal,
            features: BufferFeatures::default(),
            view,
            settings,
            eol: crate::save::EolState::default(),
            filename: None,
            is_new_file: false,
            is_untracked: false,
            diag_signs: Vec::new(),
            diag_signs_lsp: Vec::new(),
            lsp_diags: Vec::new(),
            last_lsp_dirty_gen: None,
            lsp_sent_end: None,
            settled_gen,
            settled_fold_gen,
            git_signs: Vec::new(),
            last_git_dirty_gen: None,
            last_git_refresh_at: Instant::now(),
            blame: Vec::new(),
            last_blame_dirty_gen: None,
            last_blame_refresh_at: Instant::now(),
            saved: Some(SavedState {
                text,
                endofline: crate::save::EolState::default().endofline,
            }),
            differs_cache: Cell::new(None),
            disk: None,
            disk_state: DiskState::Synced,
            swap: SwapState::default(),
            last_fold_applied: None,
            git_repo_present: None,
            commit_ctx: None,
        }
    }

    /// Path to the currently owned swap file, if any.
    #[cfg(test)]
    pub(crate) fn swap_path(&self) -> Option<&PathBuf> {
        self.swap.path()
    }

    /// Override the slot's swap ownership in tests that inject a custom swap
    /// path in a tempdir.
    #[cfg(test)]
    pub(crate) fn set_test_swap_path(&mut self, path: Option<PathBuf>) {
        self.swap.ownership = match path {
            None => SwapOwnership::None,
            Some(p) => {
                let is_scratch_name = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("scratch_"));
                if is_scratch_name || self.filename.is_none() {
                    SwapOwnership::Scratch { path: p }
                } else {
                    let canonical = self
                        .filename
                        .as_deref()
                        .map(super::swap_owner::canonical_swap_target)
                        .unwrap_or_default();
                    SwapOwnership::Named { canonical, path: p }
                }
            }
        };
    }

    /// `true` when this slot backs an explorer window (#55).
    pub(crate) fn is_explorer(&self) -> bool {
        self.kind == BufKind::Explorer
    }

    /// `true` when this slot is anything other than a user buffer — see
    /// [`BufKind`]. The whole of "is this special?" is this comparison;
    /// [`crate::app::App::slot_is_special`] is just the by-index wrapper.
    pub(crate) fn is_special(&self) -> bool {
        self.kind != BufKind::Normal
    }

    /// Record the content as the saved state, the one that is not modified.
    pub(super) fn snapshot_saved(&mut self) {
        self.saved = Some(SavedState {
            text: self.view.rope(),
            endofline: self.eol.endofline,
        });
        self.differs_cache.set(None);
    }

    /// Count the buffer as modified whatever it holds, until it is next saved:
    /// for content recovered from a swap file.
    pub(super) fn mark_unsaved(&mut self) {
        self.saved = None;
    }

    /// `true` when a save would not write what was last saved or loaded:
    /// the text differs, or `'fixendofline'` is off and `'endofline'` differs.
    ///
    /// `fixendofline` is the value in force for this buffer, which only
    /// [`App`](super::App) knows: ask [`App::is_dirty`](super::App::is_dirty).
    ///
    /// Read on every frame: see `differs_cache`.
    pub(super) fn is_dirty_given(&self, fixendofline: bool) -> bool {
        let Some(saved) = &self.saved else {
            return true;
        };
        (!fixendofline && self.eol.endofline != saved.endofline) || self.text_differs(&saved.text)
    }

    /// `true` when the content is not `saved`, memoized by `dirty_gen`.
    fn text_differs(&self, saved: &ropey::Rope) -> bool {
        let dg = self.view.dirty_gen();
        if let Some((cached_dg, differs)) = self.differs_cache.get()
            && cached_dg == dg
        {
            return differs;
        }
        // Ropey compares the lengths first, then the bytes, however either
        // rope is split into chunks.
        let differs = self.view.rope() != *saved;
        self.differs_cache.set(Some((dg, differs)));
        differs
    }

    // ── Document-handle accessors (#151 Stage 2b) ────────────────────────
    //
    // Thin forwarders onto `self.view` / `self.settings` so call sites that
    // used to read `slot.editor.X()` now read `slot.X()` — same shape,
    // smaller diff. `take_dirty` / `take_content_edits` / `take_content_reset`
    // drain the one-shot channels on the shared `Buffer`; callers must keep
    // exactly one drain site per channel (see `Buffer` doc).

    /// Shared reference to the document handle (content + edit channels).
    pub(crate) fn buffer(&self) -> &View {
        &self.view
    }

    /// Mutable reference to the document handle.
    pub(crate) fn buffer_mut(&mut self) -> &mut View {
        &mut self.view
    }

    /// Drain the shared Buffer's dirty flag (`true` if content changed
    /// since the last call on ANY view of this buffer).
    pub(crate) fn take_dirty(&self) -> bool {
        self.view.take_dirty()
    }

    /// Drain the shared Buffer's pending `ContentEdit` queue.
    pub(crate) fn take_content_edits(&self) -> Vec<ContentEdit> {
        self.view.take_pending_content_edits()
    }

    /// Drain the shared Buffer's pending content-reset flag.
    pub(crate) fn take_content_reset(&self) -> bool {
        self.view.take_pending_content_reset()
    }

    /// Whole-buffer content replace (no undo entry). Mirrors
    /// `Editor::set_content` — expressible purely in terms of the shared
    /// `Buffer` (no cursor/settings involved), so it lives here instead of
    /// needing a live `Editor`.
    pub(crate) fn set_content(&mut self, text: &str) {
        hjkl_engine::BufferEdit::replace_all(&mut self.view, text);
        self.view.clear_undo_redo();
        self.view.clear_pending_content_edits();
        self.view.set_pending_content_reset(true);
        self.view.mark_content_dirty();
    }

    /// Whole-buffer content replace for a slot with no live window editor to
    /// drive (#151 Stage 2b escape hatch, rule 5: e.g. an async format-worker
    /// result landing after the buffer's window was closed). Prefer routing
    /// through a live window editor (`Editor::set_content_undoable`) when one
    /// exists — this uses the slot's own `View` cursor (not necessarily where
    /// a user last looked) and an empty `MarkSnapshot` (explicitly supported as
    /// a no-op restore target — see `hjkl_buffer::UndoEntry` doc) since a
    /// windowless slot has no live marks/jumplist/changelist to snapshot.
    ///
    /// NOTE: it snapshots with [`Self::push_undo_headless`] and then calls
    /// [`Self::set_content`], which runs `clear_undo_redo` — so the snapshot
    /// just pushed is discarded and this path currently loses its undo step.
    /// Tracked as a backlog item; do not rely on undo surviving here.
    pub(crate) fn set_content_undoable_headless(&mut self, text: &str) {
        self.push_undo_headless();
        self.set_content(text);
    }

    /// Push the slot's own view onto the shared undo stack — the headless
    /// snapshot for an edit made with no live window editor in scope.
    pub(crate) fn push_undo_headless(&mut self) {
        let entry = hjkl_buffer::UndoEntry {
            rope: self.view.rope(),
            cursor: {
                let c = self.view.cursor();
                (c.row, c.col)
            },
            timestamp: SystemTime::now(),
            marks: hjkl_buffer::MarkSnapshot::default(),
        };
        self.view.push_undo_entry(entry);
        self.view.cap_undo(self.settings.undo_levels as usize);
        self.view.clear_redo();
    }

    /// Live settings (read-only) — the buffer-local template; see the
    /// struct doc.
    pub(crate) fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Live settings (mutable).
    pub(crate) fn settings_mut(&mut self) -> &mut Settings {
        &mut self.settings
    }

    /// Compare the slot's file, reached through `at`, with what was recorded.
    /// A slot with no name has no file to compare.
    pub(crate) fn on_disk(&self, at: &Path) -> std::io::Result<OnDisk> {
        let name = self.filename.as_deref().unwrap_or(at);
        DiskBaseline::compare(self.disk.as_ref(), name, at)
    }

    /// `true` when the slot's settings template has `readonly` set.
    pub(crate) fn is_readonly(&self) -> bool {
        self.settings.readonly
    }

    /// `true` when the slot's settings template allows edits. Test-only
    /// today (production sites all check the live editor's modifiable flag
    /// via `Editor::is_modifiable`, since edit-blocking only matters for a
    /// window that's actually being typed into).
    #[cfg(test)]
    pub(crate) fn is_modifiable(&self) -> bool {
        self.settings.modifiable
    }

    /// Set the buffer-local filetype on the settings template.
    pub(crate) fn set_filetype(&mut self, lang: &str) {
        self.settings.filetype = lang.to_string();
    }

    /// Gutter width for line numbers, mirroring `Editor::lnum_width`: a pure
    /// function of the settings template + current row count.
    pub(crate) fn lnum_width(&self) -> u16 {
        if self.settings.number || self.settings.relativenumber {
            let needed = self.view.row_count().to_string().len() + 1;
            needed.max(self.settings.numberwidth) as u16
        } else {
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pin every default `BufferSlot::new` installs. The ~11 slot-creation
    /// sites rely on these; a silent change here would flip behaviour at all
    /// of them at once (e.g. a slot born `dirty`, or `disk_state` other than
    /// `Synced` tripping the file-changed prompt on a scratch buffer).
    #[test]
    fn new_slot_defaults_are_pinned() {
        let before = Instant::now();
        let slot = BufferSlot::new(7, View::new(), Settings::default());
        let after = Instant::now();

        assert_eq!(slot.buffer_id, 7);
        assert_eq!(slot.kind, BufKind::Normal);
        assert!(!slot.is_explorer());
        assert!(!slot.is_special());
        let feat = BufferFeatures::default();
        assert_eq!(slot.features.syntax, feat.syntax);
        assert_eq!(slot.features.lsp, feat.lsp);
        assert_eq!(slot.features.hover, feat.hover);
        assert_eq!(slot.features.end_of_buffer, feat.end_of_buffer);
        assert_eq!(slot.view.row_count(), View::new().row_count());
        let defaults = Settings::default();
        assert_eq!(slot.settings.filetype, defaults.filetype);
        assert_eq!(slot.settings.modifiable, defaults.modifiable);
        assert_eq!(slot.settings.readonly, defaults.readonly);
        assert_eq!(slot.filename, None);
        assert!(!slot.is_dirty_given(true));
        assert!(!slot.is_new_file);
        assert!(!slot.is_untracked);
        assert!(slot.diag_signs.is_empty());
        assert!(slot.diag_signs_lsp.is_empty());
        assert!(slot.lsp_diags.is_empty());
        assert_eq!(slot.last_lsp_dirty_gen, None);
        assert_eq!(slot.settled_gen, View::new().dirty_gen());
        assert_eq!(slot.settled_fold_gen, View::new().fold_gen());
        assert!(slot.git_signs.is_empty());
        assert_eq!(slot.last_git_dirty_gen, None);
        assert!(slot.last_git_refresh_at >= before && slot.last_git_refresh_at <= after);
        assert!(slot.blame.is_empty());
        assert_eq!(slot.last_blame_dirty_gen, None);
        assert_eq!(slot.lsp_sent_end, None);
        assert!(slot.last_blame_refresh_at >= before && slot.last_blame_refresh_at <= after);
        assert_eq!(slot.saved.map(|saved| saved.text), Some(View::new().rope()));
        assert_eq!(slot.disk, None);
        assert_eq!(slot.disk_state, DiskState::Synced);
        assert_eq!(slot.swap.ownership, SwapOwnership::None);
        assert_eq!(slot.swap.last_flushed_gen, None);
        assert_eq!(slot.swap.declined_file_swap, None);
        assert_eq!(slot.last_fold_applied, None);
        assert_eq!(slot.git_repo_present, None);
        assert!(slot.commit_ctx.is_none());
    }

    /// Struct-update over the constructor is how sites express their distinct
    /// fields; the overrides must win and everything else stay at default.
    #[test]
    fn struct_update_overrides_only_named_fields() {
        let slot = BufferSlot {
            kind: BufKind::Explorer,
            is_untracked: true,
            filename: Some(PathBuf::from("/tmp/x.rs")),
            ..BufferSlot::new(1, View::new(), Settings::default())
        };
        assert!(slot.is_explorer());
        assert!(slot.is_untracked);
        assert_eq!(slot.filename, Some(PathBuf::from("/tmp/x.rs")));
        assert!(!slot.is_new_file);
        assert_eq!(slot.disk_state, DiskState::Synced);
        assert_eq!(slot.swap_path(), None);
    }
}
