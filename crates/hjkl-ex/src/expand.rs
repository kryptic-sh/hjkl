use std::borrow::Cow;
use std::path::{
    Path,
    PathBuf,
};

/// Caller-supplied context for token expansion. hjkl-ex stays agnostic of
/// whether `current_path` / `alt_path` come from an Editor or a multi-slot
/// host — the caller fills whichever fields it has.
#[derive(Default, Clone, Debug)]
pub struct ExpandContext<'a> {
    /// Path of the current buffer (for `%`).
    pub current_path: Option<&'a Path>,
    /// Path of the alternate buffer (for `#`).
    pub alt_path: Option<&'a Path>,
    /// Word under cursor (for `<cword>`).
    pub cword: Option<Cow<'a, str>>,
    /// WORD under cursor — broader vim semantic, no whitespace at all (for `<cWORD>`).
    pub cwword: Option<Cow<'a, str>>,
    /// Filename under cursor (for `<cfile>`) — like `<cword>` but using the
    /// filename character class ([`filename_under_cursor`]) so paths such as
    /// `src/main.rs` expand whole.
    pub cfile: Option<Cow<'a, str>>,
    /// cwd for resolving `:p` modifier (defaults to std::env::current_dir() if None).
    pub cwd: Option<&'a Path>,
}

/// `true` when `c` belongs to the filename character class used by `<cfile>`.
///
/// Mirrors vim's `isfname` intent: letters, digits, and the path-punctuation
/// set `/ . - _ ~ $ + , #`. Kept deliberately narrow — brackets, spaces, and
/// quotes are excluded so a `<cfile>` on `see src/main.rs here` stops at the
/// surrounding whitespace. On Windows the class also takes `\` and the drive
/// `:`, as vim's Windows `isfname` default does, so `C:\src\main.rs` is one
/// filename rather than its last fragment.
fn is_fname_char(c: char) -> bool {
    c.is_alphanumeric()
        || matches!(c, '/' | '.' | '-' | '_' | '~' | '$' | '+' | ',' | '#')
        || (cfg!(windows) && matches!(c, '\\' | ':'))
}

/// vim keyword character class for `<cword>`: alphanumerics plus `_`. (vim's
/// `iskeyword` is configurable, but the cursor-word family here uses the
/// common default.)
fn is_keyword_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Extract the maximal run of characters satisfying `pred` around `col` (a
/// **char** index into `line`). Returns `None` when the cursor is past
/// end-of-line or sits on a character that fails `pred` — matching vim, where
/// a `<cword>`/`<cfile>` off its token yields nothing.
fn token_around(line: &str, col: usize, pred: impl Fn(char) -> bool) -> Option<String> {
    let chars: Vec<char> = line.chars().collect();
    if col >= chars.len() || !pred(chars[col]) {
        return None;
    }
    let mut start = col;
    while start > 0 && pred(chars[start - 1]) {
        start -= 1;
    }
    let mut end = col + 1;
    while end < chars.len() && pred(chars[end]) {
        end += 1;
    }
    Some(chars[start..end].iter().collect())
}

/// Maximal run of filename characters around `col` (char index). `None` off a
/// filename char / past EOL. Hosts use this to fill [`ExpandContext::cfile`].
pub fn filename_under_cursor(line: &str, col: usize) -> Option<String> {
    token_around(line, col, is_fname_char)
}

/// The keyword-class word under `col` (char index), for `<cword>`. `None` when
/// the cursor is on a non-keyword char (whitespace, punctuation) or past EOL.
pub fn word_under_cursor(line: &str, col: usize) -> Option<String> {
    token_around(line, col, is_keyword_char)
}

/// The whitespace-delimited WORD under `col` (char index), for `<cWORD>`: the
/// maximal run of non-whitespace around the cursor. `None` when the cursor is
/// on whitespace or past EOL.
pub fn big_word_under_cursor(line: &str, col: usize) -> Option<String> {
    token_around(line, col, |c| !c.is_whitespace())
}

/// Normalize the absolute path `abs` for `:p`.
///
/// Unix resolves it through the filesystem, falling back to the lexical join
/// for a file that does not exist yet. Windows normalizes it lexically with
/// `std::path::absolute`: `canonicalize` there returns the verbatim
/// `\\?\C:\…` form, which cmd.exe and many tools reject once `%:p` reaches a
/// `:!` command. (vim's `:p` does not resolve symlinks on any platform.)
#[cfg(windows)]
fn full_path(abs: PathBuf) -> PathBuf {
    std::path::absolute(&abs).unwrap_or(abs)
}

#[cfg(not(windows))]
fn full_path(abs: PathBuf) -> PathBuf {
    abs.canonicalize().unwrap_or(abs)
}

/// Apply a single modifier (`:p`, `:h`, `:t`) to a path string.
///
/// `cwd` supplies the base directory for `:p` (making a relative path
/// absolute); when `None` it falls back to the process working directory.
/// Returns `None` when the modifier is unrecognised.
fn apply_modifier(s: &str, modifier: &str, cwd: Option<&Path>) -> Option<String> {
    match modifier {
        "p" => {
            let p = Path::new(s);
            let cwd = cwd
                .map(Path::to_path_buf)
                .or_else(|| std::env::current_dir().ok())
                .unwrap_or_else(|| PathBuf::from("."));
            let abs = if p.is_absolute() {
                p.to_path_buf()
            } else {
                cwd.join(p)
            };
            Some(full_path(abs).display().to_string())
        }
        "h" => {
            let p = Path::new(s);
            match p.parent() {
                None => Some(String::new()),
                Some(parent) if parent == Path::new("") => Some(".".to_string()),
                Some(parent) => Some(parent.display().to_string()),
            }
        }
        "t" => {
            let p = Path::new(s);
            match p.file_name() {
                Some(name) => Some(name.to_string_lossy().into_owned()),
                None => Some(s.to_string()),
            }
        }
        _ => None,
    }
}

/// Apply a chain of modifiers (e.g. `p:h` from `%:p:h`) to a base value.
/// `cwd` is forwarded to `:p`. Returns `None` if any modifier is unknown.
fn apply_modifiers(mut value: String, modifiers: &str, cwd: Option<&Path>) -> Option<String> {
    if modifiers.is_empty() {
        return Some(value);
    }
    for modifier in modifiers.split(':') {
        if modifier.is_empty() {
            continue;
        }
        value = apply_modifier(&value, modifier, cwd)?;
    }
    Some(value)
}

/// Expand one of the five recognized tokens (`%`, `#`, `<cword>`, `<cWORD>`,
/// `<cfile>`, each with an optional `:mod` chain) against its base source.
/// Matches when `token` is exactly `prefix` or `prefix:` + modifiers; returns
/// `None` when the token isn't that form or the base source is unavailable.
fn expand_one(
    base: Option<String>,
    token: &str,
    prefix: &str,
    cwd: Option<&Path>,
) -> Option<String> {
    let mods = token
        .strip_prefix(prefix)
        .filter(|rest| rest.is_empty() || rest.starts_with(':'))
        .map(|rest| rest.strip_prefix(':').unwrap_or(""))?;
    apply_modifiers(base?, mods, cwd)
}

/// Expand a single token (`%`, `#`, `<cword>`, `<cWORD>`, `<cfile>`, possibly with
/// modifier suffix `:p:h:t`) to its literal value. Returns None when the
/// token isn't a recognized expansion form OR when the underlying source
/// is unavailable (e.g. `%` with no current_path).
pub fn expand_filename(ctx: &ExpandContext<'_>, token: &str) -> Option<String> {
    // `%` with optional `:mod` chain.
    if let Some(expanded) = expand_one(
        ctx.current_path.map(|p| p.display().to_string()),
        token,
        "%",
        ctx.cwd,
    ) {
        return Some(expanded);
    }

    // `#` with optional `:mod` chain.
    if let Some(expanded) = expand_one(
        ctx.alt_path.map(|p| p.display().to_string()),
        token,
        "#",
        ctx.cwd,
    ) {
        return Some(expanded);
    }

    // `<cword>` with optional `:mod` chain.
    if let Some(expanded) = expand_one(
        ctx.cword.as_deref().map(String::from),
        token,
        "<cword>",
        ctx.cwd,
    ) {
        return Some(expanded);
    }

    // `<cWORD>` with optional `:mod` chain.
    if let Some(expanded) = expand_one(
        ctx.cwword.as_deref().map(String::from),
        token,
        "<cWORD>",
        ctx.cwd,
    ) {
        return Some(expanded);
    }

    // `<cfile>` with optional `:mod` chain.
    if let Some(expanded) = expand_one(
        ctx.cfile.as_deref().map(String::from),
        token,
        "<cfile>",
        ctx.cwd,
    ) {
        return Some(expanded);
    }

    None
}

/// Extract the expansion token starting at `s` (which must start with `%`,
/// `#`, `<cword>`, `<cWORD>`, or `<cfile>`). Returns the token including any
/// trailing `:mod` chain consumed; the caller advances past it.
fn extract_token(s: &str) -> &str {
    // Determine the base length.
    let base_len =
        if s.starts_with("<cword>") || s.starts_with("<cWORD>") || s.starts_with("<cfile>") {
            7
        } else if s.starts_with('%') || s.starts_with('#') {
            1
        } else {
            // Should not be called without a known prefix.
            return s;
        };

    // Consume optional `:mod` chain.
    let mut end = base_len;
    let bytes = s.as_bytes();
    while end < bytes.len() && bytes[end] == b':' {
        // Scan one modifier segment (letters a-z).
        let colon_pos = end;
        end += 1; // skip `:`
        let seg_start = end;
        while end < bytes.len() && bytes[end].is_ascii_alphabetic() {
            end += 1;
        }
        if end == seg_start {
            // Empty segment after `:` — not a modifier, stop.
            end = colon_pos;
            break;
        }
    }
    &s[..end]
}

/// Walk an arg string left-to-right, replacing every `%[:mods]`, `#[:mods]`,
/// `<cword>[:mods]`, `<cWORD>[:mods]`, `<cfile>[:mods]` occurrence with its
/// expansion. Tokens
/// that fail to expand are LEFT IN PLACE unchanged (vim parity).
///
/// Token boundaries: a `%` or `#` not preceded by a backslash is a
/// candidate start. `<cword>`/`<cWORD>` match literally (case-sensitive).
/// Backslash-escaped variants `\%` `\#` are preserved as `%`/`#` literals.
///
/// For the argument of an ex command that is then dispatched, use
/// [`expand_command_args`].
pub fn expand_args(ctx: &ExpandContext<'_>, args: &str) -> String {
    let mut result = String::with_capacity(args.len());
    let mut i = 0;
    let bytes = args.as_bytes();
    let len = bytes.len();

    while i < len {
        // Handle backslash escape for `%` and `#`.
        if bytes[i] == b'\\' && i + 1 < len && (bytes[i + 1] == b'%' || bytes[i + 1] == b'#') {
            // `\%` → literal `%`, `\#` → literal `#`.
            result.push(bytes[i + 1] as char);
            i += 2;
            continue;
        }

        // Check for expansion token start.
        let rest = &args[i..];
        if bytes[i] == b'%'
            || bytes[i] == b'#'
            || rest.starts_with("<cword>")
            || rest.starts_with("<cWORD>")
            || rest.starts_with("<cfile>")
        {
            let token = extract_token(rest);
            match expand_filename(ctx, token) {
                Some(expanded) => {
                    result.push_str(&expanded);
                }
                None => {
                    // Leave token in place (vim parity).
                    result.push_str(token);
                }
            }
            // `token` includes any trailing `:mod` chain, so advancing by its
            // length skips exactly the consumed portion.
            i += token.len();
            continue;
        }

        // Ordinary character.
        // Safety: we index by byte but push as char; handle multi-byte by pushing char.
        let ch = args[i..].chars().next().unwrap();
        result.push(ch);
        i += ch.len_utf8();
    }

    result
}

/// What precedes a file name that would otherwise read as something else.
const FILE_PREFIX: &str = "./";

/// `name` spelled so that `:read` takes it as a file: a leading `!` there
/// names a shell command, so such a name is returned as `./!…`, the same file.
pub(crate) fn read_file_argument(name: &str) -> String {
    if name.trim_start().starts_with('!') {
        format!("{FILE_PREFIX}{name}")
    } else {
        name.to_string()
    }
}

/// [`expand_args`] for the argument of the command `canonical_name`.
///
/// What the argument is follows from the text as typed, not from what it
/// expands to: `:read` runs an argument typed with a leading `!` as a shell
/// command, and takes any other as a file, so an expansion that starts with `!`
/// is returned as `./!…`. A host that expands before dispatching uses this
/// rather than [`expand_args`].
///
/// `canonical_name` is the resolved name ([`ExCommand::name`]), as the
/// dispatcher finds it: an abbreviation such as `"r"` gets no `./`.
///
/// Blanks before the argument are kept and none is added: where `args` was
/// glued to the command word (`r%`), the host puts a blank between the word and
/// the result.
///
/// [`ExCommand::name`]: crate::ExCommand::name
pub fn expand_command_args(ctx: &ExpandContext<'_>, canonical_name: &str, args: &str) -> String {
    let typed = args.trim_start();
    let blank = &args[..args.len() - typed.len()];
    let value = expand_args(ctx, typed);
    if canonical_name == "read" && !typed.starts_with('!') {
        format!("{blank}{}", read_file_argument(&value))
    } else {
        format!("{blank}{value}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn percent_with_current_path() {
        let ctx = ExpandContext {
            current_path: Some(Path::new("src/main.rs")),
            ..Default::default()
        };
        assert_eq!(expand_filename(&ctx, "%"), Some("src/main.rs".to_string()));
    }

    #[test]
    fn percent_no_current_path_returns_none() {
        let ctx = ExpandContext::default();
        assert_eq!(expand_filename(&ctx, "%"), None);
    }

    #[test]
    fn hash_with_alt_path() {
        let ctx = ExpandContext {
            alt_path: Some(Path::new("src/lib.rs")),
            ..Default::default()
        };
        assert_eq!(expand_filename(&ctx, "#"), Some("src/lib.rs".to_string()));
    }

    #[test]
    fn cword_with_value() {
        let ctx = ExpandContext {
            cword: Some(Cow::Borrowed("foo")),
            ..Default::default()
        };
        assert_eq!(expand_filename(&ctx, "<cword>"), Some("foo".to_string()));
    }

    #[test]
    fn cword_none_returns_none() {
        let ctx = ExpandContext::default();
        assert_eq!(expand_filename(&ctx, "<cword>"), None);
    }

    #[test]
    fn cfile_with_value() {
        let ctx = ExpandContext {
            cfile: Some(Cow::Borrowed("src/main.rs")),
            ..Default::default()
        };
        assert_eq!(
            expand_filename(&ctx, "<cfile>"),
            Some("src/main.rs".to_string())
        );
    }

    #[test]
    fn cfile_none_returns_none() {
        let ctx = ExpandContext::default();
        assert_eq!(expand_filename(&ctx, "<cfile>"), None);
    }

    #[test]
    fn cfile_modifier_basename() {
        // `<cfile>:t` should apply the `:t` modifier like any other token.
        let ctx = ExpandContext {
            cfile: Some(Cow::Borrowed("src/main.rs")),
            ..Default::default()
        };
        assert_eq!(
            expand_filename(&ctx, "<cfile>:t"),
            Some("main.rs".to_string())
        );
    }

    #[test]
    fn expand_args_cfile_surrounded() {
        let ctx = ExpandContext {
            cfile: Some(Cow::Borrowed("src/main.rs")),
            ..Default::default()
        };
        assert_eq!(expand_args(&ctx, "e <cfile>!"), "e src/main.rs!");
    }

    #[test]
    fn filename_under_cursor_on_path() {
        // Cursor sits on the path token; expansion grabs the whole path,
        // stopping at the surrounding spaces.
        let line = "see src/main.rs here";
        let col = line.find("main").unwrap();
        assert_eq!(
            filename_under_cursor(line, col).as_deref(),
            Some("src/main.rs")
        );
    }

    #[test]
    fn filename_under_cursor_on_path_start() {
        // Anchoring on the first char of the path still yields the full run.
        let line = "see src/main.rs here";
        let col = line.find("src").unwrap();
        assert_eq!(
            filename_under_cursor(line, col).as_deref(),
            Some("src/main.rs")
        );
    }

    #[test]
    fn filename_under_cursor_plain_word() {
        // A filename-legal plain word extracts as itself.
        let line = "hello world";
        let col = 0;
        assert_eq!(filename_under_cursor(line, col).as_deref(), Some("hello"));
    }

    #[test]
    fn filename_under_cursor_on_whitespace_is_none() {
        // Cursor on a space is not on a filename char → None (empty), like
        // `<cword>` off a word.
        let line = "see src/main.rs here";
        let col = line.find(' ').unwrap();
        assert_eq!(filename_under_cursor(line, col), None);
    }

    /// Windows paths are one `<cfile>`; elsewhere `\` and `:` stay separators
    /// of the token, as in vim's Unix `isfname`.
    #[test]
    fn filename_under_cursor_windows_path() {
        let line = r"see C:\src\main.rs here";
        let col = line.find("main").unwrap();
        let expected = if cfg!(windows) {
            r"C:\src\main.rs"
        } else {
            "main.rs"
        };
        assert_eq!(filename_under_cursor(line, col).as_deref(), Some(expected));
    }

    #[test]
    fn filename_under_cursor_rich_char_class() {
        // Exercise the full path punctuation set: `/`, `.`, `-`, `_`, `~`.
        let line = "open ~/foo-bar/base_name.v2.txt now";
        let col = line.find("base").unwrap();
        assert_eq!(
            filename_under_cursor(line, col).as_deref(),
            Some("~/foo-bar/base_name.v2.txt")
        );
    }

    #[test]
    fn filename_under_cursor_past_eol_is_none() {
        let line = "abc";
        assert_eq!(filename_under_cursor(line, 3), None);
        assert_eq!(filename_under_cursor(line, 99), None);
    }

    #[test]
    fn word_under_cursor_on_word() {
        let line = "let foo_bar = 1";
        let col = line.find("foo").unwrap();
        assert_eq!(word_under_cursor(line, col).as_deref(), Some("foo_bar"));
    }

    #[test]
    fn word_under_cursor_stops_at_punctuation() {
        // Keyword class excludes `.` and `/`, so `<cword>` on a path grabs only
        // the keyword segment under the cursor (unlike `<cfile>`).
        let line = "see src/main.rs here";
        let col = line.find("main").unwrap();
        assert_eq!(word_under_cursor(line, col).as_deref(), Some("main"));
    }

    #[test]
    fn word_under_cursor_off_word_is_none() {
        let line = "a . b";
        // Cursor on the `.` (non-keyword) → None.
        let col = line.find('.').unwrap();
        assert_eq!(word_under_cursor(line, col), None);
        // Cursor on whitespace → None.
        assert_eq!(word_under_cursor(line, 1), None);
    }

    #[test]
    fn big_word_under_cursor_whitespace_delimited() {
        // WORD is whitespace-delimited, so the whole `src/main.rs:12` token
        // comes back, punctuation and all.
        let line = "at src/main.rs:12 now";
        let col = line.find("main").unwrap();
        assert_eq!(
            big_word_under_cursor(line, col).as_deref(),
            Some("src/main.rs:12")
        );
    }

    #[test]
    fn big_word_under_cursor_on_whitespace_is_none() {
        let line = "a bb c";
        assert_eq!(big_word_under_cursor(line, 1), None); // the space after `a`
        assert_eq!(big_word_under_cursor(line, 2).as_deref(), Some("bb"));
    }

    #[test]
    fn big_word_under_cursor_past_eol_is_none() {
        let line = "abc";
        assert_eq!(big_word_under_cursor(line, 3), None);
    }

    #[test]
    fn percent_colon_p_absolute() {
        // Use a known relative path + explicit cwd to verify :p makes it absolute.
        // Since :p uses current_dir() internally, we just check it's absolute.
        let ctx = ExpandContext {
            current_path: Some(Path::new("Cargo.toml")),
            ..Default::default()
        };
        let expanded = expand_filename(&ctx, "%:p").unwrap();
        assert!(
            Path::new(&expanded).is_absolute(),
            ":p must produce absolute path, got {expanded:?}"
        );
        assert!(expanded.ends_with("Cargo.toml"), "must end with Cargo.toml");
    }

    #[test]
    #[cfg(unix)]
    fn percent_colon_p_uses_ctx_cwd() {
        // `:p` must resolve a relative path against `ctx.cwd` when supplied,
        // not the process working directory. Use a nonexistent cwd so
        // `canonicalize` fails and the lexical join is observable.
        let ctx = ExpandContext {
            current_path: Some(Path::new("rel.txt")),
            cwd: Some(Path::new("/nonexistent-cwd-abc")),
            ..Default::default()
        };
        assert_eq!(
            expand_filename(&ctx, "%:p"),
            Some("/nonexistent-cwd-abc/rel.txt".to_string())
        );
    }

    /// `:p` of an existing file through `..` is a plain normalized absolute
    /// path — never Windows' verbatim `\\?\` form, which tools reject.
    #[test]
    fn percent_colon_p_is_normalized_and_not_verbatim() {
        let cwd = tempfile::tempdir().unwrap();
        std::fs::create_dir(cwd.path().join("sub")).unwrap();
        std::fs::write(cwd.path().join("f.txt"), b"x").unwrap();
        let rel = Path::new("sub").join("..").join("f.txt");
        let ctx = ExpandContext {
            current_path: Some(&rel),
            cwd: Some(cwd.path()),
            ..Default::default()
        };
        let full = expand_filename(&ctx, "%:p").unwrap();
        assert!(!full.starts_with(r"\\?\"), "verbatim path: {full}");
        let full = Path::new(&full);
        assert!(full.is_absolute(), "{full:?}");
        assert!(full.ends_with("f.txt"), "{full:?}");
        assert!(
            !full
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir)),
            "`..` left in {full:?}"
        );
    }

    #[test]
    fn percent_colon_h_parent_dir() {
        let ctx = ExpandContext {
            current_path: Some(Path::new("src/main.rs")),
            ..Default::default()
        };
        assert_eq!(expand_filename(&ctx, "%:h"), Some("src".to_string()));
    }

    #[test]
    fn percent_colon_t_basename() {
        let ctx = ExpandContext {
            current_path: Some(Path::new("src/main.rs")),
            ..Default::default()
        };
        assert_eq!(expand_filename(&ctx, "%:t"), Some("main.rs".to_string()));
    }

    #[test]
    fn percent_colon_p_colon_h_parent_of_absolute() {
        let ctx = ExpandContext {
            current_path: Some(Path::new("src/main.rs")),
            ..Default::default()
        };
        let expanded = expand_filename(&ctx, "%:p:h").unwrap();
        let p = Path::new(&expanded);
        assert!(p.is_absolute(), ":p:h must be absolute, got {expanded:?}");
        // The last component should be "src" (the parent of main.rs).
        assert_eq!(
            p.file_name().map(|n| n.to_string_lossy().to_string()),
            Some("src".to_string())
        );
    }

    #[test]
    fn percent_colon_t_colon_p_silly_but_valid() {
        // %:t:p → basename then made absolute: basename "main.rs" joined to cwd.
        let ctx = ExpandContext {
            current_path: Some(Path::new("src/main.rs")),
            ..Default::default()
        };
        let expanded = expand_filename(&ctx, "%:t:p").unwrap();
        let p = Path::new(&expanded);
        assert!(p.is_absolute(), "%:t:p must be absolute, got {expanded:?}");
        assert!(
            expanded.ends_with("main.rs"),
            "%:t:p must end with main.rs, got {expanded:?}"
        );
    }

    #[test]
    fn percent_bogus_modifier_returns_none() {
        let ctx = ExpandContext {
            current_path: Some(Path::new("src/main.rs")),
            ..Default::default()
        };
        assert_eq!(expand_filename(&ctx, "%:bogus"), None);
    }

    #[test]
    fn expand_args_percent_dot_txt_suffix() {
        // vim semantic: `%` is expanded, `.txt` is literal suffix.
        let ctx = ExpandContext {
            current_path: Some(Path::new("src/main.rs")),
            ..Default::default()
        };
        assert_eq!(expand_args(&ctx, "%.txt"), "src/main.rs.txt");
    }

    #[test]
    fn expand_args_backslash_percent_literal() {
        let ctx = ExpandContext {
            current_path: Some(Path::new("src/main.rs")),
            ..Default::default()
        };
        assert_eq!(expand_args(&ctx, r"\%"), "%");
    }

    #[test]
    fn expand_args_cword_standalone() {
        let ctx = ExpandContext {
            cword: Some(Cow::Borrowed("foo")),
            ..Default::default()
        };
        assert_eq!(expand_args(&ctx, "<cword>"), "foo");
    }

    #[test]
    fn expand_args_cword_surrounded() {
        let ctx = ExpandContext {
            cword: Some(Cow::Borrowed("foo")),
            ..Default::default()
        };
        assert_eq!(expand_args(&ctx, "a <cword> b"), "a foo b");
    }

    #[test]
    fn expand_args_percent_in_middle() {
        let ctx = ExpandContext {
            current_path: Some(Path::new("src/main.rs")),
            ..Default::default()
        };
        // `foo % bar` — space-delimited; % expands in place.
        assert_eq!(expand_args(&ctx, "foo % bar"), "foo src/main.rs bar");
    }

    #[test]
    fn expand_args_unexpandable_left_in_place() {
        // No current_path set — % stays as-is.
        let ctx = ExpandContext::default();
        assert_eq!(expand_args(&ctx, "e %"), "e %");
    }

    #[test]
    fn expand_args_hash_backslash() {
        let ctx = ExpandContext {
            alt_path: Some(Path::new("src/lib.rs")),
            ..Default::default()
        };
        // \# → literal #, not alt path.
        assert_eq!(expand_args(&ctx, r"\#"), "#");
    }

    #[test]
    fn percent_colon_h_root_returns_empty() {
        // Path::parent() of "/" is None → return empty string.
        let ctx = ExpandContext {
            current_path: Some(Path::new("/")),
            ..Default::default()
        };
        // "/" has no parent → return "".
        let result = expand_filename(&ctx, "%:h");
        // On Unix "/" has parent None; we return empty string per spec.
        assert!(result.is_some());
    }

    #[test]
    fn percent_colon_h_no_separator() {
        // "main.rs" has parent "" → we return ".".
        let ctx = ExpandContext {
            current_path: Some(Path::new("main.rs")),
            ..Default::default()
        };
        assert_eq!(expand_filename(&ctx, "%:h"), Some(".".to_string()));
    }

    #[test]
    fn an_expanded_read_argument_that_starts_with_a_bang_names_a_file() {
        let ctx = ExpandContext {
            current_path: Some(Path::new("!cur")),
            alt_path: Some(Path::new("!alt")),
            cwword: Some(Cow::Borrowed("!word")),
            ..Default::default()
        };
        for (typed, expected) in [
            ("%", "./!cur"),
            ("  #", "  ./!alt"),
            ("<cWORD>", "./!word"),
            ("%.bak", "./!cur.bak"),
        ] {
            assert_eq!(expand_command_args(&ctx, "read", typed), expected);
        }
    }

    #[test]
    fn a_typed_shell_command_and_other_commands_expand_as_before() {
        let ctx = ExpandContext {
            current_path: Some(Path::new("!cur")),
            ..Default::default()
        };
        assert_eq!(expand_command_args(&ctx, "read", " !echo %"), " !echo !cur");
        assert_eq!(expand_command_args(&ctx, "read", "!%"), "!!cur");
        assert_eq!(expand_command_args(&ctx, "edit", "%"), "!cur");
        assert_eq!(expand_command_args(&ctx, "grep", "%"), "!cur");
    }
}
