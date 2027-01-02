//! Editor settings and SPEC [`crate::types::Options`] conversion.

use super::Editor;

/// Vim-style options surfaced by `:set`. New fields land here as
/// individual ex commands gain `:set` plumbing.
#[derive(Debug, Clone)]
pub struct Settings {
    /// Spaces per shift step for `>>` / `<<` / `Ctrl-T` / `Ctrl-D`.
    pub shiftwidth: usize,
    /// Visual width of a `\t` character. Stored for future render
    /// hookup; not yet consumed by the buffer renderer.
    pub tabstop: usize,
    /// When true, `/` / `?` patterns and `:s/.../.../` ignore case
    /// without an explicit `i` flag.
    pub ignore_case: bool,
    /// When true *and* `ignore_case` is true, an uppercase letter in
    /// the pattern flips that search back to case-sensitive. Matches
    /// vim's `:set smartcase`. Default `false`.
    pub smartcase: bool,
    /// Highlight every match of the armed search pattern. Matches vim's
    /// `:set hlsearch`. Default `true`.
    ///
    /// Distinct from `:nohlsearch`, which disarms the *pattern* for this
    /// search; this suppresses the highlight while leaving the pattern armed,
    /// so `n` / `N` keep working. The host reads it when building the render
    /// frame.
    pub hlsearch: bool,
    /// Highlight matches as the search pattern is typed, before it is
    /// submitted. Matches vim's `:set incsearch`. Default `true`. The host
    /// reads it in its search-prompt live-preview path.
    pub incsearch: bool,
    /// Honour a `vim:` / `ex:` / `vi:` modeline in files as they are opened.
    /// Matches vim's `:set modeline`. Default `true`.
    ///
    /// Read by the host when it opens a buffer, so changing it affects
    /// **subsequently** opened files — vim's behaviour, since the scan has
    /// already happened for a file that is open.
    pub modeline: bool,
    /// How many lines at each end of a file are scanned for a modeline.
    /// Matches vim's `:set modelines`. Default `5`.
    pub modelines: u32,
    /// Wrap searches past buffer ends. Matches vim's `:set wrapscan`.
    /// Default `true`.
    pub wrapscan: bool,
    /// Wrap column for `gq{motion}` text reflow. Vim's default is 79.
    pub textwidth: usize,
    /// When `true`, the Tab key in insert mode inserts `tabstop` spaces
    /// instead of a literal `\t`. Matches vim's `:set expandtab`.
    /// Default `false`.
    pub expandtab: bool,
    /// Soft tab stop in spaces. When `> 0`, Tab inserts spaces to the
    /// next softtabstop boundary (when `expandtab`), and Backspace at the
    /// end of a softtabstop-aligned space run deletes the entire run as
    /// if it were one tab. `0` disables. Matches vim's `:set softtabstop`.
    pub softtabstop: usize,
    /// Soft-wrap mode the renderer + scroll math + `gj` / `gk` use.
    /// Default is [`hjkl_buffer::Wrap::None`] — long lines extend
    /// past the right edge and `top_col` clips the left side.
    /// `:set wrap` flips to char-break wrap; `:set linebreak` flips
    /// to word-break wrap; `:set nowrap` resets.
    pub wrap: hjkl_buffer::Wrap,
    /// When true, the engine drops every edit before it touches the
    /// buffer — undo, dirty flag, and change log all stay clean.
    /// Matches vim's `:set readonly` / `:set ro`. Default `false`.
    pub readonly: bool,
    /// When `false`, ALL buffer modifications are blocked, including entering
    /// insert/replace mode. Matches vim's `:set nomodifiable` / `:set noma`.
    /// Default `true`.
    pub modifiable: bool,
    /// When `true`, pressing Enter in insert mode copies the leading
    /// whitespace of the current line onto the new line. Matches vim's
    /// `:set autoindent`. Default `true` (vim parity).
    pub autoindent: bool,
    /// When `true`, bumps indent by one `shiftwidth` after a line ending
    /// in `{` / `(` / `[`, and strips one indent unit when the user types
    /// `}` / `)` / `]` on a whitespace-only line. See `compute_enter_indent`
    /// in `vim.rs` for the tree-sitter plug-in seam. Default `true`.
    pub smartindent: bool,
    /// Cap on undo-stack length. Older entries are pruned past this
    /// bound. `0` means unlimited. Matches vim's `:set undolevels`.
    /// Default `1000`.
    pub undo_levels: u32,
    /// When `true`, cursor motions inside insert mode break the
    /// current undo group (so a single `u` only reverses the run of
    /// keystrokes that preceded the motion). Default `true`.
    /// Currently a no-op — engine doesn't yet break the undo group
    /// on insert-mode motions; field is wired through `:set
    /// undobreak` for forward compatibility.
    pub undo_break_on_motion: bool,
    /// Vim-flavoured "what counts as a word" character class.
    /// Comma-separated tokens: `@` = `is_alphabetic()`, `_` = literal
    /// `_`, `48-57` = decimal char range, bare integer = single char
    /// code, single ASCII punctuation = literal. Default
    /// `"@,48-57,_,192-255"` matches vim.
    pub iskeyword: String,
    /// Multi-key sequence timeout (e.g. `gg`, `dd`). When the user
    /// pauses longer than this between keys, any pending prefix is
    /// abandoned and the next key starts a fresh sequence. Matches
    /// vim's `:set timeoutlen` / `:set tm` (millis). Default 1000ms.
    pub timeout_len: core::time::Duration,
    /// When true, render absolute line numbers in the gutter. Matches
    /// vim's `:set number` / `:set nu`. Default `true`.
    pub number: bool,
    /// When true, render line numbers as offsets from the cursor row.
    /// Combined with `number`, the cursor row shows its absolute number
    /// while other rows show the relative offset (vim's `nu+rnu` hybrid).
    /// Matches vim's `:set relativenumber` / `:set rnu`. Default `false`.
    pub relativenumber: bool,
    /// Minimum gutter width in cells for the line-number column.
    /// Width grows past this to fit the largest displayed number.
    /// Matches vim's `:set numberwidth` / `:set nuw`. Default `4`.
    /// Range 1..=20.
    pub numberwidth: usize,
    /// Highlight the row where the cursor sits. Matches vim's `:set cursorline`.
    ///
    /// Default `true` — a deliberate hjkl divergence from vim, which defaults
    /// to `nocursorline`. Must stay in lockstep with
    /// [`crate::types::Options::default`].
    pub cursorline: bool,
    /// Highlight the column where the cursor sits. Matches vim's `:set cursorcolumn`.
    /// Default `false` — vim parity (`nocursorcolumn`).
    pub cursorcolumn: bool,
    /// Sign-column display mode. Matches vim's `:set signcolumn`.
    /// Default [`crate::types::SignColumnMode::Auto`].
    pub signcolumn: crate::types::SignColumnMode,
    /// Number of cells reserved for a fold-marker gutter.
    /// Matches vim's `:set foldcolumn`. Default `0`.
    pub foldcolumn: u32,
    /// How folds are automatically generated. Default `Expr` (tree-sitter).
    /// Alias `fdm`. Matches vim's `:set foldmethod`.
    pub foldmethod: crate::types::FoldMethod,
    /// Enable automatic folds. Default `true`. Alias `fen`.
    /// Matches vim's `:set foldenable`.
    pub foldenable: bool,
    /// Level at which auto-folds start open. `99` = all open (default). Alias `fls`.
    /// Matches vim's `:set foldlevelstart`.
    pub foldlevelstart: u32,
    /// Open/close markers for `foldmethod=marker`, comma-separated `open,close`.
    /// Matches vim's `:set foldmarker` / `fmr`. Default `"{{{,}}}"`.
    pub foldmarker: String,
    /// Comma-separated 1-based column indices for vertical rulers.
    /// Matches vim's `:set colorcolumn`. Default `""`.
    pub colorcolumn: String,
    /// Format options flags (subset of vim's `formatoptions`).
    /// `r` — auto-continue line comments on `<Enter>` in insert mode.
    /// `o` — auto-continue line comments on `o` / `O` in normal mode.
    /// `t` — wrap typed text at `textwidth`.
    /// `c` — wrap typed comment text at `textwidth`, repeating the leader.
    /// Default `"tro"`.
    pub formatoptions: String,
    /// When `false`, typed text never wraps, whatever `formatoptions` says.
    /// For text where a line break changes the meaning, such as a one-line
    /// prompt or a buffer with one record per line. Set by the host, not a
    /// `:set` option, so it is never saved with the user's options. `gq` still
    /// reflows. Default `true`.
    pub auto_wrap: bool,
    /// Comment leaders in vim's `comments` format (`{flags}:{string},…`),
    /// which auto-wrap under `formatoptions` `c` repeats on the new line.
    /// Matches vim's `:set comments` / `:set com`. Default nvim's.
    pub comments: String,
    /// Active filetype (language name) for the current buffer.
    /// Used by comment-continuation and future language-aware features.
    /// Matches vim's `:set filetype` / `:set ft`. Default `""` (plain text).
    pub filetype: String,
    /// Override comment-string for the current buffer.
    ///
    /// When non-empty, used by `toggle_comment_range` instead of the
    /// per-filetype default from `hjkl_lang::comment::commentstring_for_lang`.
    /// Follows vim's `:set commentstring=…` — use `%s` as the text placeholder
    /// (e.g. `"// %s"`) for compatibility; the toggle strips/inserts only the
    /// prefix/suffix portion (before/after `%s`).  An empty string means "use
    /// the filetype default".  Default `""`.
    pub commentstring: String,
    /// Program run by `:make` (vim's `makeprg`). Its stdout+stderr are parsed
    /// via the errorformat into the quickfix list. Default `"cargo check"`.
    pub makeprg: String,
    /// Comma-separated list of errorformat patterns used by `:cexpr` /
    /// `:lgetexpr` etc. to parse text into quickfix entries. Follows vim's
    /// `'errorformat'` / `'efm'`. Default: `"%f:%l:%c:%m,%f:%l:%m,%l:%c:%m"`.
    pub errorformat: String,
    /// When `true`, typing an opening bracket or quote automatically inserts
    /// the matching close character and parks the cursor between them.
    /// Matches vim's `set autopairs` (Neovim) / nvim-autopairs behaviour.
    /// Default `true`.
    pub autopair: bool,
    /// When `true`, typing `>` to close an HTML/XML opening tag automatically
    /// inserts `</tagname>` after the cursor. Only fires for filetypes in the
    /// HTML/XML family (`html`, `xml`, `svg`, `jsx`, `tsx`, `vue`, `svelte`).
    /// Matches common editor "autoclose tag" behaviour. Default: `true` for
    /// those filetypes (the caller gates on filetype), `true` stored here so
    /// `:set noautoclose-tag` can disable it globally.
    pub autoclose_tag: bool,
    /// Minimum context rows kept visible above/below the cursor when scrolling.
    /// Capped at (height - 1) / 2 for tiny viewports. `0` = no margin.
    /// Matches vim's `:set scrolloff` / `:set so`. Default `5`.
    pub scrolloff: usize,
    /// Minimum context columns kept visible left/right of the cursor (no-wrap
    /// mode only). `0` = no margin (vim default). Matches `:set sidescrolloff`.
    /// Default `0`.
    pub sidescrolloff: usize,
    /// Auto-reload a clean buffer when its file changes on disk. Matches vim's
    /// `:set autoread`. Default `true`. Consumed by the host's `:checktime`.
    pub autoreload: bool,
    /// Enable vim-sneak style two-char digraph jump via `s` (forward) and
    /// `S` (backward). When `true` (default), `s`/`S` no longer behave as
    /// vim's built-in substitute-char / substitute-line; `;`/`,` smart-fall-
    /// back to sneak-repeat when the last horizontal motion was a sneak.
    /// Set `:set nomotion_sneak` to revert `s`/`S` to stock vim behavior.
    /// Default `true` — **BREAKING** for users relying on `s` = substitute-char.
    pub motion_sneak: bool,
    /// Render invisible characters (tabs, trailing spaces, EOL markers).
    /// Matches vim's `:set list` / `:set nolist`. Default `false`.
    pub list: bool,
    /// Show Nerd-Font filetype icons in the tabline. `:set tabline_icons` /
    /// `:set notabline_icons`. Default `true`.
    pub tabline_icons: bool,
    /// Show inline git blame as end-of-line virtual text on the cursor line
    /// (gitsigns-style). Default `true`. (#202)
    pub blame_inline: bool,
    /// Inline diagnostic ghost-text mode (Error-Lens style `// message` at the
    /// end of the line). Default [`crate::types::DiagInlineMode::All`].
    pub diagnostics_inline: crate::types::DiagInlineMode,
    /// Characters used to represent invisibles when `list` is on.
    /// Matches vim's `:set listchars` / `:set lcs`.
    pub listchars: crate::types::ListChars,
    /// Render thin vertical indent guides at every `shiftwidth`-aligned
    /// column. hjkl-specific. Default `true`.
    pub indent_guides: bool,
    /// Character used to draw indent guides. Default `'│'`.
    pub indent_guide_char: char,
    /// Enable inline color-literal preview. hjkl-specific. Default `true`.
    pub colorizer: bool,
    /// Filetype allowlist for the colorizer. Default CSS/template languages.
    pub colorizer_filetypes: Vec<String>,
    /// Run hjkl-mangler formatter before each `:w` save. Default `false`.
    pub format_on_save: bool,
    /// Strip trailing whitespace before each `:w` save. Default `false`.
    pub trim_trailing_whitespace: bool,
    /// Enable helix-style rainbow bracket coloring. hjkl-specific. Default `true`.
    pub rainbow_brackets: bool,
    /// Milliseconds of inactivity before swap-file write. Default `4000`.
    /// Matches Vim's `updatetime`; alias `ut`.
    pub updatetime: u32,
    /// Highlight matching bracket pair under the cursor. hjkl-specific. Default `true`.
    /// `:set nomatchparen` / `:set mps` to toggle. Only the char-scan path
    /// (C-style brackets) is active; tag-pair matching is pending #240.
    pub matchparen: bool,
    /// Vim `'fixendofline'` / `'fixeol'`. Default `true`: add the missing
    /// final newline on write. See [`crate::types::Options::fixendofline`] —
    /// its buffer-local partner `'endofline'` is host state, not a setting.
    pub fixendofline: bool,
    /// Smooth-scroll animation duration for page/recenter motions, ms.
    /// `:set scroll_duration_ms`. Default `0` (instant — animation off).
    pub scroll_duration_ms: u16,
    /// When `true`, char-wise Visual selections are treated as
    /// **half-open** (exclusive end): the cell at the cursor/head position
    /// is NOT included in the selection. This matches VSCode / kakoune
    /// bar-cursor semantics where the caret sits *between* characters.
    /// Default `false` (vim inclusive). The vim oracle path must leave this
    /// at `false`; set it programmatically for VSCode keybinding mode.
    pub selection_exclusive: bool,
    /// How coarsely a single `u` (or Ctrl+Z) step walks back through
    /// changes made during an insert session.
    ///
    /// - `InsertSession` (default, vim parity): one undo step reverts the
    ///   entire session from `i` to `<Esc>`. This is byte-identical to
    ///   vim's behaviour and must never be changed for the vim path.
    /// - `Word`: mid-session undo breaks are inserted at word boundaries
    ///   (non-whitespace char following whitespace, or a newline). One
    ///   step of `u` then reverts roughly one word of typing at a time —
    ///   matching VSCode's "edit-chunked Ctrl+Z" experience.
    ///
    /// The vim oracle path **must** leave this at `InsertSession`.
    /// VSCode keybinding mode sets it to `Word` via
    /// `propagate_vscode_settings`. Other future FSMs may choose freely.
    pub undo_granularity: UndoGranularity,
}

/// Controls the granularity of per-insert-session undo steps.
///
/// Discipline-agnostic: vim uses `InsertSession`, VSCode uses `Word`.
/// Future FSMs (emacs, kakoune, …) may adopt either or add new variants.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UndoGranularity {
    /// One `u` step reverts the entire insert session (vim default).
    #[default]
    InsertSession,
    /// Mid-session undo breaks at word boundaries (non-whitespace after
    /// whitespace, or newline). Matches VSCode's Ctrl+Z granularity.
    Word,
}

/// Translate the engine-internal soft-wrap mode into the SPEC one.
///
/// The two enums are 1:1; this exists so the mapping lives in exactly one
/// place instead of being copy-pasted at every `Settings` ↔ `Options`
/// boundary. Inverse of [`wrap_from_mode`].
fn wrap_to_mode(wrap: hjkl_buffer::Wrap) -> crate::types::WrapMode {
    match wrap {
        hjkl_buffer::Wrap::None => crate::types::WrapMode::None,
        hjkl_buffer::Wrap::Char => crate::types::WrapMode::Char,
        hjkl_buffer::Wrap::Word => crate::types::WrapMode::Word,
    }
}

/// Translate a SPEC soft-wrap mode into the engine-internal one.
/// Inverse of [`wrap_to_mode`].
fn wrap_from_mode(mode: crate::types::WrapMode) -> hjkl_buffer::Wrap {
    match mode {
        crate::types::WrapMode::None => hjkl_buffer::Wrap::None,
        crate::types::WrapMode::Char => hjkl_buffer::Wrap::Char,
        crate::types::WrapMode::Word => hjkl_buffer::Wrap::Word,
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            shiftwidth: 4,
            tabstop: 4,
            softtabstop: 4,
            ignore_case: true,
            smartcase: true,
            hlsearch: true,
            incsearch: true,
            modeline: true,
            modelines: 5,
            wrapscan: true,
            textwidth: 79,
            expandtab: true,
            wrap: hjkl_buffer::Wrap::None,
            readonly: false,
            modifiable: true,
            autoindent: true,
            smartindent: true,
            undo_levels: 1000,
            undo_break_on_motion: true,
            iskeyword: "@,48-57,_,192-255".to_string(),
            timeout_len: core::time::Duration::from_millis(1000),
            number: true,
            relativenumber: false,
            numberwidth: 4,
            cursorline: true,
            cursorcolumn: false,
            signcolumn: crate::types::SignColumnMode::Auto,
            foldcolumn: 0,
            foldmethod: crate::types::FoldMethod::Expr,
            foldenable: true,
            foldlevelstart: 99,
            foldmarker: "{{{,}}}".to_string(),
            colorcolumn: String::new(),
            formatoptions: "tro".to_string(),
            auto_wrap: true,
            comments: "s1:/*,mb:*,ex:*/,://,b:#,:%,:XCOMM,n:>,fb:-".to_string(),
            filetype: String::new(),
            commentstring: String::new(),
            makeprg: "cargo check".to_string(),
            errorformat: "%f:%l:%c:%m,%f:%l:%m,%l:%c:%m".to_string(),
            autopair: true,
            autoclose_tag: true,
            scrolloff: 5,
            sidescrolloff: 0,
            autoreload: true,
            motion_sneak: true,
            list: false,
            tabline_icons: true,
            blame_inline: true,
            diagnostics_inline: crate::types::DiagInlineMode::All,
            listchars: crate::types::ListChars::default(),
            indent_guides: true,
            indent_guide_char: '│',
            colorizer: true,
            colorizer_filetypes: vec![
                "css".to_string(),
                "scss".to_string(),
                "sass".to_string(),
                "less".to_string(),
                "html".to_string(),
                "vue".to_string(),
                "svelte".to_string(),
                "tailwindcss".to_string(),
                "toml".to_string(),
                "lua".to_string(),
                "vim".to_string(),
            ],
            format_on_save: true,
            trim_trailing_whitespace: false,
            rainbow_brackets: true,
            updatetime: 4000,
            matchparen: true,
            fixendofline: true,
            scroll_duration_ms: 0,
            selection_exclusive: false,
            undo_granularity: UndoGranularity::InsertSession,
        }
    }
}

impl Settings {
    /// Read these settings as a SPEC [`crate::types::Options`] snapshot.
    /// Pure [`Settings`] surface — usable without an [`Editor`] (#151 Phase
    /// D / Stage 2b: `BufferSlot` holds a bare `Settings` template for
    /// windowless slots). [`Editor::current_options`] delegates here.
    ///
    /// **Exhaustive by construction** — every [`crate::types::Options`] field
    /// is listed explicitly, with no `..Options::default()` backfill. That
    /// matters because callers do read-modify-apply through this seam
    /// (`current_options()` → tweak one field → `apply_options()`); a
    /// default-filled field would silently reset every option the caller
    /// didn't touch. [`Settings::apply_options`] is the exact inverse: adding
    /// a field to one without the other breaks the round trip pinned by
    /// `settings_options_round_trip_is_identity`.
    ///
    pub fn to_options(&self) -> crate::types::Options {
        crate::types::Options {
            tabstop: self.tabstop as u32,
            shiftwidth: self.shiftwidth as u32,
            expandtab: self.expandtab,
            softtabstop: self.softtabstop as u32,
            iskeyword: self.iskeyword.clone(),
            ignorecase: self.ignore_case,
            smartcase: self.smartcase,
            hlsearch: self.hlsearch,
            incsearch: self.incsearch,
            wrapscan: self.wrapscan,
            autoindent: self.autoindent,
            smartindent: self.smartindent,
            timeout_len: self.timeout_len,
            undo_levels: self.undo_levels,
            undo_break_on_motion: self.undo_break_on_motion,
            readonly: self.readonly,
            modifiable: self.modifiable,
            wrap: wrap_to_mode(self.wrap),
            textwidth: self.textwidth as u32,
            number: self.number,
            relativenumber: self.relativenumber,
            numberwidth: self.numberwidth,
            cursorline: self.cursorline,
            cursorcolumn: self.cursorcolumn,
            signcolumn: self.signcolumn,
            foldcolumn: self.foldcolumn,
            foldmethod: self.foldmethod,
            foldenable: self.foldenable,
            foldlevelstart: self.foldlevelstart,
            foldmarker: self.foldmarker.clone(),
            colorcolumn: self.colorcolumn.clone(),
            formatoptions: self.formatoptions.clone(),
            comments: self.comments.clone(),
            filetype: self.filetype.clone(),
            scrolloff: self.scrolloff,
            sidescrolloff: self.sidescrolloff,
            modeline: self.modeline,
            modelines: self.modelines,
            autoreload: self.autoreload,
            motion_sneak: self.motion_sneak,
            list: self.list,
            listchars: self.listchars.clone(),
            indent_guides: self.indent_guides,
            indent_guide_char: self.indent_guide_char,
            colorizer: self.colorizer,
            colorizer_filetypes: self.colorizer_filetypes.clone(),
            format_on_save: self.format_on_save,
            trim_trailing_whitespace: self.trim_trailing_whitespace,
            rainbow_brackets: self.rainbow_brackets,
            updatetime: self.updatetime,
            matchparen: self.matchparen,
            fixendofline: self.fixendofline,
        }
    }

    /// Apply a SPEC [`crate::types::Options`] overlay onto these settings.
    /// Pure [`Settings`] surface — see [`Settings::to_options`].
    /// [`Editor::apply_options`] delegates here.
    ///
    /// Writes every `Options` field that has a `Settings` counterpart, so it
    /// is the exact inverse of [`Settings::to_options`]. `Settings`-only
    /// fields (`commentstring`, `makeprg`, `errorformat`, `autopair`,
    /// `autoclose_tag`, `tabline_icons`, `blame_inline`,
    /// `diagnostics_inline`, `scroll_duration_ms`, `selection_exclusive`,
    /// `undo_granularity`, `auto_wrap`) are host-set and deliberately left
    /// untouched.
    pub fn apply_options(&mut self, opts: &crate::types::Options) {
        self.shiftwidth = opts.shiftwidth as usize;
        self.tabstop = opts.tabstop as usize;
        self.softtabstop = opts.softtabstop as usize;
        self.textwidth = opts.textwidth as usize;
        self.expandtab = opts.expandtab;
        self.ignore_case = opts.ignorecase;
        self.smartcase = opts.smartcase;
        self.hlsearch = opts.hlsearch;
        self.incsearch = opts.incsearch;
        self.modeline = opts.modeline;
        self.modelines = opts.modelines;
        self.wrapscan = opts.wrapscan;
        self.wrap = wrap_from_mode(opts.wrap);
        self.readonly = opts.readonly;
        self.modifiable = opts.modifiable;
        self.autoindent = opts.autoindent;
        self.smartindent = opts.smartindent;
        self.undo_levels = opts.undo_levels;
        self.undo_break_on_motion = opts.undo_break_on_motion;
        self.iskeyword.clone_from(&opts.iskeyword);
        self.timeout_len = opts.timeout_len;
        self.number = opts.number;
        self.relativenumber = opts.relativenumber;
        self.numberwidth = opts.numberwidth;
        self.cursorline = opts.cursorline;
        self.cursorcolumn = opts.cursorcolumn;
        self.signcolumn = opts.signcolumn;
        self.foldcolumn = opts.foldcolumn;
        self.foldmethod = opts.foldmethod;
        self.foldenable = opts.foldenable;
        self.foldlevelstart = opts.foldlevelstart;
        self.foldmarker.clone_from(&opts.foldmarker);
        self.colorcolumn.clone_from(&opts.colorcolumn);
        self.formatoptions.clone_from(&opts.formatoptions);
        self.comments.clone_from(&opts.comments);
        self.filetype.clone_from(&opts.filetype);
        self.scrolloff = opts.scrolloff;
        self.sidescrolloff = opts.sidescrolloff;
        self.autoreload = opts.autoreload;
        self.motion_sneak = opts.motion_sneak;
        self.list = opts.list;
        self.listchars = opts.listchars.clone();
        self.indent_guides = opts.indent_guides;
        self.indent_guide_char = opts.indent_guide_char;
        self.colorizer = opts.colorizer;
        self.colorizer_filetypes
            .clone_from(&opts.colorizer_filetypes);
        self.format_on_save = opts.format_on_save;
        self.trim_trailing_whitespace = opts.trim_trailing_whitespace;
        self.rainbow_brackets = opts.rainbow_brackets;
        self.updatetime = opts.updatetime;
        self.matchparen = opts.matchparen;
        self.fixendofline = opts.fixendofline;
    }
}

/// Translate a SPEC [`crate::types::Options`] into the engine's
/// internal [`Settings`] representation. Field-by-field map; the
/// shapes are isomorphic except for type widths
/// (`u32` vs `usize`, [`crate::types::WrapMode`] vs
/// [`hjkl_buffer::Wrap`]). 0.1.0 (Patch C-δ) collapses both into one
/// type once the `Editor<B, H>::new(buffer, host, options)` constructor
/// is the canonical entry point.
pub(super) fn settings_from_options(o: &crate::types::Options) -> Settings {
    Settings {
        shiftwidth: o.shiftwidth as usize,
        tabstop: o.tabstop as usize,
        softtabstop: o.softtabstop as usize,
        ignore_case: o.ignorecase,
        smartcase: o.smartcase,
        hlsearch: o.hlsearch,
        incsearch: o.incsearch,
        modeline: o.modeline,
        modelines: o.modelines,
        wrapscan: o.wrapscan,
        textwidth: o.textwidth as usize,
        expandtab: o.expandtab,
        wrap: wrap_from_mode(o.wrap),
        readonly: o.readonly,
        modifiable: o.modifiable,
        autoindent: o.autoindent,
        smartindent: o.smartindent,
        undo_levels: o.undo_levels,
        undo_break_on_motion: o.undo_break_on_motion,
        iskeyword: o.iskeyword.clone(),
        timeout_len: o.timeout_len,
        number: o.number,
        relativenumber: o.relativenumber,
        numberwidth: o.numberwidth,
        cursorline: o.cursorline,
        cursorcolumn: o.cursorcolumn,
        signcolumn: o.signcolumn,
        foldcolumn: o.foldcolumn,
        foldmethod: o.foldmethod,
        foldenable: o.foldenable,
        foldlevelstart: o.foldlevelstart,
        foldmarker: o.foldmarker.clone(),
        colorcolumn: o.colorcolumn.clone(),
        formatoptions: o.formatoptions.clone(),
        auto_wrap: true,
        comments: o.comments.clone(),
        filetype: o.filetype.clone(),
        commentstring: String::new(),
        makeprg: "cargo check".to_string(),
        errorformat: "%f:%l:%c:%m,%f:%l:%m,%l:%c:%m".to_string(),
        autopair: true,
        autoclose_tag: true,
        scrolloff: o.scrolloff,
        sidescrolloff: o.sidescrolloff,
        autoreload: o.autoreload,
        motion_sneak: o.motion_sneak,
        list: o.list,
        tabline_icons: true,
        blame_inline: true,
        diagnostics_inline: crate::types::DiagInlineMode::All,
        listchars: o.listchars.clone(),
        indent_guides: o.indent_guides,
        indent_guide_char: o.indent_guide_char,
        colorizer: o.colorizer,
        colorizer_filetypes: o.colorizer_filetypes.clone(),
        format_on_save: o.format_on_save,
        trim_trailing_whitespace: o.trim_trailing_whitespace,
        rainbow_brackets: o.rainbow_brackets,
        updatetime: o.updatetime,
        matchparen: o.matchparen,
        fixendofline: o.fixendofline,
        scroll_duration_ms: 0,
        // `selection_exclusive` is not part of `Options` — it is set
        // programmatically by the host (e.g. VSCode keybinding mode via
        // `propagate_vscode_settings`). Default to `false` (vim inclusive).
        selection_exclusive: false,
        // `undo_granularity` is not part of `Options` — set programmatically
        // by the host. Default: `InsertSession` (vim parity).
        undo_granularity: UndoGranularity::InsertSession,
    }
}

impl<H: crate::types::Host> Editor<hjkl_buffer::View, H> {
    /// Update the active `iskeyword` spec for word motions
    /// (`w`/`b`/`e`/`ge` and engine-side `*`/`#` pickup). 0.0.28
    /// hoisted iskeyword storage out of `View` — `Editor` is the
    /// single owner now. Equivalent to assigning
    /// `settings_mut().iskeyword` directly; the dedicated setter is
    /// retained for source-compatibility with 0.0.27 callers.
    pub fn set_iskeyword(&mut self, spec: impl Into<String>) {
        self.settings.iskeyword = spec.into();
    }

    /// Live settings (read-only). `:set` mutates these via
    /// [`Editor::settings_mut`].
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Live settings (mutable). `:set` flows through here to mutate
    /// shiftwidth / tabstop / textwidth / ignore_case / wrap. Hosts
    /// configuring at startup typically construct a [`Settings`]
    /// snapshot and overwrite via `*editor.settings_mut() = …`.
    pub fn settings_mut(&mut self) -> &mut Settings {
        &mut self.settings
    }

    /// Set the active filetype (language name) for the current buffer.
    /// Used by comment-continuation and future language-aware features.
    /// Equivalent to `:set filetype=<lang>`. Pass `""` to clear.
    pub fn set_filetype(&mut self, lang: &str) {
        self.settings.filetype = lang.to_string();
    }

    /// Returns `true` when `:set readonly` is active. Convenience
    /// accessor for hosts that cannot import the internal [`Settings`]
    /// type. Phase 5 binary uses this to gate `:w` writes.
    pub fn is_readonly(&self) -> bool {
        self.settings.readonly
    }

    /// Returns `true` when the buffer is modifiable (default). When `false`
    /// (`:set nomodifiable`), ALL edits and insert-mode entry are blocked.
    pub fn is_modifiable(&self) -> bool {
        self.settings.modifiable
    }

    /// Read the engine's current settings as a SPEC
    /// [`crate::types::Options`].
    ///
    /// Bridges between the legacy [`Settings`] (which carries fewer
    /// fields than SPEC) and the planned 0.1.0 trait surface. Fields
    /// not present in `Settings` fall back to vim defaults (e.g.,
    /// `expandtab=false`, `wrapscan=true`, `timeout_len=1000ms`).
    /// Once trait extraction lands, this becomes the canonical config
    /// reader and `Settings` retires.
    pub fn current_options(&self) -> crate::types::Options {
        self.settings.to_options()
    }

    /// Apply a SPEC [`crate::types::Options`] to the engine's settings.
    /// Only the fields backed by today's [`Settings`] take effect;
    /// remaining options become live once trait extraction wires them
    /// through.
    pub fn apply_options(&mut self, opts: &crate::types::Options) {
        self.settings.apply_options(opts);
    }
}

// ---- Settings ↔ Options conversion tests ----------------------------------
//
// `Settings::to_options` used to map ~20 fields and backfill the rest with
// `..Options::default()`, while `Settings::apply_options` wrote (nearly) all of
// them. Read-modify-apply callers (`Editor::current_options()` → tweak one
// field → `Editor::apply_options()`, e.g. the nvim-API `set_lines` modeline
// overlay) therefore silently reset every unmapped option to its SPEC default.
// These tests pin the seam shut.

#[cfg(test)]
mod options_conversion_tests {
    use super::*;
    use crate::types::{
        DefaultHost,
        DiagInlineMode,
        FoldMethod,
        ListChars,
        Options,
        SignColumnMode,
        WrapMode,
    };
    use hjkl_buffer::View;

    /// An `Options` value in which EVERY field differs from
    /// `Options::default()`, so a lossy conversion cannot hide behind a
    /// coincidentally-matching default.
    fn all_non_default_options() -> Options {
        let o = Options {
            tabstop: 7,
            shiftwidth: 3,
            expandtab: false,
            softtabstop: 2,
            iskeyword: "@,_,45".to_string(),
            ignorecase: false,
            smartcase: false,
            hlsearch: false,
            incsearch: false,
            wrapscan: false,
            autoindent: false,
            smartindent: false,
            timeout_len: core::time::Duration::from_millis(250),
            undo_levels: 42,
            undo_break_on_motion: false,
            readonly: true,
            modifiable: false,
            wrap: WrapMode::Word,
            textwidth: 100,
            number: false,
            relativenumber: true,
            numberwidth: 9,
            cursorline: true,
            cursorcolumn: false,
            signcolumn: SignColumnMode::Yes,
            foldcolumn: 3,
            foldmethod: FoldMethod::Marker,
            foldenable: false,
            foldlevelstart: 0,
            foldmarker: "<<<,>>>".to_string(),
            colorcolumn: "80,120".to_string(),
            formatoptions: "r".to_string(),
            comments: ":#".to_string(),
            filetype: "rust".to_string(),
            scrolloff: 11,
            sidescrolloff: 13,
            modeline: false,
            modelines: 8,
            autoreload: false,
            motion_sneak: false,
            list: true,
            listchars: ListChars {
                tab_lead: '»',
                tab_fill: None,
                space: Some('␣'),
                trail: Some('·'),
                eol: Some('¬'),
                nbsp: Some('⍽'),
                extends: Some('>'),
                precedes: Some('<'),
            },
            indent_guides: false,
            indent_guide_char: '|',
            colorizer: false,
            colorizer_filetypes: vec!["zig".to_string()],
            format_on_save: false,
            trim_trailing_whitespace: true,
            rainbow_brackets: false,
            updatetime: 250,
            matchparen: false,
            fixendofline: false,
        };
        // Guard the guard: if a future field lands with a value that happens to
        // equal the default, this literal stops proving anything for it.
        let d = Options::default();
        assert_ne!(o, d, "fixture must differ from Options::default()");
        o
    }

    /// `apply_options` then `current_options` must be the IDENTITY on every
    /// field the engine stores. Fails today for `number`, `cursorline`,
    /// `signcolumn`, the fold options, `listchars`, `colorizer*`, … — the
    /// whole set `to_options` used to backfill from the default.
    #[test]
    fn settings_options_round_trip_is_identity() {
        let mut ed = Editor::new(View::new(), DefaultHost::new(), Options::default());
        let want = all_non_default_options();
        ed.apply_options(&want);

        let got = ed.current_options();
        assert_eq!(
            got, want,
            "current_options() must echo apply_options() field-for-field"
        );
    }

    /// A second pass must not drift: `apply(current())` is a fixed point.
    #[test]
    fn round_trip_is_idempotent() {
        let mut ed = Editor::new(View::new(), DefaultHost::new(), Options::default());
        ed.apply_options(&all_non_default_options());
        let first = ed.current_options();
        ed.apply_options(&first);
        assert_eq!(ed.current_options(), first);
    }

    /// `hlsearch`, `incsearch`, `modeline` and `modelines` used to have no
    /// `Settings` storage, so `to_options` echoed the SPEC default and a
    /// caller could not move them. They are real fields now — this pins the
    /// direction of that change, so a regression that drops the storage again
    /// shows up as "echoed the default" rather than silently ignoring `:set`.
    #[test]
    fn search_and_modeline_options_round_trip_through_settings() {
        let mut ed = Editor::new(View::new(), DefaultHost::new(), Options::default());
        let want = all_non_default_options();
        ed.apply_options(&want);
        let got = ed.current_options();
        assert_eq!(got.hlsearch, want.hlsearch);
        assert_eq!(got.incsearch, want.incsearch);
        assert_eq!(got.modeline, want.modeline);
        assert_eq!(got.modelines, want.modelines);
        // …and they must differ from the SPEC default, or the assertions
        // above would pass on a `to_options` that still echoed it.
        let d = Options::default();
        assert_ne!(want.hlsearch, d.hlsearch);
        assert_ne!(want.incsearch, d.incsearch);
        assert_ne!(want.modeline, d.modeline);
        assert_ne!(want.modelines, d.modelines);
    }

    /// `Settings::default()` and `Options::default()` must agree on every
    /// shared field. They used to disagree on `cursorline` (`Settings` said
    /// `false`, `Options` said `true`), so which default a session saw
    /// depended on whether it was built via `Editor::new(.., Options)` or via
    /// `Settings::default()` + `apply_options`.
    #[test]
    fn settings_default_matches_options_default() {
        let from_settings = Settings::default().to_options();
        let spec = Options::default();
        assert_eq!(
            from_settings, spec,
            "Settings::default() and Options::default() must not diverge"
        );
    }

    /// The cursor-highlight pair is a deliberate hjkl divergence from vim:
    /// `cursorline` on, `cursorcolumn` off. What this test really guards is
    /// that the two sides agree — they disagreed once and the `Options` side
    /// silently won in a fresh session, so a fresh buffer showed a setting
    /// `:set cursorline?` denied.
    #[test]
    fn cursor_highlight_defaults_agree_on_both_sides() {
        assert!(Settings::default().cursorline);
        assert!(Options::default().cursorline);
        assert!(!Settings::default().cursorcolumn);
        assert!(!Options::default().cursorcolumn);
    }

    /// `settings_from_options` (the `Editor::new` path) must agree with
    /// `apply_options` (the overlay path) for every field they share — the
    /// third hand-written conversion of the same shape.
    #[test]
    fn settings_from_options_agrees_with_apply_options() {
        let opts = all_non_default_options();
        let ctor = settings_from_options(&opts);
        let mut overlay = Settings::default();
        overlay.apply_options(&opts);
        assert_eq!(ctor.to_options(), overlay.to_options());
    }

    /// The `WrapMode` ↔ `hjkl_buffer::Wrap` helpers are mutual inverses.
    #[test]
    fn wrap_helpers_round_trip() {
        for m in [WrapMode::None, WrapMode::Char, WrapMode::Word] {
            assert_eq!(wrap_to_mode(wrap_from_mode(m)), m);
        }
        for w in [
            hjkl_buffer::Wrap::None,
            hjkl_buffer::Wrap::Char,
            hjkl_buffer::Wrap::Word,
        ] {
            assert_eq!(wrap_from_mode(wrap_to_mode(w)), w);
        }
    }

    /// Regression for the nvim-API seam (`nvim_api/buffer.rs` `set_lines`): a
    /// read-modify-apply cycle that touches ONE option must leave every other
    /// live option alone. Reproduced against the engine directly — the
    /// nvim-API path has no in-process harness.
    #[test]
    fn read_modify_apply_preserves_unrelated_options() {
        let mut ed = Editor::new(View::new(), DefaultHost::new(), Options::default());
        // A session that has diverged from the defaults (`:set` writes
        // `Settings` directly, so mirror that).
        ed.settings_mut().cursorline = true;
        ed.settings_mut().number = false;
        ed.settings_mut().filetype = "rust".to_string();
        ed.settings_mut().foldenable = false;
        ed.settings_mut().signcolumn = SignColumnMode::No;
        ed.settings_mut().diagnostics_inline = DiagInlineMode::Off;

        // The seam: read, change one field, write back.
        let mut opts = ed.current_options();
        opts.tabstop = 2;
        ed.apply_options(&opts);

        assert_eq!(ed.settings().tabstop, 2, "the edited field must land");
        assert!(ed.settings().cursorline, "cursorline must survive");
        assert!(!ed.settings().number, "number must survive");
        assert_eq!(ed.settings().filetype, "rust", "filetype must survive");
        assert!(!ed.settings().foldenable, "foldenable must survive");
        assert_eq!(ed.settings().signcolumn, SignColumnMode::No);
        // `Settings`-only field: not in `Options` at all, so untouched.
        assert_eq!(ed.settings().diagnostics_inline, DiagInlineMode::Off);
    }
}
