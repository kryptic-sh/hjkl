//! Engine editor options surfaced via `:set`.

use super::EngineError;

/// Editor settings surfaced via `:set`. Per SPEC. Consumed once trait
/// extraction lands; today's legacy `Settings` (in [`crate::editor`])
/// continues to drive runtime behaviour.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    /// Display width of `\t` for column math + render. Default 8.
    pub tabstop: u32,
    /// Spaces per shift step (`>>`, `<<`, `Ctrl-T`, `Ctrl-D`).
    pub shiftwidth: u32,
    /// Insert spaces (`true`) or literal `\t` (`false`) for the Tab key.
    pub expandtab: bool,
    /// Soft tab stop in spaces. When `> 0`, the Tab key (with `expandtab`)
    /// inserts spaces to the next softtabstop boundary, and Backspace at
    /// the end of a softtabstop-aligned space run deletes the whole run.
    /// `0` disables softtabstop semantics. Matches vim's `:set softtabstop`.
    pub softtabstop: u32,
    /// Characters considered part of a "word" for `w`/`b`/`*`/`#`.
    /// Default `"@,48-57,_,192-255"` (ASCII letters, digits, `_`, plus
    /// extended Latin); host may override per language.
    pub iskeyword: String,
    /// Default `false`: search is case-sensitive.
    pub ignorecase: bool,
    /// When `true` and `ignorecase` is `true`, an uppercase letter in the
    /// pattern flips back to case-sensitive for that search.
    pub smartcase: bool,
    /// Highlight all matches of the last search.
    pub hlsearch: bool,
    /// Incrementally highlight matches while typing the search pattern.
    pub incsearch: bool,
    /// Wrap searches around the buffer ends.
    pub wrapscan: bool,
    /// Copy previous line's leading whitespace on Enter in insert mode.
    pub autoindent: bool,
    /// When `true`, bump indent by one `shiftwidth` after a line ending in
    /// `{` / `(` / `[`, and strip one indent unit when the user types the
    /// matching `}` / `)` / `]` on an otherwise-whitespace-only line.
    /// Supersedes autoindent's plain copy when on.  Future: a
    /// tree-sitter `indents.scm` provider will replace the heuristic; see
    /// `compute_enter_indent` in `vim.rs` for the plug-in point.
    pub smartindent: bool,
    /// Multi-key sequence timeout (e.g., `<C-w>v`). Vim's `timeoutlen`.
    pub timeout_len: core::time::Duration,
    /// Maximum undo-tree depth. Older entries pruned.
    pub undo_levels: u32,
    /// Break the current undo group on cursor motion in insert mode.
    /// Matches vim default; turn off to merge multi-segment edits.
    pub undo_break_on_motion: bool,
    /// Reject every edit. `:set ro` sets this; `:w!` clears it.
    pub readonly: bool,
    /// When `false`, block ALL buffer modifications including entering insert/replace
    /// mode. Used for special buffers (explorer). Matches vim's `:set nomodifiable` /
    /// `:set noma`. Default `true`.
    pub modifiable: bool,
    /// Soft-wrap behavior for lines that exceed the viewport width.
    /// Maps directly to `:set wrap` / `:set linebreak` / `:set nowrap`.
    pub wrap: WrapMode,
    /// Wrap column for `gq{motion}` text reflow. Vim's default is 79.
    pub textwidth: u32,
    /// Show absolute line numbers in the gutter. Matches `:set number`.
    /// Default `true`.
    pub number: bool,
    /// Show relative line offsets in the gutter. Combined with `number`,
    /// enables hybrid mode. Matches `:set relativenumber`. Default `false`.
    pub relativenumber: bool,
    /// Minimum gutter width in cells for the line-number column.
    /// Width grows past this to fit the largest displayed number.
    /// Matches vim's `:set numberwidth` / `:set nuw`. Default `4`. Range 1..=20.
    pub numberwidth: usize,
    /// Highlight the row where the cursor sits. Matches vim's `:set cursorline`.
    ///
    /// Default `true` — a deliberate hjkl divergence from vim, which defaults
    /// to `nocursorline`. Use `:set nocul` to turn it off. Must stay in
    /// lockstep with [`crate::editor::Settings::default`], which
    /// `settings_default_matches_options_default` pins — the two disagreed
    /// once and the `Options` side silently won in a fresh session.
    pub cursorline: bool,
    /// Highlight the column where the cursor sits. Matches vim's `:set cursorcolumn`.
    /// Default `false` — vim parity (`nocursorcolumn`), and the same value
    /// [`crate::editor::Settings::default`] carries. Kept in lockstep by the
    /// same test as [`Self::cursorline`].
    pub cursorcolumn: bool,
    /// Whether to reserve a 1-cell sign column for diagnostics and git signs.
    /// Matches vim's `:set signcolumn`. Default [`SignColumnMode::Auto`].
    pub signcolumn: SignColumnMode,
    /// Number of cells reserved for a fold-marker gutter (0 = none, max 12).
    /// Matches vim's `:set foldcolumn`. Default `0`.
    pub foldcolumn: u32,
    /// How folds are automatically generated. Matches vim's `:set foldmethod`.
    /// Default [`FoldMethod::Expr`] (tree-sitter) — diverges from vim's
    /// `manual` default; functions/if/match/blocks fold when `folds.scm` ships.
    /// Alias `fdm`.
    pub foldmethod: FoldMethod,
    /// Enable auto-folds. When `false`, no folds are generated regardless
    /// of `foldmethod`. Matches vim's `:set foldenable`. Alias `fen`.
    /// Default `true`.
    pub foldenable: bool,
    /// Level at which folds start open. `99` (default) means all folds open;
    /// `0` means all closed. Matches vim's `:set foldlevelstart`. Alias `fls`.
    pub foldlevelstart: u32,
    /// Open/close markers for [`FoldMethod::Marker`], as a comma-separated
    /// pair `open,close`. Matches vim's `:set foldmarker` / `fmr`.
    /// Default `"{{{,}}}"`. An invalid value (no comma, or an empty side)
    /// falls back to the default at fold-extraction time.
    pub foldmarker: String,
    /// Comma-separated 1-based column indices for vertical rulers.
    /// Empty string = no rulers. Matches vim's `:set colorcolumn`. Default `""`.
    pub colorcolumn: String,
    /// Format-options flags (subset of vim's `formatoptions` / `fo`).
    /// `r` — auto-continue line comments on `<Enter>` in insert mode.
    /// `o` — auto-continue line comments on `o` / `O` in normal mode.
    /// `t` — wrap typed text at `textwidth`.
    /// `c` — wrap typed comment text at `textwidth`, repeating the leader.
    /// Default `"tro"`.
    pub formatoptions: String,
    /// Comment leaders, in vim's `comments` / `com` format
    /// (`{flags}:{string},…`), for auto-wrapping comments. Default nvim's.
    pub comments: String,
    /// Active filetype for the current buffer (e.g. `"rust"`, `"python"`).
    /// Matches vim's `:set filetype` / `:set ft`. Default `""` (plain text).
    pub filetype: String,
    /// Minimum number of context rows kept visible above and below the cursor
    /// when scrolling. `999` (or any value ≥ half the viewport height) keeps
    /// the cursor centred. `0` disables the margin. Matches vim's
    /// `:set scrolloff` / `:set so`. Default `5`.
    pub scrolloff: usize,
    /// Minimum number of context columns kept visible left and right of the
    /// cursor when scrolling horizontally (no-wrap mode only). `0` disables.
    /// Matches vim's `:set sidescrolloff` / `:set siso`. Default `0`.
    pub sidescrolloff: usize,
    /// Enable vim modeline parsing on file open. When `true`, hjkl scans
    /// the first/last `modelines` lines for `vim:` / `ex:` / `vi:` markers
    /// and applies per-buffer option overrides. Matches vim's `:set modeline`.
    /// Default `true`.
    pub modeline: bool,
    /// Number of lines from each end to scan for vim modelines.
    /// Matches vim's `:set modelines`. Default `5`.
    pub modelines: u32,
    /// Auto-reload a clean (non-dirty) buffer when its file changes on disk
    /// (detected by `:checktime` / focus-regain). When `false`, an external
    /// change is reported as a warning and the buffer is left untouched.
    /// Matches vim's `:set autoread`. Default `true`.
    pub autoreload: bool,
    /// Enable vim-sneak style two-char digraph jump on `s` / `S` in normal
    /// mode. When `true` (default), `s`/`S` operate as sneak jumps rather
    /// than vim's built-in substitute-char / substitute-line.
    /// `:set nomotion_sneak` reverts to standard vim behavior.
    /// Default `true` — **BREAKING** for users relying on `s` = substitute-char.
    pub motion_sneak: bool,
    /// Render invisible characters (tabs, trailing spaces, EOL markers).
    /// Matches vim's `:set list` / `:set nolist`. Default `false`.
    pub list: bool,
    /// Characters used to represent invisibles when `list` is on.
    /// Matches vim's `:set listchars` / `:set lcs`.
    /// Default matches vim: `tab:^I,eol:$`.
    pub listchars: ListChars,
    /// Render thin vertical indent guides at every `shiftwidth`-aligned
    /// column in the viewport. hjkl-specific option. Default `true`.
    /// `:set noindent_guides` / `:set noig` disables.
    pub indent_guides: bool,
    /// Character painted as the indent guide. Default `'│'`.
    /// `:set indent_guide_char=<char>` / `:set igc=<char>` to customize.
    pub indent_guide_char: char,
    /// Enable inline color-literal preview (hex, rgb, hsl, named CSS colors).
    /// hjkl-specific. Default `true`.
    /// `:set nocolorizer` disables globally regardless of filetype.
    pub colorizer: bool,
    /// Allowlist of filetypes for which the colorizer runs.
    /// Comma-separated in `:set colorizer_filetypes=css,scss,toml`.
    /// Default: `["css","scss","sass","less","html","vue","svelte","tailwindcss","toml","lua","vim"]`.
    pub colorizer_filetypes: Vec<String>,
    /// Run the registered hjkl-mangler formatter for the buffer's path before
    /// each `:w` save. On formatter error the save is aborted. When no formatter
    /// is registered for the file extension, or the tool is not installed, the
    /// save proceeds without formatting (warn-and-fall-through for missing tool).
    /// hjkl-specific. Alias `fos`. Default `true`.
    pub format_on_save: bool,
    /// Strip trailing `[ \t]` from every line in the buffer before each `:w`
    /// save. Applied in-place so post-save `:e` reflects the trimmed content.
    /// hjkl-specific. Alias `tts`. Default `false`.
    pub trim_trailing_whitespace: bool,
    /// Enable helix-style rainbow bracket coloring via tree-sitter.
    /// hjkl-specific. Alias `rb`. Default `true`.
    pub rainbow_brackets: bool,
    /// Milliseconds of inactivity after which the swap file is written.
    /// Matches Vim's `:set updatetime` / `:set ut`. Default `4000`.
    /// hjkl-specific swap-file write cadence; does NOT affect CursorHold.
    pub updatetime: u32,
    /// Highlight matching bracket pair under the cursor (vim matchparen).
    /// When `true` (default), both the bracket under the cursor and its
    /// matching partner are highlighted with the `match_paren` theme style.
    /// C-style brackets only: `()[]{}` and `<>`. Alias `mps`.
    /// `:set nomatchparen` disables. hjkl-specific.
    pub matchparen: bool,
    /// Vim `'fixendofline'` / `'fixeol'`. When `true` (the vim default), a
    /// buffer whose last line has no terminating newline gets one added on
    /// write. When `false`, the file's original end-of-line state
    /// (`'endofline'`) is preserved byte-for-byte.
    ///
    /// This is a plain user option — unlike `'endofline'` it is NEVER
    /// derived from the file. `'endofline'` is buffer-local state owned by
    /// the host (it is set from the bytes actually read), so it has no
    /// `Options` field; see `hjkl`'s `save::EolState`.
    pub fixendofline: bool,
}

/// Invisibles rendering configuration for `:set list` / `:set listchars`.
///
/// Re-exported from [`hjkl_buffer::ListChars`] so callers programming to
/// the engine surface don't need to import `hjkl-buffer` directly.
pub use hjkl_buffer::ListChars;

/// Fold method. Controls how folds are automatically generated.
/// Matches vim's `:set foldmethod`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]

pub enum FoldMethod {
    /// No automatic folds; only manual `zf` folds. Matches vim's `manual`.
    Manual,
    /// Automatically generate folds from the tree-sitter parse tree using
    /// per-grammar `folds.scm` queries. Matches vim's `expr`/`syntax`.
    /// **Default** — hjkl diverges from vim's `manual` default; functions /
    /// if / match / blocks fold automatically when a `folds.scm` ships.
    #[default]
    Expr,
    /// Marker folds via `{{{` / `}}}` comment delimiters. Matches vim's
    /// `marker`. Parsed but not yet active (P4). Accepted without error.
    Marker,
}

/// Sign-column display mode. Controls whether a 1-cell gutter is reserved
/// for diagnostic and git signs. Matches vim's `:set signcolumn`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]

pub enum SignColumnMode {
    /// Never reserve a sign column.
    No,
    /// Always reserve a sign column.
    Yes,
    /// Reserve only when at least one sign is visible (default).
    #[default]
    Auto,
}

/// Inline diagnostic ghost-text mode. Controls where the end-of-line `// …`
/// diagnostic message is shown (Error-Lens style). Matches
/// `:set diagnostics_inline=off|current|all`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]

pub enum DiagInlineMode {
    /// Never show inline diagnostic ghost text.
    Off,
    /// Show only on the cursor's current line.
    Current,
    /// Show on every line that has a diagnostic (default).
    #[default]
    All,
}

/// Soft-wrap mode for the renderer + scroll math + `gj` / `gk`.
/// Engine-native equivalent of [`hjkl_buffer::Wrap`]; the engine
/// converts at the boundary to the buffer's runtime wrap setting.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]

pub enum WrapMode {
    /// Long lines extend past the right edge; `top_col` clips the
    /// left side. Matches vim's `:set nowrap`.
    #[default]
    None,
    /// Break at the cell boundary regardless of word edges. Matches
    /// `:set wrap`.
    Char,
    /// Break at the last whitespace inside the visible width when
    /// possible; falls back to a char break for runs longer than the
    /// width. Matches `:set linebreak`.
    Word,
}

/// Typed value for [`Options::set_by_name`] / [`Options::get_by_name`].
///
/// `:set tabstop=4` parses as `OptionValue::Int(4)`;
/// `:set noexpandtab` parses as `OptionValue::Bool(false)`;
/// `:set iskeyword=...` as `OptionValue::String(...)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OptionValue {
    Bool(bool),
    Int(i64),
    String(String),
}

impl Default for Options {
    fn default() -> Self {
        Self {
            tabstop: 4,
            shiftwidth: 4,
            expandtab: true,
            softtabstop: 4,
            iskeyword: "@,48-57,_,192-255".to_string(),
            ignorecase: true,
            smartcase: true,
            hlsearch: true,
            incsearch: true,
            wrapscan: true,
            autoindent: true,
            smartindent: true,
            timeout_len: core::time::Duration::from_millis(1000),
            undo_levels: 1000,
            undo_break_on_motion: true,
            readonly: false,
            modifiable: true,
            wrap: WrapMode::None,
            textwidth: 79,
            number: true,
            relativenumber: false,
            numberwidth: 4,
            cursorline: true,
            cursorcolumn: false,
            signcolumn: SignColumnMode::Auto,
            foldcolumn: 0,
            foldmethod: FoldMethod::Expr,
            foldenable: true,
            foldlevelstart: 99,
            foldmarker: "{{{,}}}".to_string(),
            colorcolumn: String::new(),
            formatoptions: "tro".to_string(),
            comments: "s1:/*,mb:*,ex:*/,://,b:#,:%,:XCOMM,n:>,fb:-".to_string(),
            filetype: String::new(),
            scrolloff: 5,
            sidescrolloff: 0,
            modeline: true,
            modelines: 5,
            autoreload: true,
            motion_sneak: true,
            list: false,
            listchars: ListChars::default(),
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
        }
    }
}

impl Options {
    /// Set an option by name. Vim-flavored option naming. Returns
    /// [`EngineError::Ex`] for unknown names or type-mismatched values.
    ///
    /// Booleans accept `OptionValue::Bool(_)` directly or
    /// `OptionValue::Int(0)`/`Int(non_zero)`. Integers accept only
    /// `Int(_)`. Strings accept only `String(_)`.
    pub fn set_by_name(&mut self, name: &str, val: OptionValue) -> Result<(), EngineError> {
        let mut val = val;
        for apply in [
            Self::set_editing_option,
            Self::set_search_option,
            Self::set_buffer_option,
            Self::set_display_option,
            Self::set_fold_option,
            Self::set_highlight_option,
        ] {
            match apply(self, name, val) {
                OptionMatch::Done(res) => return res,
                OptionMatch::Unknown(next_val) => val = next_val,
            }
        }
        Err(EngineError::Ex(format!("unknown option `{name}`")))
    }

    /// Read an option by name. `None` for unknown names.
    pub fn get_by_name(&self, name: &str) -> Option<OptionValue> {
        Some(match name {
            "tabstop" | "ts" => OptionValue::Int(self.tabstop as i64),
            "shiftwidth" | "sw" => OptionValue::Int(self.shiftwidth as i64),
            "softtabstop" | "sts" => OptionValue::Int(self.softtabstop as i64),
            "textwidth" | "tw" => OptionValue::Int(self.textwidth as i64),
            "expandtab" | "et" => OptionValue::Bool(self.expandtab),
            "iskeyword" | "isk" => OptionValue::String(self.iskeyword.clone()),
            "ignorecase" | "ic" => OptionValue::Bool(self.ignorecase),
            "smartcase" | "scs" => OptionValue::Bool(self.smartcase),
            "hlsearch" | "hls" => OptionValue::Bool(self.hlsearch),
            "incsearch" | "is" => OptionValue::Bool(self.incsearch),
            "wrapscan" | "ws" => OptionValue::Bool(self.wrapscan),
            "autoindent" | "ai" => OptionValue::Bool(self.autoindent),
            "smartindent" | "si" => OptionValue::Bool(self.smartindent),
            "timeoutlen" | "tm" => OptionValue::Int(self.timeout_len.as_millis() as i64),
            "undolevels" | "ul" => OptionValue::Int(self.undo_levels as i64),
            "undobreak" => OptionValue::Bool(self.undo_break_on_motion),
            "readonly" | "ro" => OptionValue::Bool(self.readonly),
            "modifiable" | "ma" => OptionValue::Bool(self.modifiable),
            "wrap" => OptionValue::Bool(!matches!(self.wrap, WrapMode::None)),
            "linebreak" | "lbr" => OptionValue::Bool(matches!(self.wrap, WrapMode::Word)),
            "number" | "nu" => OptionValue::Bool(self.number),
            "relativenumber" | "rnu" => OptionValue::Bool(self.relativenumber),
            "numberwidth" | "nuw" => OptionValue::Int(self.numberwidth as i64),
            "cursorline" | "cul" => OptionValue::Bool(self.cursorline),
            "cursorcolumn" | "cuc" => OptionValue::Bool(self.cursorcolumn),
            "signcolumn" | "scl" => OptionValue::String(
                match self.signcolumn {
                    SignColumnMode::Yes => "yes",
                    SignColumnMode::No => "no",
                    SignColumnMode::Auto => "auto",
                }
                .to_string(),
            ),
            "foldcolumn" | "fdc" => OptionValue::Int(self.foldcolumn as i64),
            "foldmethod" | "fdm" => OptionValue::String(
                match self.foldmethod {
                    FoldMethod::Manual => "manual",
                    FoldMethod::Expr => "expr",
                    FoldMethod::Marker => "marker",
                }
                .to_string(),
            ),
            "foldenable" | "fen" => OptionValue::Bool(self.foldenable),
            "foldlevelstart" | "fls" => OptionValue::Int(self.foldlevelstart as i64),
            "colorcolumn" | "cc" => OptionValue::String(self.colorcolumn.clone()),
            "formatoptions" | "fo" => OptionValue::String(self.formatoptions.clone()),
            "comments" | "com" => OptionValue::String(self.comments.clone()),
            "filetype" | "ft" => OptionValue::String(self.filetype.clone()),
            "scrolloff" | "so" => OptionValue::Int(self.scrolloff as i64),
            "sidescrolloff" | "siso" => OptionValue::Int(self.sidescrolloff as i64),
            "modeline" | "ml" => OptionValue::Bool(self.modeline),
            "autoreload" | "ar" => OptionValue::Bool(self.autoreload),
            "modelines" | "mls" => OptionValue::Int(self.modelines as i64),
            "motion_sneak" | "snk" => OptionValue::Bool(self.motion_sneak),
            "list" => OptionValue::Bool(self.list),
            "listchars" | "lcs" => OptionValue::String(self.listchars.to_canonical_string()),
            "indent_guides" | "ig" => OptionValue::Bool(self.indent_guides),
            "indent_guide_char" | "igc" => OptionValue::String(self.indent_guide_char.to_string()),
            "colorizer" | "clz" => OptionValue::Bool(self.colorizer),
            "colorizer_filetypes" | "clzft" => {
                OptionValue::String(self.colorizer_filetypes.join(","))
            }
            "format_on_save" | "fos" => OptionValue::Bool(self.format_on_save),
            "trim_trailing_whitespace" | "tts" => OptionValue::Bool(self.trim_trailing_whitespace),
            "rainbow_brackets" | "rb" => OptionValue::Bool(self.rainbow_brackets),
            "updatetime" | "ut" => OptionValue::Int(self.updatetime as i64),
            "matchparen" | "mps" => OptionValue::Bool(self.matchparen),
            "fixendofline" | "fixeol" => OptionValue::Bool(self.fixendofline),
            _ => return None,
        })
    }
}

enum OptionMatch {
    Done(Result<(), EngineError>),
    Unknown(OptionValue),
}

impl Options {
    fn set_editing_option(&mut self, name: &str, val: OptionValue) -> OptionMatch {
        let res = match name {
            "tabstop" | "ts" => parse_option_u32(name, &val).map(|v| self.tabstop = v),
            "shiftwidth" | "sw" => parse_option_u32(name, &val).map(|v| self.shiftwidth = v),
            "softtabstop" | "sts" => parse_option_u32(name, &val).map(|v| self.softtabstop = v),
            "textwidth" | "tw" => parse_option_u32(name, &val).map(|v| self.textwidth = v),
            "expandtab" | "et" => parse_option_bool(name, &val).map(|v| self.expandtab = v),
            "autoindent" | "ai" => parse_option_bool(name, &val).map(|v| self.autoindent = v),
            "smartindent" | "si" => parse_option_bool(name, &val).map(|v| self.smartindent = v),
            "iskeyword" | "isk" => parse_option_string(name, val).map(|v| self.iskeyword = v),
            "formatoptions" | "fo" => {
                parse_option_string(name, val).map(|v| self.formatoptions = v)
            }
            "comments" | "com" => parse_option_string(name, val).map(|v| self.comments = v),
            "filetype" | "ft" => parse_option_string(name, val).map(|v| self.filetype = v),
            _ => return OptionMatch::Unknown(val),
        };
        OptionMatch::Done(res)
    }

    fn set_search_option(&mut self, name: &str, val: OptionValue) -> OptionMatch {
        let res = match name {
            "ignorecase" | "ic" => parse_option_bool(name, &val).map(|v| self.ignorecase = v),
            "smartcase" | "scs" => parse_option_bool(name, &val).map(|v| self.smartcase = v),
            "hlsearch" | "hls" => parse_option_bool(name, &val).map(|v| self.hlsearch = v),
            "incsearch" | "is" => parse_option_bool(name, &val).map(|v| self.incsearch = v),
            "wrapscan" | "ws" => parse_option_bool(name, &val).map(|v| self.wrapscan = v),
            "motion_sneak" | "snk" => parse_option_bool(name, &val).map(|v| self.motion_sneak = v),
            _ => return OptionMatch::Unknown(val),
        };
        OptionMatch::Done(res)
    }

    fn set_buffer_option(&mut self, name: &str, val: OptionValue) -> OptionMatch {
        let res = match name {
            "timeoutlen" | "tm" => parse_option_timeout_len(name, &val).map(|v| {
                self.timeout_len = v;
            }),
            "undolevels" | "ul" => parse_option_u32(name, &val).map(|v| self.undo_levels = v),
            "undobreak" => parse_option_bool(name, &val).map(|v| self.undo_break_on_motion = v),
            "readonly" | "ro" => parse_option_bool(name, &val).map(|v| self.readonly = v),
            "modifiable" | "ma" => parse_option_bool(name, &val).map(|v| self.modifiable = v),
            "modeline" | "ml" => parse_option_bool(name, &val).map(|v| self.modeline = v),
            "modelines" | "mls" => parse_option_u32(name, &val).map(|v| self.modelines = v),
            "autoreload" | "ar" => parse_option_bool(name, &val).map(|v| self.autoreload = v),
            "updatetime" | "ut" => parse_option_u32(name, &val).map(|v| self.updatetime = v),
            "format_on_save" | "fos" => {
                parse_option_bool(name, &val).map(|v| self.format_on_save = v)
            }
            "trim_trailing_whitespace" | "tts" => {
                parse_option_bool(name, &val).map(|v| self.trim_trailing_whitespace = v)
            }
            "fixendofline" | "fixeol" => {
                parse_option_bool(name, &val).map(|v| self.fixendofline = v)
            }
            _ => return OptionMatch::Unknown(val),
        };
        OptionMatch::Done(res)
    }

    fn set_display_option(&mut self, name: &str, val: OptionValue) -> OptionMatch {
        let res = match name {
            "wrap" => parse_option_bool(name, &val).map(|on| {
                self.wrap = match (on, self.wrap) {
                    (false, WrapMode::None | WrapMode::Char | WrapMode::Word) => WrapMode::None,
                    (true, WrapMode::Word) => WrapMode::Word,
                    (true, WrapMode::None | WrapMode::Char) => WrapMode::Char,
                };
            }),
            "linebreak" | "lbr" => parse_option_bool(name, &val).map(|on| {
                self.wrap = match (on, self.wrap) {
                    (true, WrapMode::None | WrapMode::Char | WrapMode::Word) => WrapMode::Word,
                    (false, WrapMode::Word) => WrapMode::Char,
                    (false, other @ (WrapMode::None | WrapMode::Char)) => other,
                };
            }),
            "number" | "nu" => parse_option_bool(name, &val).map(|v| self.number = v),
            "relativenumber" | "rnu" => {
                parse_option_bool(name, &val).map(|v| self.relativenumber = v)
            }
            "numberwidth" | "nuw" => {
                parse_option_numberwidth(name, &val).map(|v| self.numberwidth = v)
            }
            "cursorline" | "cul" => parse_option_bool(name, &val).map(|v| self.cursorline = v),
            "cursorcolumn" | "cuc" => parse_option_bool(name, &val).map(|v| self.cursorcolumn = v),
            "signcolumn" | "scl" => {
                parse_option_signcolumn(name, &val).map(|v| self.signcolumn = v)
            }
            "colorcolumn" | "cc" => parse_option_string(name, val).map(|v| self.colorcolumn = v),
            "scrolloff" | "so" => {
                parse_option_non_negative_usize(name, &val).map(|v| self.scrolloff = v)
            }
            "sidescrolloff" | "siso" => {
                parse_option_non_negative_usize(name, &val).map(|v| self.sidescrolloff = v)
            }
            "list" => parse_option_bool(name, &val).map(|v| self.list = v),
            "listchars" | "lcs" => parse_option_listchars(name, &val).map(|v| self.listchars = v),
            _ => return OptionMatch::Unknown(val),
        };
        OptionMatch::Done(res)
    }

    fn set_fold_option(&mut self, name: &str, val: OptionValue) -> OptionMatch {
        let res = match name {
            "foldcolumn" | "fdc" => {
                parse_option_foldcolumn(name, &val).map(|v| self.foldcolumn = v)
            }
            "foldmethod" | "fdm" => {
                parse_option_foldmethod(name, &val).map(|v| self.foldmethod = v)
            }
            "foldenable" | "fen" => parse_option_bool(name, &val).map(|v| self.foldenable = v),
            "foldlevelstart" | "fls" => {
                parse_option_u32(name, &val).map(|v| self.foldlevelstart = v)
            }
            _ => return OptionMatch::Unknown(val),
        };
        OptionMatch::Done(res)
    }

    fn set_highlight_option(&mut self, name: &str, val: OptionValue) -> OptionMatch {
        let res = match name {
            "indent_guides" | "ig" => parse_option_bool(name, &val).map(|v| self.indent_guides = v),
            "indent_guide_char" | "igc" => {
                parse_option_single_char(name, &val).map(|v| self.indent_guide_char = v)
            }
            "colorizer" | "clz" => parse_option_bool(name, &val).map(|v| self.colorizer = v),
            "colorizer_filetypes" | "clzft" => {
                parse_option_colorizer_filetypes(name, &val).map(|v| self.colorizer_filetypes = v)
            }
            "rainbow_brackets" | "rb" => {
                parse_option_bool(name, &val).map(|v| self.rainbow_brackets = v)
            }
            "matchparen" | "mps" => parse_option_bool(name, &val).map(|v| self.matchparen = v),
            _ => return OptionMatch::Unknown(val),
        };
        OptionMatch::Done(res)
    }
}

fn parse_option_bool(name: &str, val: &OptionValue) -> Result<bool, EngineError> {
    match val {
        OptionValue::Bool(b) => Ok(*b),
        OptionValue::Int(n) => Ok(*n != 0),
        other @ OptionValue::String(_) => Err(EngineError::Ex(format!(
            "option `{name}` expects bool, got {other:?}"
        ))),
    }
}

fn parse_option_u32(name: &str, val: &OptionValue) -> Result<u32, EngineError> {
    match val {
        OptionValue::Int(n) if *n >= 0 && *n <= u32::MAX as i64 => Ok(*n as u32),
        OptionValue::Int(n) => Err(EngineError::Ex(format!(
            "option `{name}` out of u32 range: {n}"
        ))),
        other @ (OptionValue::Bool(_) | OptionValue::String(_)) => Err(EngineError::Ex(format!(
            "option `{name}` expects int, got {other:?}"
        ))),
    }
}

fn parse_option_str<'a>(name: &str, val: &'a OptionValue) -> Result<&'a str, EngineError> {
    match val {
        OptionValue::String(s) => Ok(s.as_str()),
        other @ (OptionValue::Bool(_) | OptionValue::Int(_)) => Err(EngineError::Ex(format!(
            "option `{name}` expects string, got {other:?}"
        ))),
    }
}

fn parse_option_string(name: &str, val: OptionValue) -> Result<String, EngineError> {
    match val {
        OptionValue::String(s) => Ok(s),
        other @ (OptionValue::Bool(_) | OptionValue::Int(_)) => Err(EngineError::Ex(format!(
            "option `{name}` expects string, got {other:?}"
        ))),
    }
}

fn parse_option_timeout_len(
    name: &str,
    val: &OptionValue,
) -> Result<core::time::Duration, EngineError> {
    match val {
        OptionValue::Int(n) if *n >= 0 => Ok(core::time::Duration::from_millis(*n as u64)),
        other @ (OptionValue::Int(_) | OptionValue::Bool(_) | OptionValue::String(_)) => {
            Err(EngineError::Ex(format!(
                "option `{name}` expects non-negative int (millis), got {other:?}"
            )))
        }
    }
}

fn parse_option_numberwidth(name: &str, val: &OptionValue) -> Result<usize, EngineError> {
    match val {
        OptionValue::Int(n) if (1..=20).contains(n) => Ok(*n as usize),
        OptionValue::Int(n) => Err(EngineError::Ex(format!(
            "option `{name}` must be in range 1..=20, got {n}"
        ))),
        other @ (OptionValue::Bool(_) | OptionValue::String(_)) => Err(EngineError::Ex(format!(
            "option `{name}` expects int, got {other:?}"
        ))),
    }
}

fn parse_option_non_negative_usize(name: &str, val: &OptionValue) -> Result<usize, EngineError> {
    match val {
        OptionValue::Int(n) if *n >= 0 => Ok(*n as usize),
        OptionValue::Int(n) => Err(EngineError::Ex(format!(
            "option `{name}` must be >= 0, got {n}"
        ))),
        other @ (OptionValue::Bool(_) | OptionValue::String(_)) => Err(EngineError::Ex(format!(
            "option `{name}` expects int, got {other:?}"
        ))),
    }
}

fn parse_option_signcolumn(name: &str, val: &OptionValue) -> Result<SignColumnMode, EngineError> {
    match val {
        OptionValue::String(s) => match s.as_str() {
            "yes" => Ok(SignColumnMode::Yes),
            "no" => Ok(SignColumnMode::No),
            "auto" => Ok(SignColumnMode::Auto),
            other => Err(EngineError::Ex(format!(
                "option `{name}` must be `yes`, `no`, or `auto`, got {other:?}"
            ))),
        },
        other @ (OptionValue::Bool(_) | OptionValue::Int(_)) => Err(EngineError::Ex(format!(
            "option `{name}` expects string (yes/no/auto), got {other:?}"
        ))),
    }
}

fn parse_option_foldcolumn(name: &str, val: &OptionValue) -> Result<u32, EngineError> {
    match val {
        OptionValue::Int(n) if (0..=12).contains(n) => Ok(*n as u32),
        OptionValue::Int(n) => Err(EngineError::Ex(format!(
            "option `{name}` must be in range 0..=12, got {n}"
        ))),
        other @ (OptionValue::Bool(_) | OptionValue::String(_)) => Err(EngineError::Ex(format!(
            "option `{name}` expects int (0-12), got {other:?}"
        ))),
    }
}

fn parse_option_foldmethod(name: &str, val: &OptionValue) -> Result<FoldMethod, EngineError> {
    match parse_option_str(name, val)? {
        "manual" => Ok(FoldMethod::Manual),
        "expr" | "syntax" => Ok(FoldMethod::Expr),
        "marker" => Ok(FoldMethod::Marker),
        other => Err(EngineError::Ex(format!(
            "option `{name}` must be `manual`, `expr`, `syntax`, or `marker`, got `{other}`"
        ))),
    }
}

fn parse_option_listchars(name: &str, val: &OptionValue) -> Result<ListChars, EngineError> {
    let s = parse_option_str(name, val)?;
    ListChars::parse(s).map_err(EngineError::Ex)
}

fn parse_option_colorizer_filetypes(
    name: &str,
    val: &OptionValue,
) -> Result<Vec<String>, EngineError> {
    let s = parse_option_str(name, val)?;
    Ok(s.split(',')
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .collect())
}

fn parse_option_single_char(name: &str, val: &OptionValue) -> Result<char, EngineError> {
    let s = match val {
        OptionValue::String(s) => s.as_str(),
        other @ (OptionValue::Bool(_) | OptionValue::Int(_)) => {
            return Err(EngineError::Ex(format!(
                "option `{name}` expects a single-char string, got {other:?}"
            )));
        }
    };
    let mut chars = s.chars();
    let (Some(ch), None) = (chars.next(), chars.next()) else {
        return Err(EngineError::Ex(format!(
            "option `{name}` expects exactly one character, got {s:?}"
        )));
    };
    Ok(ch)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_set_get_roundtrip() {
        let mut o = Options::default();
        o.set_by_name("tabstop", OptionValue::Int(4)).unwrap();
        assert!(matches!(o.get_by_name("ts"), Some(OptionValue::Int(4))));
        o.set_by_name("expandtab", OptionValue::Bool(true)).unwrap();
        assert!(matches!(o.get_by_name("et"), Some(OptionValue::Bool(true))));
        o.set_by_name("iskeyword", OptionValue::String("a-z".into()))
            .unwrap();
        match o.get_by_name("iskeyword") {
            Some(OptionValue::String(s)) => assert_eq!(s, "a-z"),
            other => panic!("expected String, got {other:?}"),
        }
    }

    #[test]
    fn options_unknown_name_errors_on_set() {
        let mut o = Options::default();
        assert!(matches!(
            o.set_by_name("frobnicate", OptionValue::Int(1)),
            Err(EngineError::Ex(_))
        ));
        assert!(o.get_by_name("frobnicate").is_none());
    }

    /// Security regression (CVE-2019-12735 class): vim's `:set makeprg=...`
    /// / `errorformat` can be abused from a modeline to run an arbitrary
    /// shell command on `:make`. `hjkl`'s modeline path
    /// (`hjkl_app::modeline`) only ever applies an option if
    /// `Options::set_by_name` accepts it first — so as long as `makeprg` /
    /// `errorformat` are never recognized names, a modeline can never set
    /// them, full stop. This pins that: if a future change ever adds these
    /// fields to `Options` without deliberately excluding them from the
    /// modeline-settable allowlist, this test catches it.
    #[test]
    fn set_by_name_rejects_makeprg_and_errorformat() {
        let mut o = Options::default();
        assert!(
            matches!(
                o.set_by_name("makeprg", OptionValue::String("rm -rf /".into())),
                Err(EngineError::Ex(_))
            ),
            "`makeprg` must never be a settable option — a modeline must \
             never be able to smuggle an arbitrary shell command into `:make`"
        );
        assert!(o.get_by_name("makeprg").is_none());
        assert!(
            matches!(
                o.set_by_name("errorformat", OptionValue::String("%f:%l:%m".into())),
                Err(EngineError::Ex(_))
            ),
            "`errorformat` rides the same `:make`/`:grep` shell-out surface \
             as `makeprg` and must stay unsettable too"
        );
        assert!(o.get_by_name("errorformat").is_none());
    }

    #[test]
    fn options_type_mismatch_errors() {
        let mut o = Options::default();
        assert!(matches!(
            o.set_by_name("tabstop", OptionValue::String("nope".into())),
            Err(EngineError::Ex(_))
        ));
        assert!(matches!(
            o.set_by_name("iskeyword", OptionValue::Int(7)),
            Err(EngineError::Ex(_))
        ));
    }

    /// Verify that `Options::default()` ships with the recommended vim
    /// settings: `ignorecase=true` and `smartcase=true`.
    #[test]
    fn default_options_ignorecase_and_smartcase_are_true() {
        let o = Options::default();
        assert!(o.ignorecase, "ignorecase must default to true");
        assert!(o.smartcase, "smartcase must default to true");
    }

    #[test]
    fn options_int_to_bool_coercion() {
        // `:set ic=0` reads as boolean false; `:set ic=1` as true.
        // Common vim spelling.
        let mut o = Options::default();
        o.set_by_name("ignorecase", OptionValue::Int(1)).unwrap();
        assert!(matches!(o.get_by_name("ic"), Some(OptionValue::Bool(true))));
        o.set_by_name("ignorecase", OptionValue::Int(0)).unwrap();
        assert!(matches!(
            o.get_by_name("ic"),
            Some(OptionValue::Bool(false))
        ));
    }

    #[test]
    fn options_wrap_linebreak_roundtrip() {
        let mut o = Options::default();
        assert_eq!(o.wrap, WrapMode::None);
        o.set_by_name("wrap", OptionValue::Bool(true)).unwrap();
        assert_eq!(o.wrap, WrapMode::Char);
        o.set_by_name("linebreak", OptionValue::Bool(true)).unwrap();
        assert_eq!(o.wrap, WrapMode::Word);
        assert!(matches!(
            o.get_by_name("wrap"),
            Some(OptionValue::Bool(true))
        ));
        assert!(matches!(
            o.get_by_name("lbr"),
            Some(OptionValue::Bool(true))
        ));
        o.set_by_name("linebreak", OptionValue::Bool(false))
            .unwrap();
        assert_eq!(o.wrap, WrapMode::Char);
        o.set_by_name("wrap", OptionValue::Bool(false)).unwrap();
        assert_eq!(o.wrap, WrapMode::None);
    }

    #[test]
    fn options_default_modern() {
        // 0.2.0: defaults flipped from vim's tabstop=8/expandtab=off to
        // modern editor defaults (4-space soft tabs).
        let o = Options::default();
        assert_eq!(o.tabstop, 4);
        assert_eq!(o.shiftwidth, 4);
        assert_eq!(o.softtabstop, 4);
        assert!(o.expandtab);
        assert!(o.hlsearch);
        assert!(o.wrapscan);
        assert!(o.smartindent);
        assert_eq!(o.timeout_len, core::time::Duration::from_millis(1000));
    }

    // ── New render-level options ─────────────────────────────────────────────

    #[test]
    fn options_cursorline_roundtrip() {
        let mut o = Options::default();
        // hjkl turns this on by default, unlike vim's `nocursorline`.
        assert!(o.cursorline, "cursorline defaults to true in hjkl");
        o.set_by_name("cursorline", OptionValue::Bool(true))
            .unwrap();
        assert!(matches!(
            o.get_by_name("cul"),
            Some(OptionValue::Bool(true))
        ));
        o.set_by_name("cul", OptionValue::Bool(false)).unwrap();
        assert!(matches!(
            o.get_by_name("cursorline"),
            Some(OptionValue::Bool(false))
        ));
    }

    #[test]
    fn options_cursorcolumn_roundtrip() {
        let mut o = Options::default();
        assert!(
            !o.cursorcolumn,
            "cursorcolumn defaults to false (vim parity)"
        );
        o.set_by_name("cuc", OptionValue::Bool(true)).unwrap();
        assert!(matches!(
            o.get_by_name("cursorcolumn"),
            Some(OptionValue::Bool(true))
        ));
        o.set_by_name("cuc", OptionValue::Bool(false)).unwrap();
        assert!(matches!(
            o.get_by_name("cursorcolumn"),
            Some(OptionValue::Bool(false))
        ));
        o.set_by_name("cuc", OptionValue::Bool(true)).unwrap();
        assert!(matches!(
            o.get_by_name("cursorcolumn"),
            Some(OptionValue::Bool(true))
        ));
    }

    #[test]
    fn options_signcolumn_roundtrip() {
        let mut o = Options::default();
        assert_eq!(
            o.signcolumn,
            SignColumnMode::Auto,
            "signcolumn defaults to auto"
        );
        o.set_by_name("signcolumn", OptionValue::String("yes".into()))
            .unwrap();
        assert_eq!(o.signcolumn, SignColumnMode::Yes);
        assert_eq!(
            o.get_by_name("scl"),
            Some(OptionValue::String("yes".into()))
        );
        o.set_by_name("scl", OptionValue::String("no".into()))
            .unwrap();
        assert_eq!(o.signcolumn, SignColumnMode::No);
        o.set_by_name("scl", OptionValue::String("auto".into()))
            .unwrap();
        assert_eq!(o.signcolumn, SignColumnMode::Auto);
    }

    #[test]
    fn options_signcolumn_rejects_invalid() {
        let mut o = Options::default();
        assert!(matches!(
            o.set_by_name("signcolumn", OptionValue::String("maybe".into())),
            Err(EngineError::Ex(_))
        ));
        // Type mismatch
        assert!(matches!(
            o.set_by_name("signcolumn", OptionValue::Bool(true)),
            Err(EngineError::Ex(_))
        ));
    }

    #[test]
    fn options_foldcolumn_roundtrip() {
        let mut o = Options::default();
        assert_eq!(o.foldcolumn, 0, "foldcolumn defaults to 0");
        o.set_by_name("fdc", OptionValue::Int(3)).unwrap();
        assert_eq!(o.foldcolumn, 3);
        assert_eq!(o.get_by_name("foldcolumn"), Some(OptionValue::Int(3)));
    }

    #[test]
    fn options_foldcolumn_rejects_out_of_range() {
        let mut o = Options::default();
        assert!(matches!(
            o.set_by_name("foldcolumn", OptionValue::Int(13)),
            Err(EngineError::Ex(_))
        ));
        assert!(matches!(
            o.set_by_name("foldcolumn", OptionValue::Int(-1)),
            Err(EngineError::Ex(_))
        ));
    }

    #[test]
    fn options_colorcolumn_roundtrip() {
        let mut o = Options::default();
        assert_eq!(o.colorcolumn, "", "colorcolumn defaults to empty string");
        o.set_by_name("cc", OptionValue::String("80,120".into()))
            .unwrap();
        assert_eq!(
            o.get_by_name("colorcolumn"),
            Some(OptionValue::String("80,120".into()))
        );
        o.set_by_name("colorcolumn", OptionValue::String(String::new()))
            .unwrap();
        assert_eq!(
            o.get_by_name("cc"),
            Some(OptionValue::String(String::new()))
        );
    }

    #[test]
    fn options_cursorline_alias_cul() {
        let mut o = Options::default();
        // `:set cul` — bare name turns bool on
        o.set_by_name("cul", OptionValue::Bool(true)).unwrap();
        assert!(o.cursorline);
        // `:set nocul` → Bool(false)
        o.set_by_name("cul", OptionValue::Bool(false)).unwrap();
        assert!(!o.cursorline);
    }

    #[test]
    fn sign_column_mode_default_is_auto() {
        assert_eq!(SignColumnMode::default(), SignColumnMode::Auto);
    }

    #[test]
    fn options_scrolloff_default_and_set() {
        let mut o = Options::default();
        assert_eq!(o.scrolloff, 5, "scrolloff defaults to 5");
        o.set_by_name("scrolloff", OptionValue::Int(0)).unwrap();
        assert_eq!(o.scrolloff, 0);
        o.set_by_name("scrolloff", OptionValue::Int(999)).unwrap();
        assert_eq!(o.scrolloff, 999);
        assert_eq!(o.get_by_name("scrolloff"), Some(OptionValue::Int(999)));
    }

    #[test]
    fn options_sidescrolloff_default_and_set() {
        let mut o = Options::default();
        assert_eq!(o.sidescrolloff, 0, "sidescrolloff defaults to 0");
        o.set_by_name("sidescrolloff", OptionValue::Int(5)).unwrap();
        assert_eq!(o.sidescrolloff, 5);
        assert_eq!(o.get_by_name("sidescrolloff"), Some(OptionValue::Int(5)));
    }

    #[test]
    fn options_alias_so_siso() {
        let mut o = Options::default();
        // `so` sets scrolloff
        o.set_by_name("so", OptionValue::Int(3)).unwrap();
        assert_eq!(o.scrolloff, 3);
        assert_eq!(o.get_by_name("so"), Some(OptionValue::Int(3)));
        // `siso` sets sidescrolloff
        o.set_by_name("siso", OptionValue::Int(2)).unwrap();
        assert_eq!(o.sidescrolloff, 2);
        assert_eq!(o.get_by_name("siso"), Some(OptionValue::Int(2)));
    }

    // ---- list / listchars options -----------------------------------------------

    #[test]
    fn options_list_default_false_and_set() {
        let mut o = Options::default();
        assert!(!o.list, "list default is false");
        o.set_by_name("list", OptionValue::Bool(true)).unwrap();
        assert!(o.list);
        assert_eq!(o.get_by_name("list"), Some(OptionValue::Bool(true)));
        o.set_by_name("list", OptionValue::Bool(false)).unwrap();
        assert!(!o.list);
    }

    #[test]
    fn options_listchars_default_matches_vim() {
        let o = Options::default();
        let lc = &o.listchars;
        assert_eq!(lc.tab_lead, '^');
        assert_eq!(lc.tab_fill, Some('I'));
        assert_eq!(lc.eol, Some('$'));
        assert_eq!(lc.space, None);
        assert_eq!(lc.trail, None);
        assert_eq!(lc.nbsp, None);
    }

    #[test]
    fn options_listchars_set_and_get() {
        let mut o = Options::default();
        o.set_by_name("listchars", OptionValue::String("tab:>-,eol:$".to_string()))
            .unwrap();
        assert_eq!(o.listchars.tab_lead, '>');
        assert_eq!(o.listchars.tab_fill, Some('-'));
        assert_eq!(o.listchars.eol, Some('$'));
    }

    #[test]
    fn options_lcs_alias_sets_listchars() {
        let mut o = Options::default();
        o.set_by_name("lcs", OptionValue::String("tab:>-,trail:~".to_string()))
            .unwrap();
        assert_eq!(o.listchars.tab_lead, '>');
        assert_eq!(o.listchars.trail, Some('~'));
    }

    #[test]
    fn options_listchars_get_by_name_returns_string() {
        let o = Options::default();
        match o.get_by_name("listchars") {
            Some(OptionValue::String(s)) => {
                assert!(s.contains("tab:"), "canonical string should contain tab:");
            }
            other => panic!("expected String, got {other:?}"),
        }
    }

    #[test]
    fn options_listchars_invalid_value_returns_err() {
        let mut o = Options::default();
        assert!(
            o.set_by_name("listchars", OptionValue::String("bogus:x".to_string()))
                .is_err()
        );
    }

    // ── indent_guides / indent_guide_char option tests ──────────────────────

    #[test]
    fn indent_guides_default_true() {
        assert!(
            Options::default().indent_guides,
            "indent_guides must default to true"
        );
    }

    #[test]
    fn options_indent_guides_set_and_get() {
        let mut opts = Options::default();
        // Disable via full name.
        opts.set_by_name("indent_guides", OptionValue::Bool(false))
            .unwrap();
        assert!(!opts.indent_guides);
        // Re-enable via alias.
        opts.set_by_name("ig", OptionValue::Bool(true)).unwrap();
        assert!(opts.indent_guides);
        // Read back via both names.
        assert_eq!(opts.get_by_name("ig"), Some(OptionValue::Bool(true)));
        assert_eq!(
            opts.get_by_name("indent_guides"),
            Some(OptionValue::Bool(true))
        );
    }

    #[test]
    fn options_indent_guide_char_set_and_get() {
        let mut opts = Options::default();
        opts.set_by_name("indent_guide_char", OptionValue::String(":".to_string()))
            .unwrap();
        assert_eq!(opts.indent_guide_char, ':');
        // Alias.
        opts.set_by_name("igc", OptionValue::String("┊".to_string()))
            .unwrap();
        assert_eq!(opts.indent_guide_char, '┊');
        // Read back via alias.
        assert_eq!(
            opts.get_by_name("igc"),
            Some(OptionValue::String("┊".to_string()))
        );
        assert_eq!(
            opts.get_by_name("indent_guide_char"),
            Some(OptionValue::String("┊".to_string()))
        );
    }

    #[test]
    fn options_indent_guide_char_rejects_multi_char() {
        let mut opts = Options::default();
        assert!(
            opts.set_by_name("indent_guide_char", OptionValue::String("ab".to_string()))
                .is_err(),
            "multi-char value must be rejected"
        );
    }

    #[test]
    fn options_indent_guide_char_rejects_empty() {
        let mut opts = Options::default();
        assert!(
            opts.set_by_name("indent_guide_char", OptionValue::String(String::new()))
                .is_err(),
            "empty string must be rejected"
        );
    }

    // ── colorizer option tests ───────────────────────────────────────────────

    #[test]
    fn colorizer_default_true() {
        assert!(
            Options::default().colorizer,
            "colorizer must default to true"
        );
    }

    #[test]
    fn colorizer_filetypes_includes_css() {
        let o = Options::default();
        assert!(
            o.colorizer_filetypes.iter().any(|f| f == "css"),
            "default colorizer_filetypes must include 'css'"
        );
    }

    #[test]
    fn options_colorizer_set_and_get() {
        let mut o = Options::default();
        o.set_by_name("colorizer", OptionValue::Bool(false))
            .unwrap();
        assert_eq!(o.get_by_name("colorizer"), Some(OptionValue::Bool(false)));
        o.set_by_name("clz", OptionValue::Bool(true)).unwrap();
        assert_eq!(o.get_by_name("clz"), Some(OptionValue::Bool(true)));
    }

    #[test]
    fn options_colorizer_filetypes_set_and_get() {
        let mut o = Options::default();
        o.set_by_name(
            "colorizer_filetypes",
            OptionValue::String("css,scss,toml".into()),
        )
        .unwrap();
        assert_eq!(o.colorizer_filetypes, vec!["css", "scss", "toml"]);
        assert_eq!(
            o.get_by_name("clzft"),
            Some(OptionValue::String("css,scss,toml".into()))
        );
    }

    // ── format_on_save / trim_trailing_whitespace ─────────────────────────────

    #[test]
    fn format_on_save_default_true() {
        let o = Options::default();
        assert!(o.format_on_save, "format_on_save must default to true");
    }

    #[test]
    fn trim_trailing_whitespace_default_false() {
        let o = Options::default();
        assert!(
            !o.trim_trailing_whitespace,
            "trim_trailing_whitespace must default to false"
        );
    }

    #[test]
    fn options_fos_alias_sets_format_on_save() {
        let mut o = Options::default();
        o.set_by_name("fos", OptionValue::Bool(true)).unwrap();
        assert!(o.format_on_save, "fos alias must set format_on_save");
        assert_eq!(
            o.get_by_name("fos"),
            Some(OptionValue::Bool(true)),
            "get_by_name(fos) must reflect the new value"
        );
        assert_eq!(
            o.get_by_name("format_on_save"),
            Some(OptionValue::Bool(true)),
            "get_by_name(format_on_save) must also reflect the new value"
        );
    }

    #[test]
    fn options_tts_alias_sets_trim_trailing_whitespace() {
        let mut o = Options::default();
        o.set_by_name("tts", OptionValue::Bool(true)).unwrap();
        assert!(
            o.trim_trailing_whitespace,
            "tts alias must set trim_trailing_whitespace"
        );
        assert_eq!(
            o.get_by_name("tts"),
            Some(OptionValue::Bool(true)),
            "get_by_name(tts) must reflect the new value"
        );
        assert_eq!(
            o.get_by_name("trim_trailing_whitespace"),
            Some(OptionValue::Bool(true)),
            "get_by_name(trim_trailing_whitespace) must also reflect the new value"
        );
    }

    // ── rainbow_brackets ──────────────────────────────────────────────────────

    #[test]
    fn rainbow_brackets_default_true() {
        let o = Options::default();
        assert!(o.rainbow_brackets, "rainbow_brackets must default to true");
    }

    #[test]
    fn options_rb_alias_sets_rainbow_brackets() {
        let mut o = Options::default();
        o.set_by_name("rb", OptionValue::Bool(false)).unwrap();
        assert!(
            !o.rainbow_brackets,
            "rb alias must set rainbow_brackets to false"
        );
        assert_eq!(
            o.get_by_name("rb"),
            Some(OptionValue::Bool(false)),
            "get_by_name(rb) must reflect the new value"
        );
        assert_eq!(
            o.get_by_name("rainbow_brackets"),
            Some(OptionValue::Bool(false)),
            "get_by_name(rainbow_brackets) must also reflect the new value"
        );
    }

    #[test]
    fn autoreload_default_true() {
        assert!(
            Options::default().autoreload,
            "autoreload must default true"
        );
    }

    #[test]
    fn options_ar_alias_sets_autoreload() {
        let mut o = Options::default();
        o.set_by_name("ar", OptionValue::Bool(false)).unwrap();
        assert!(!o.autoreload, "ar alias must set autoreload");
        assert_eq!(o.get_by_name("autoreload"), Some(OptionValue::Bool(false)));
    }

    // ── updatetime ────────────────────────────────────────────────────────────

    #[test]
    fn updatetime_default_4000() {
        let o = Options::default();
        assert_eq!(o.updatetime, 4000, "updatetime must default to 4000 ms");
        assert_eq!(
            o.get_by_name("updatetime"),
            Some(OptionValue::Int(4000)),
            "get_by_name(updatetime) must return Int(4000)"
        );
    }

    #[test]
    fn options_ut_alias_sets_updatetime() {
        let mut o = Options::default();
        o.set_by_name("ut", OptionValue::Int(1000)).unwrap();
        assert_eq!(o.updatetime, 1000, "ut alias must set updatetime");
        assert_eq!(
            o.get_by_name("ut"),
            Some(OptionValue::Int(1000)),
            "get_by_name(ut) must reflect the new value"
        );
        assert_eq!(
            o.get_by_name("updatetime"),
            Some(OptionValue::Int(1000)),
            "get_by_name(updatetime) must also reflect the new value"
        );
    }

    // ── matchparen ────────────────────────────────────────────────────────────

    #[test]
    fn matchparen_default_true() {
        let o = Options::default();
        assert!(o.matchparen, "matchparen must default to true");
        assert_eq!(
            o.get_by_name("matchparen"),
            Some(OptionValue::Bool(true)),
            "get_by_name(matchparen) must return Bool(true)"
        );
    }

    #[test]
    fn options_matchparen_set_and_get() {
        let mut o = Options::default();
        o.set_by_name("matchparen", OptionValue::Bool(false))
            .unwrap();
        assert!(!o.matchparen, "matchparen must be false after set");
        assert_eq!(
            o.get_by_name("matchparen"),
            Some(OptionValue::Bool(false)),
            "get_by_name(matchparen) must reflect false"
        );
        // Alias mps
        o.set_by_name("mps", OptionValue::Bool(true)).unwrap();
        assert!(o.matchparen, "mps alias must set matchparen to true");
        assert_eq!(
            o.get_by_name("mps"),
            Some(OptionValue::Bool(true)),
            "get_by_name(mps) must reflect true"
        );
    }

    // ── fixendofline ──────────────────────────────────────────────────────────

    /// vim's default is `fixendofline` ON — a missing final newline is added
    /// on write. Confirmed against nvim 0.12 (`"abc"` saves as `"abc\n"`).
    #[test]
    fn fixendofline_default_true() {
        let o = Options::default();
        assert!(o.fixendofline, "fixendofline must default to true");
        assert_eq!(
            o.get_by_name("fixendofline"),
            Some(OptionValue::Bool(true)),
            "get_by_name(fixendofline) must return Bool(true)"
        );
    }

    #[test]
    fn options_fixendofline_set_and_get() {
        let mut o = Options::default();
        o.set_by_name("fixendofline", OptionValue::Bool(false))
            .unwrap();
        assert!(!o.fixendofline, "fixendofline must be false after set");
        assert_eq!(
            o.get_by_name("fixendofline"),
            Some(OptionValue::Bool(false)),
            "get_by_name(fixendofline) must reflect false"
        );
        // Alias fixeol
        o.set_by_name("fixeol", OptionValue::Bool(true)).unwrap();
        assert!(o.fixendofline, "fixeol alias must set fixendofline to true");
        assert_eq!(
            o.get_by_name("fixeol"),
            Some(OptionValue::Bool(true)),
            "get_by_name(fixeol) must reflect true"
        );
    }

    // ── foldmethod / foldenable / foldlevelstart ──────────────────────────────

    #[test]
    fn foldmethod_default_expr() {
        let o = Options::default();
        assert_eq!(
            o.foldmethod,
            FoldMethod::Expr,
            "foldmethod must default to Expr (tree-sitter)"
        );
        assert_eq!(
            o.get_by_name("foldmethod"),
            Some(OptionValue::String("expr".into())),
            "get_by_name(foldmethod) must return \"expr\""
        );
    }

    #[test]
    fn foldmethod_fdm_alias_roundtrip() {
        let mut o = Options::default();
        o.set_by_name("fdm", OptionValue::String("manual".into()))
            .unwrap();
        assert_eq!(o.foldmethod, FoldMethod::Manual);
        assert_eq!(
            o.get_by_name("fdm"),
            Some(OptionValue::String("manual".into()))
        );
        o.set_by_name("foldmethod", OptionValue::String("expr".into()))
            .unwrap();
        assert_eq!(o.foldmethod, FoldMethod::Expr);
        o.set_by_name("foldmethod", OptionValue::String("marker".into()))
            .unwrap();
        assert_eq!(o.foldmethod, FoldMethod::Marker);
        // "syntax" is an alias for "expr"
        o.set_by_name("foldmethod", OptionValue::String("syntax".into()))
            .unwrap();
        assert_eq!(o.foldmethod, FoldMethod::Expr);
    }

    #[test]
    fn foldmethod_rejects_invalid_value() {
        let mut o = Options::default();
        let err = o
            .set_by_name("foldmethod", OptionValue::String("bogus".into()))
            .unwrap_err();
        assert!(
            err.to_string().contains("must be"),
            "expected error about valid values, got: {err}"
        );
    }

    #[test]
    fn foldenable_default_true() {
        let o = Options::default();
        assert!(o.foldenable, "foldenable must default to true");
        assert_eq!(
            o.get_by_name("foldenable"),
            Some(OptionValue::Bool(true)),
            "get_by_name(foldenable) must return Bool(true)"
        );
    }

    #[test]
    fn foldenable_fen_alias_roundtrip() {
        let mut o = Options::default();
        o.set_by_name("fen", OptionValue::Bool(false)).unwrap();
        assert!(!o.foldenable, "fen alias must disable foldenable");
        assert_eq!(o.get_by_name("fen"), Some(OptionValue::Bool(false)));
        o.set_by_name("foldenable", OptionValue::Bool(true))
            .unwrap();
        assert!(o.foldenable);
    }

    #[test]
    fn foldlevelstart_default_99() {
        let o = Options::default();
        assert_eq!(o.foldlevelstart, 99, "foldlevelstart must default to 99");
        assert_eq!(
            o.get_by_name("foldlevelstart"),
            Some(OptionValue::Int(99)),
            "get_by_name(foldlevelstart) must return Int(99)"
        );
    }

    #[test]
    fn foldlevelstart_fls_alias_roundtrip() {
        let mut o = Options::default();
        o.set_by_name("fls", OptionValue::Int(0)).unwrap();
        assert_eq!(
            o.foldlevelstart, 0,
            "fls alias must set foldlevelstart to 0"
        );
        assert_eq!(o.get_by_name("fls"), Some(OptionValue::Int(0)));
        o.set_by_name("foldlevelstart", OptionValue::Int(5))
            .unwrap();
        assert_eq!(o.foldlevelstart, 5);
    }
}
