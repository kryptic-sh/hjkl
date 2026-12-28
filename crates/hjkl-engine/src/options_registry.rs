//! One table describing every `:set`-able option.
//!
//! # Why this exists
//!
//! An option's name used to appear in roughly twenty hand-maintained places —
//! seven tables in `hjkl_ex::setopt` alone (the completion name list, the
//! boolean list, the enum-value map, the `?` query match, the `name=value`
//! match, the boolean match, and the `!` toggle match), plus the `Settings` and
//! `Options` structs, their defaults and converters, and the host's config-key
//! mapping and TOML writer.
//!
//! Nothing kept them in step, and they drifted. Found in one audit:
//!
//! - `:set inv<name>` was offered by completion and rejected by the parser, for
//!   every boolean option — the `inv` prefix had no arm at all.
//! - `:set <name>!` was implemented for four options and errored for the other
//!   thirty.
//! - `:set modifiable?` / `linebreak?` / `motion_sneak?` had no query arm.
//! - `updatetime`, `colorizer` and `colorizer_filetypes` had `Settings` fields
//!   and no `:set` name whatsoever.
//!
//! Every one of those is a table that was updated while its siblings were not.
//! [`OPTIONS`] replaces the lot: a name, its aliases, its type, its scope,
//! whether it persists to config, and a getter/setter pair against [`Settings`]. The
//! `no…` / `inv…` / `!` / `?` forms are then properties of
//! [`OptKind::Bool`] rather than four independent lists, so they cannot
//! disagree.
//!
//! # What is deliberately NOT here
//!
//! - **`Options` / `OptionsConfig` struct fields.** Both need compile-time
//!   fields (one is the engine's snapshot type, the other is a `serde`
//!   schema), so they stay hand-written. Tests pin them against this table
//!   rather than a macro generating them.
//! - **Host-owned pseudo-options** — `mouse`, `background`, `endofline`. None
//!   is a [`Settings`] field; the host intercepts them before the engine is
//!   consulted.

use crate::editor::Settings;
use crate::types::{
    DiagInlineMode,
    FoldMethod,
    OptionValue,
    SignColumnMode,
};

/// What kind of value an option holds, and what `:set` will accept for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptKind {
    /// `:set name`, `:set noname`, `:set invname`, `:set name!`,
    /// `:set name=on|off|true|false|yes|no|1|0`.
    Bool,
    /// `:set name=N`, rejected outside `min..=max`.
    Int { min: u32, max: u32 },
    /// `:set name=text`.
    Str,
    /// `:set name=one-of`. The slice is also the completion candidate list.
    Enum(&'static [&'static str]),
    /// A comma-separated list. Transported as [`OptionValue::String`]; hosts
    /// that have a richer representation (TOML arrays) split on `,`.
    StrList,
}

/// Whether an option applies globally, per buffer, or per window.
///
/// Config persistence is orthogonal to runtime scope and lives on
/// [`OptionDesc::persist`]: `persist` is `false` only for ephemeral per-buffer
/// properties (`readonly`, `modifiable`, `filetype`, `commentstring`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptScope {
    Global,
    BufferLocal,
    WindowLocal,
}

/// One `:set`-able option.
pub struct OptionDesc {
    /// Canonical name, as `:set name?` echoes it and as a config key.
    pub name: &'static str,
    /// Vim-style short forms (`cul` for `cursorline`).
    pub aliases: &'static [&'static str],
    pub kind: OptKind,
    pub scope: OptScope,
    /// Whether `:set` persists this option to the user's config file.
    pub persist: bool,
    /// Read the live value.
    pub get: fn(&Settings) -> OptionValue,
    /// Write it, rejecting a value the option cannot hold.
    pub set: fn(&mut Settings, OptionValue) -> Result<(), String>,
}

impl OptionDesc {
    /// True when `name` is this option's canonical name or one of its aliases.
    pub fn matches(&self, name: &str) -> bool {
        self.name == name || self.aliases.contains(&name)
    }

    /// Canonical name plus every alias, for completion candidate lists.
    pub fn all_names(&self) -> impl Iterator<Item = &'static str> {
        std::iter::once(self.name).chain(self.aliases.iter().copied())
    }
}

/// Find an option by canonical name or alias.
pub fn lookup(name: &str) -> Option<&'static OptionDesc> {
    OPTIONS.iter().find(|d| d.matches(name))
}

/// Copy every option in `scope` from `src` to `dst`, leaving all other fields
/// on `dst` untouched.
pub fn copy_scope(dst: &mut Settings, src: &Settings, scope: OptScope) {
    for d in OPTIONS.iter().filter(|d| d.scope == scope) {
        // Round-tripping a value from a valid `Settings` through its own
        // getter and setter is infallible (pinned by
        // `get_set_round_trips_for_every_option`).
        let _ = (d.set)(dst, (d.get)(src));
    }
}

/// Return every [`OptionDesc`] whose value differs between `before` and `after`.
pub fn changed_options(before: &Settings, after: &Settings) -> Vec<&'static OptionDesc> {
    OPTIONS
        .iter()
        .filter(|d| (d.get)(before) != (d.get)(after))
        .collect()
}

// ── value coercion helpers ───────────────────────────────────────────────────

fn want_bool(name: &str, v: OptionValue) -> Result<bool, String> {
    match v {
        OptionValue::Bool(b) => Ok(b),
        // `:set name=1` / `=0`, and the nvim API's integer booleans.
        OptionValue::Int(n) => Ok(n != 0),
        other => Err(format!("option `{name}` expects a boolean, got {other:?}")),
    }
}

fn want_int(name: &str, v: OptionValue) -> Result<i64, String> {
    match v {
        OptionValue::Int(n) => Ok(n),
        other => Err(format!("option `{name}` expects a number, got {other:?}")),
    }
}

fn want_str(name: &str, v: OptionValue) -> Result<String, String> {
    match v {
        OptionValue::String(s) => Ok(s),
        other => Err(format!("option `{name}` expects a string, got {other:?}")),
    }
}

// ── entry constructors ───────────────────────────────────────────────────────
//
// Each expands to the `(get, set)` pair for one field shape. Non-capturing
// closures coerce to `fn` pointers, so the table stays a `const`.

macro_rules! opt_bool {
    ($name:literal, $aliases:expr, $scope:ident, $field:ident) => {
        opt_bool!($name, $aliases, $scope, $field, true)
    };
    ($name:literal, $aliases:expr, $scope:ident, $field:ident, $persist:expr) => {
        OptionDesc {
            name: $name,
            aliases: $aliases,
            kind: OptKind::Bool,
            scope: OptScope::$scope,
            persist: $persist,
            get: |s: &Settings| OptionValue::Bool(s.$field),
            set: |s: &mut Settings, v: OptionValue| {
                s.$field = want_bool($name, v)?;
                Ok(())
            },
        }
    };
}

macro_rules! opt_int {
    ($name:literal, $aliases:expr, $scope:ident, $field:ident, $ty:ty, $min:literal, $max:expr) => {
        OptionDesc {
            name: $name,
            aliases: $aliases,
            kind: OptKind::Int {
                min: $min,
                max: $max,
            },
            scope: OptScope::$scope,
            persist: true,
            get: |s: &Settings| OptionValue::Int(s.$field as i64),
            set: |s: &mut Settings, v: OptionValue| {
                let n = want_int($name, v)?;
                if n < i64::from($min) || n > i64::from($max) {
                    return Err(format!(
                        "{} must be in range {}..={}, got {n}",
                        $name, $min, $max
                    ));
                }
                s.$field = n as $ty;
                Ok(())
            },
        }
    };
}

macro_rules! opt_str {
    ($name:literal, $aliases:expr, $scope:ident, $field:ident) => {
        opt_str!($name, $aliases, $scope, $field, true)
    };
    ($name:literal, $aliases:expr, $scope:ident, $field:ident, $persist:expr) => {
        OptionDesc {
            name: $name,
            aliases: $aliases,
            kind: OptKind::Str,
            scope: OptScope::$scope,
            persist: $persist,
            get: |s: &Settings| OptionValue::String(s.$field.clone()),
            set: |s: &mut Settings, v: OptionValue| {
                s.$field = want_str($name, v)?;
                Ok(())
            },
        }
    };
}

/// `min`/`max` are `u32` in [`OptKind::Int`]; `u32::MAX` is the "unbounded"
/// spelling.
const UNBOUNDED: u32 = u32::MAX;

const SIGNCOLUMN_VALUES: &[&str] = &["yes", "no", "auto"];
const FOLDMETHOD_VALUES: &[&str] = &["manual", "expr", "syntax", "marker"];
const DIAGINLINE_VALUES: &[&str] = &["off", "current", "all"];

/// Every `:set`-able option, in `:set all` display order (grouped by concern).
pub const OPTIONS: &[OptionDesc] = &[
    // ── indentation ─────────────────────────────────────────────────────────
    opt_int!(
        "shiftwidth",
        &["sw"],
        BufferLocal,
        shiftwidth,
        usize,
        1,
        UNBOUNDED
    ),
    opt_int!(
        "tabstop",
        &["ts"],
        BufferLocal,
        tabstop,
        usize,
        1,
        UNBOUNDED
    ),
    opt_int!(
        "softtabstop",
        &["sts"],
        BufferLocal,
        softtabstop,
        usize,
        0,
        UNBOUNDED
    ),
    opt_bool!("expandtab", &["et"], BufferLocal, expandtab),
    opt_bool!("autoindent", &["ai"], BufferLocal, autoindent),
    opt_bool!("smartindent", &["si"], BufferLocal, smartindent),
    // ── search ──────────────────────────────────────────────────────────────
    opt_bool!("ignorecase", &["ic"], Global, ignore_case),
    opt_bool!("smartcase", &["scs"], Global, smartcase),
    opt_bool!("wrapscan", &["ws"], Global, wrapscan),
    opt_bool!("hlsearch", &["hls"], Global, hlsearch),
    opt_bool!("incsearch", &["is"], Global, incsearch),
    // ── gutter and cursor highlights ────────────────────────────────────────
    opt_bool!("number", &["nu"], WindowLocal, number),
    opt_bool!("relativenumber", &["rnu"], WindowLocal, relativenumber),
    opt_int!(
        "numberwidth",
        &["nuw"],
        WindowLocal,
        numberwidth,
        usize,
        1,
        20
    ),
    opt_bool!("cursorline", &["cul"], WindowLocal, cursorline),
    opt_bool!("cursorcolumn", &["cuc"], WindowLocal, cursorcolumn),
    OptionDesc {
        name: "signcolumn",
        aliases: &["scl"],
        kind: OptKind::Enum(SIGNCOLUMN_VALUES),
        scope: OptScope::WindowLocal,
        persist: true,
        get: |s| {
            OptionValue::String(
                match s.signcolumn {
                    SignColumnMode::Yes => "yes",
                    SignColumnMode::No => "no",
                    SignColumnMode::Auto => "auto",
                }
                .to_string(),
            )
        },
        set: |s, v| {
            s.signcolumn = match want_str("signcolumn", v)?.as_str() {
                "yes" => SignColumnMode::Yes,
                "no" => SignColumnMode::No,
                "auto" => SignColumnMode::Auto,
                other => {
                    return Err(format!(
                        "signcolumn must be `yes`, `no`, or `auto`, got `{other}`"
                    ));
                }
            };
            Ok(())
        },
    },
    opt_str!("colorcolumn", &["cc"], WindowLocal, colorcolumn),
    // ── wrapping and scrolling ──────────────────────────────────────────────
    //
    // `wrap` and `linebreak` are two `:set` names over one tri-state field.
    // `:set wrap` picks char-break unless `linebreak` already chose word-break;
    // `:set nolinebreak` drops back to char-break rather than turning wrapping
    // off. Keeping both here (rather than one "wrap mode" enum) is what makes
    // `:set nowrap` and `:set invlinebreak` behave the way vim's do.
    OptionDesc {
        name: "wrap",
        aliases: &[],
        kind: OptKind::Bool,
        scope: OptScope::WindowLocal,
        persist: true,
        get: |s| OptionValue::Bool(s.wrap != hjkl_buffer::Wrap::None),
        set: |s, v| {
            s.wrap = if want_bool("wrap", v)? {
                match s.wrap {
                    hjkl_buffer::Wrap::Word => hjkl_buffer::Wrap::Word,
                    _ => hjkl_buffer::Wrap::Char,
                }
            } else {
                hjkl_buffer::Wrap::None
            };
            Ok(())
        },
    },
    OptionDesc {
        name: "linebreak",
        aliases: &["lbr"],
        kind: OptKind::Bool,
        scope: OptScope::WindowLocal,
        persist: true,
        get: |s| OptionValue::Bool(s.wrap == hjkl_buffer::Wrap::Word),
        set: |s, v| {
            s.wrap = if want_bool("linebreak", v)? {
                hjkl_buffer::Wrap::Word
            } else {
                match s.wrap {
                    hjkl_buffer::Wrap::None => hjkl_buffer::Wrap::None,
                    _ => hjkl_buffer::Wrap::Char,
                }
            };
            Ok(())
        },
    },
    opt_int!(
        "textwidth",
        &["tw"],
        BufferLocal,
        textwidth,
        usize,
        1,
        UNBOUNDED
    ),
    opt_int!(
        "scrolloff",
        &["so"],
        WindowLocal,
        scrolloff,
        usize,
        0,
        UNBOUNDED
    ),
    opt_int!(
        "sidescrolloff",
        &["siso"],
        WindowLocal,
        sidescrolloff,
        usize,
        0,
        UNBOUNDED
    ),
    opt_int!(
        "scroll_duration_ms",
        &[],
        Global,
        scroll_duration_ms,
        u16,
        0,
        65535
    ),
    // ── folding ─────────────────────────────────────────────────────────────
    OptionDesc {
        name: "foldmethod",
        aliases: &["fdm"],
        kind: OptKind::Enum(FOLDMETHOD_VALUES),
        scope: OptScope::WindowLocal,
        persist: true,
        get: |s| {
            OptionValue::String(
                match s.foldmethod {
                    FoldMethod::Manual => "manual",
                    FoldMethod::Expr => "expr",
                    FoldMethod::Marker => "marker",
                }
                .to_string(),
            )
        },
        set: |s, v| {
            s.foldmethod = match want_str("foldmethod", v)?.as_str() {
                "manual" => FoldMethod::Manual,
                // vim spells tree-sitter-driven folding `syntax`; hjkl calls
                // the same thing `expr`. Accepted, normalised on read-back.
                "expr" | "syntax" => FoldMethod::Expr,
                "marker" => FoldMethod::Marker,
                other => {
                    return Err(format!(
                        "foldmethod must be `manual`, `expr`, `syntax`, or `marker`, got `{other}`"
                    ));
                }
            };
            Ok(())
        },
    },
    opt_bool!("foldenable", &["fen"], WindowLocal, foldenable),
    opt_int!("foldcolumn", &["fdc"], WindowLocal, foldcolumn, u32, 0, 12),
    opt_int!(
        "foldlevelstart",
        &["fls"],
        Global,
        foldlevelstart,
        u32,
        0,
        UNBOUNDED
    ),
    opt_str!("foldmarker", &["fmr"], WindowLocal, foldmarker),
    // ── invisibles and guides ───────────────────────────────────────────────
    opt_bool!("list", &[], WindowLocal, list),
    OptionDesc {
        name: "listchars",
        aliases: &["lcs"],
        kind: OptKind::Str,
        scope: OptScope::WindowLocal,
        persist: true,
        get: |s| OptionValue::String(s.listchars.to_canonical_string()),
        set: |s, v| {
            s.listchars = hjkl_buffer::ListChars::parse(&want_str("listchars", v)?)?;
            Ok(())
        },
    },
    opt_bool!("indent_guides", &["ig"], WindowLocal, indent_guides),
    OptionDesc {
        name: "indent_guide_char",
        aliases: &["igc"],
        kind: OptKind::Str,
        scope: OptScope::WindowLocal,
        persist: true,
        get: |s| OptionValue::String(s.indent_guide_char.to_string()),
        set: |s, v| {
            let text = want_str("indent_guide_char", v)?;
            let mut chars = text.chars();
            let (Some(ch), None) = (chars.next(), chars.next()) else {
                return Err(format!(
                    "indent_guide_char expects exactly one character, got {text:?}"
                ));
            };
            s.indent_guide_char = ch;
            Ok(())
        },
    },
    // ── editing behaviour ───────────────────────────────────────────────────
    opt_str!("iskeyword", &["isk"], BufferLocal, iskeyword),
    opt_str!("formatoptions", &["fo"], BufferLocal, formatoptions),
    opt_bool!("autopair", &["ap"], BufferLocal, autopair),
    opt_bool!("autoclose-tag", &["act"], BufferLocal, autoclose_tag),
    opt_bool!("motion_sneak", &["snk"], Global, motion_sneak),
    opt_bool!("matchparen", &["mps"], Global, matchparen),
    opt_int!(
        "undolevels",
        &["ul"],
        BufferLocal,
        undo_levels,
        u32,
        0,
        UNBOUNDED
    ),
    opt_bool!("undobreak", &[], BufferLocal, undo_break_on_motion),
    OptionDesc {
        name: "timeoutlen",
        aliases: &["tm"],
        kind: OptKind::Int {
            min: 0,
            max: UNBOUNDED,
        },
        scope: OptScope::Global,
        persist: true,
        get: |s| OptionValue::Int(s.timeout_len.as_millis() as i64),
        set: |s, v| {
            let n = want_int("timeoutlen", v)?;
            if n < 0 {
                return Err(format!("timeoutlen must not be negative, got {n}"));
            }
            s.timeout_len = core::time::Duration::from_millis(n as u64);
            Ok(())
        },
    },
    opt_int!("updatetime", &["ut"], Global, updatetime, u32, 0, UNBOUNDED),
    // ── save behaviour ──────────────────────────────────────────────────────
    opt_bool!("format_on_save", &["fos"], BufferLocal, format_on_save),
    opt_bool!(
        "trim_trailing_whitespace",
        &["tts"],
        BufferLocal,
        trim_trailing_whitespace
    ),
    opt_bool!("fixendofline", &["fixeol"], BufferLocal, fixendofline),
    opt_bool!("autoreload", &["ar"], BufferLocal, autoreload),
    // ── external tooling ────────────────────────────────────────────────────
    opt_str!("makeprg", &["mp"], BufferLocal, makeprg),
    opt_str!("errorformat", &["efm"], BufferLocal, errorformat),
    // ── visual extras ───────────────────────────────────────────────────────
    opt_bool!("rainbow_brackets", &["rb"], WindowLocal, rainbow_brackets),
    opt_bool!("colorizer", &[], Global, colorizer),
    OptionDesc {
        name: "colorizer_filetypes",
        aliases: &[],
        kind: OptKind::StrList,
        scope: OptScope::Global,
        persist: true,
        get: |s| OptionValue::String(s.colorizer_filetypes.join(",")),
        set: |s, v| {
            // Empty entries are dropped so a trailing comma is harmless rather
            // than creating a filetype named "" that matches nothing.
            s.colorizer_filetypes = want_str("colorizer_filetypes", v)?
                .split(',')
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .map(str::to_string)
                .collect();
            Ok(())
        },
    },
    opt_bool!("tabline_icons", &[], Global, tabline_icons),
    opt_bool!("blame_inline", &[], WindowLocal, blame_inline),
    OptionDesc {
        name: "diagnostics_inline",
        aliases: &["diaginline"],
        kind: OptKind::Enum(DIAGINLINE_VALUES),
        scope: OptScope::WindowLocal,
        persist: true,
        get: |s| {
            OptionValue::String(
                match s.diagnostics_inline {
                    DiagInlineMode::Off => "off",
                    DiagInlineMode::Current => "current",
                    DiagInlineMode::All => "all",
                }
                .to_string(),
            )
        },
        set: |s, v| {
            s.diagnostics_inline = match want_str("diagnostics_inline", v)?.as_str() {
                "off" | "no" | "disable" | "disabled" => DiagInlineMode::Off,
                "current" | "cursor" | "line" => DiagInlineMode::Current,
                "all" | "on" | "enable" | "enabled" => DiagInlineMode::All,
                other => {
                    return Err(format!(
                        "diagnostics_inline must be `off`, `current`, or `all`, got `{other}`"
                    ));
                }
            };
            Ok(())
        },
    },
    // ── modelines ───────────────────────────────────────────────────────────
    opt_bool!("modeline", &["ml"], BufferLocal, modeline),
    opt_int!("modelines", &["mls"], Global, modelines, u32, 0, UNBOUNDED),
    // ── buffer-local (never persisted) ──────────────────────────────────────
    opt_bool!("readonly", &["ro"], BufferLocal, readonly, false),
    opt_bool!("modifiable", &["ma"], BufferLocal, modifiable, false),
    opt_str!("filetype", &["ft"], BufferLocal, filetype, false),
    opt_str!("commentstring", &["cms"], BufferLocal, commentstring, false),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_aliases_are_unique() {
        let mut seen = std::collections::HashSet::new();
        for d in OPTIONS {
            for n in d.all_names() {
                assert!(seen.insert(n), "`{n}` is registered twice");
            }
        }
    }

    /// Every entry must round-trip its own default: `set(get(x))` is a no-op.
    /// Catches a getter and setter that disagree about representation — the
    /// enum spellings and the `wrap` / `linebreak` pair especially.
    #[test]
    fn get_set_round_trips_for_every_option() {
        for d in OPTIONS {
            let mut s = Settings::default();
            let before = (d.get)(&s);
            (d.set)(&mut s, before.clone())
                .unwrap_or_else(|e| panic!("`{}` rejected its own value: {e}", d.name));
            let after = (d.get)(&s);
            assert_eq!(before, after, "`{}` did not round-trip", d.name);
        }
    }

    /// A boolean must actually flip, or the `no…` / `inv…` / `!` forms built
    /// on top of `OptKind::Bool` would silently do nothing.
    #[test]
    fn every_bool_option_flips() {
        for d in OPTIONS.iter().filter(|d| d.kind == OptKind::Bool) {
            let mut s = Settings::default();
            let OptionValue::Bool(before) = (d.get)(&s) else {
                panic!("`{}` is OptKind::Bool but does not get a Bool", d.name);
            };
            (d.set)(&mut s, OptionValue::Bool(!before)).unwrap();
            let OptionValue::Bool(after) = (d.get)(&s) else {
                unreachable!()
            };
            assert_eq!(after, !before, "`{}` did not flip", d.name);
        }
    }

    /// Enum options must accept every value they advertise for completion.
    #[test]
    fn every_enum_value_is_accepted() {
        for d in OPTIONS {
            let OptKind::Enum(values) = d.kind else {
                continue;
            };
            for v in values {
                let mut s = Settings::default();
                (d.set)(&mut s, OptionValue::String((*v).to_string())).unwrap_or_else(|e| {
                    panic!(
                        "`{}` advertises `{v}` for completion but rejects it: {e}",
                        d.name
                    )
                });
            }
        }
    }

    /// Integer bounds must admit their own endpoints, and reject just past
    /// them.
    #[test]
    fn int_bounds_admit_endpoints_and_reject_beyond() {
        for d in OPTIONS {
            let OptKind::Int { min, max } = d.kind else {
                continue;
            };
            let mut s = Settings::default();
            (d.set)(&mut s, OptionValue::Int(i64::from(min)))
                .unwrap_or_else(|e| panic!("`{}` rejected its own min {min}: {e}", d.name));
            if min > 0 {
                assert!(
                    (d.set)(&mut s, OptionValue::Int(i64::from(min) - 1)).is_err(),
                    "`{}` accepted a value below min {min}",
                    d.name
                );
            }
            if max != UNBOUNDED {
                (d.set)(&mut s, OptionValue::Int(i64::from(max)))
                    .unwrap_or_else(|e| panic!("`{}` rejected its own max {max}: {e}", d.name));
                assert!(
                    (d.set)(&mut s, OptionValue::Int(i64::from(max) + 1)).is_err(),
                    "`{}` accepted a value above max {max}",
                    d.name
                );
            }
        }
    }

    #[test]
    fn lookup_finds_by_alias() {
        assert_eq!(lookup("cul").unwrap().name, "cursorline");
        assert_eq!(lookup("ts").unwrap().name, "tabstop");
        assert!(lookup("definitely-not-an-option").is_none());
    }

    /// The non-persisted set is a deliberate, short list — anything landing in
    /// it by accident would stop being persistable without anyone noticing.
    #[test]
    fn non_persisted_set_is_exactly_the_documented_four() {
        let mut got: Vec<&str> = OPTIONS
            .iter()
            .filter(|d| !d.persist)
            .map(|d| d.name)
            .collect();
        got.sort_unstable();
        assert_eq!(
            got,
            ["commentstring", "filetype", "modifiable", "readonly"],
            "the non-persisted set changed — should this option really stay ephemeral?"
        );
    }

    #[test]
    fn copy_scope_preserves_wrap_states_and_leaves_other_scopes_untouched() {
        use hjkl_buffer::Wrap;

        for src_wrap in [Wrap::None, Wrap::Char, Wrap::Word] {
            for init_wrap in [Wrap::None, Wrap::Char, Wrap::Word] {
                let src = Settings {
                    wrap: src_wrap,
                    number: false,
                    cursorcolumn: true,
                    // Non-WindowLocal fields that must not be copied:
                    shiftwidth: 2,     // BufferLocal
                    readonly: true,    // BufferLocal
                    ignore_case: true, // Global
                    auto_wrap: false,  // non-registry
                    ..Settings::default()
                };

                let mut dst = Settings {
                    wrap: init_wrap,
                    number: true,
                    cursorcolumn: false,
                    shiftwidth: 8,
                    readonly: false,
                    ignore_case: false,
                    auto_wrap: true,
                    ..Settings::default()
                };

                copy_scope(&mut dst, &src, OptScope::WindowLocal);

                assert_eq!(
                    dst.wrap, src_wrap,
                    "copy_scope failed for src={src_wrap:?}, init={init_wrap:?}"
                );
                assert!(!dst.number);
                assert!(dst.cursorcolumn);
                assert_eq!(dst.shiftwidth, 8);
                assert!(!dst.readonly);
                assert!(!dst.ignore_case);
                assert!(dst.auto_wrap);
            }
        }
    }
}
