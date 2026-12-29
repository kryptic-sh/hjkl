//! Grep backend detection, argument building, and output parsing.

use std::ffi::OsString;
use std::path::{
    Path,
    PathBuf,
};

/// One ripgrep match result.
pub struct RgMatch {
    pub path: PathBuf,
    pub line: u32, // 1-based
    pub _col: u32, // 1-based, byte column (reserved for future use)
    pub text: String,
}

/// Which search backend is available on this system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrepBackend {
    /// ripgrep (`rg`) — preferred; produces rich JSON output.
    Rg,
    /// POSIX `grep` — fallback when ripgrep is not installed.
    Grep,
    /// Windows-native `findstr` — fallback on vanilla Windows.
    Findstr,
    /// No supported search tool found on PATH.
    Neither,
}

/// Decide which search backend to use, caching the result for the process.
///
/// This used to shell out up to three `--version`/`/?` probes on **every**
/// requery (i.e. every keystroke in the grep picker). The available backend
/// doesn't change during a session, so the probe now runs once and the answer
/// is memoized.
pub fn detect_grep_backend() -> GrepBackend {
    static CACHED: std::sync::OnceLock<GrepBackend> = std::sync::OnceLock::new();
    *CACHED.get_or_init(probe_grep_backend)
}

/// Probe PATH to decide which backend is available. Cheap
/// (`--version` exits immediately) but spawns subprocesses, so callers should
/// go through the memoized [`detect_grep_backend`].
fn probe_grep_backend() -> GrepBackend {
    if std::process::Command::new("rg")
        .arg("--version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
    {
        return GrepBackend::Rg;
    }
    if std::process::Command::new("grep")
        .arg("--version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
    {
        return GrepBackend::Grep;
    }
    if std::process::Command::new("findstr")
        .arg("/?")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
    {
        return GrepBackend::Findstr;
    }
    GrepBackend::Neither
}

/// Build the argument vector for the `findstr` fallback backend, searching
/// `root` recursively for `pattern`.
///
/// Every caller goes through this so the grep picker and `:grep` cannot drift
/// apart on it again — they previously passed different path arguments and only
/// one of them bound the pattern safely.
///
/// The pattern is always handed over as `/c:<pattern>`, which is the part that
/// has to be right: `/c:` declares the rest of that argument to be the search
/// string, so a query beginning with `/` reaches findstr as a pattern instead
/// of being parsed as an option, and a query containing spaces stays one search
/// string instead of being split into several. `/s` recurses, `/n` prefixes
/// each hit with its line number — making the output `path:line:text`, which
/// [`parse_grep_line`] already reads — and `/r` asks for the regular-expression
/// interpretation of the search string that findstr documents as its default,
/// so queries behave as close to the `rg`/`grep` backends as findstr allows.
///
/// findstr has no ignore-file support and no exclusion flag, so unlike the
/// other two backends this one searches everything under `root`, `.git`
/// included.
pub fn findstr_argv(pattern: &str, root: &Path) -> Vec<OsString> {
    vec![
        OsString::from("/s"),
        OsString::from("/n"),
        OsString::from("/r"),
        OsString::from(format!("/c:{pattern}")),
        root.join("*").into_os_string(),
    ]
}

/// Parse one JSON line from `rg --json` output. Returns `Some(RgMatch)` for
/// lines of `"type":"match"`, `None` for everything else.
pub fn parse_rg_json_line(line: &str, root: &Path) -> Option<RgMatch> {
    if !line.contains("\"type\":\"match\"") {
        return None;
    }

    let path_text = extract_json_string(line, "\"path\":{\"text\":")?;
    let line_number: u32 = extract_json_u32(line, "\"line_number\":")?;
    let col: u32 = extract_json_u32(line, "\"start\":").unwrap_or(0) + 1;
    let match_text = extract_json_string(line, "\"lines\":{\"text\":").unwrap_or_default();
    let match_text = match_text.trim_end_matches('\n').to_owned();

    let abs_path = PathBuf::from(&path_text);
    let rel_path = abs_path
        .strip_prefix(root)
        .map(|p| p.to_path_buf())
        .unwrap_or(abs_path);

    Some(RgMatch {
        path: rel_path,
        line: line_number,
        _col: col,
        text: match_text,
    })
}

/// Extract a JSON string value that immediately follows the given key pattern.
pub fn extract_json_string(json: &str, key: &str) -> Option<String> {
    let start = json.find(key)? + key.len();
    let rest = &json[start..];
    let rest = rest.trim_start();
    if !rest.starts_with('"') {
        return None;
    }
    let inner = &rest[1..];
    let mut result = String::new();
    let mut chars = inner.chars();
    loop {
        match chars.next()? {
            '"' => break,
            '\\' => match chars.next()? {
                '"' => result.push('"'),
                '\\' => result.push('\\'),
                'n' => result.push('\n'),
                't' => result.push('\t'),
                c => {
                    result.push('\\');
                    result.push(c);
                }
            },
            c => result.push(c),
        }
    }
    Some(result)
}

/// Extract a u32 JSON number value that immediately follows the given key pattern.
pub fn extract_json_u32(json: &str, key: &str) -> Option<u32> {
    let start = json.find(key)? + key.len();
    let rest = json[start..].trim_start();
    let end = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    rest[..end].parse().ok()
}

/// Parse one line of `grep -rn` output (`path:line:text`).
///
/// Splits on `:` from the left: first segment is path, second is the 1-based
/// line number, everything after is the matched text (which may itself contain
/// `:`). Returns `None` for lines that don't conform (binary-file warnings,
/// etc.).
pub fn parse_grep_line(raw: &str, root: &Path) -> Option<RgMatch> {
    // Windows paths include a drive-letter prefix like `C:` that collides with
    // grep's `:` field separator. Skip past it before splitting so the colon
    // count matches the GNU/POSIX format the parser expects (path:line:text).
    let scan_start =
        if raw.len() >= 2 && raw.as_bytes()[1] == b':' && raw.as_bytes()[0].is_ascii_alphabetic() {
            2
        } else {
            0
        };
    let scan = &raw[scan_start..];
    let sep1 = scan.find(':')?;
    let after1 = sep1 + 1;
    let sep2 = scan[after1..].find(':')? + after1;
    let path_str = &raw[..scan_start + sep1];
    let line_str = &scan[after1..sep2];
    let text = scan[sep2 + 1..].trim_end_matches('\n').to_owned();

    let line: u32 = line_str.parse().ok()?;

    let abs_path = PathBuf::from(path_str);
    // `map_or_else` would keep the `strip_prefix` borrow alive across the
    // fallback move, so keep the match form here.
    let rel_path = match abs_path.strip_prefix(root) {
        Ok(p) => p.to_path_buf(),
        Err(_) => abs_path,
    };

    Some(RgMatch {
        path: rel_path,
        line,
        _col: 1,
        text,
    })
}

#[cfg(test)]
mod findstr_argv_tests {
    use super::*;

    /// The defect this guards: passing the raw query meant findstr parsed a
    /// query starting with `/` as an OPTION. `/c:` is what binds it as the
    /// search string, and the bare query must never appear on its own.
    #[test]
    fn slash_leading_query_is_bound_as_a_pattern() {
        let argv = findstr_argv("/usr/bin", Path::new("/tmp/proj"));
        assert!(
            argv.contains(&OsString::from("/c:/usr/bin")),
            "query must be bound by /c:, got {argv:?}"
        );
        assert!(
            !argv.iter().any(|a| a == "/usr/bin"),
            "the bare query must never reach findstr as its own argument: {argv:?}"
        );
    }

    /// A spaced query stays ONE argument — findstr would otherwise read the
    /// words as separate alternative search strings.
    #[test]
    fn spaced_query_stays_one_argument() {
        let argv = findstr_argv("fn main", Path::new("/tmp/proj"));
        assert!(
            argv.contains(&OsString::from("/c:fn main")),
            "spaced query must survive whole, got {argv:?}"
        );
        assert_eq!(
            argv.len(),
            5,
            "three flags, the pattern, the glob: {argv:?}"
        );
    }

    /// The path argument is `<root>\*` — an absolute glob under the picker's
    /// root, not a relative `*` that would search the process's cwd instead.
    #[test]
    fn searches_recursively_under_root() {
        let root = Path::new("/tmp/proj");
        let argv = findstr_argv("needle", root);
        assert_eq!(
            argv.last().expect("glob argument"),
            root.join("*").as_os_str(),
            "got {argv:?}"
        );
        assert!(argv.contains(&OsString::from("/s")), "recursive: {argv:?}");
        assert!(
            argv.contains(&OsString::from("/n")),
            "line numbers: {argv:?}"
        );
    }
}

#[cfg(test)]
mod parse_grep_line_tests {
    use super::*;

    #[test]
    fn parses_posix_path_line_text() {
        let m = parse_grep_line("src/main.rs:42:fn main()", Path::new("/tmp/proj"))
            .expect("must parse posix path");
        assert_eq!(m.path, PathBuf::from("src/main.rs"));
        assert_eq!(m.line, 42);
        assert_eq!(m.text, "fn main()");
    }

    #[test]
    fn parses_path_with_colon_in_text() {
        let m = parse_grep_line("a.txt:7:label: value", Path::new("/tmp"))
            .expect("colon-in-text must not break parsing");
        assert_eq!(m.line, 7);
        assert_eq!(m.text, "label: value");
    }

    #[test]
    fn parses_windows_drive_letter_path() {
        // Windows grep output: "C:\Users\...\findme.txt:2:UNIQUE"
        // The drive-letter colon must not be treated as a field separator.
        let m = parse_grep_line(
            r"C:\Users\runneradmin\Temp\findme.txt:2:UNIQUE_NEEDLE_42",
            Path::new(r"C:\Users\runneradmin\Temp"),
        )
        .expect("windows drive letter must parse");
        assert_eq!(m.line, 2);
        assert_eq!(m.text, "UNIQUE_NEEDLE_42");
        // strip_prefix below only triggers on Windows because the host OS
        // determines whether `\\` are treated as path separators. The
        // load-bearing assertion is just that the path contains the file
        // name — without the drive-letter fix, parse returns None entirely.
        assert!(m.path.to_string_lossy().ends_with("findme.txt"));
    }

    #[test]
    fn rejects_line_without_two_colons() {
        assert!(parse_grep_line("nopaththereonly", Path::new("/tmp")).is_none());
        assert!(parse_grep_line("only:onecolon", Path::new("/tmp")).is_none());
    }

    #[test]
    fn rejects_non_numeric_line() {
        // Without the drive-letter fix this is what we used to do to ALL
        // windows lines — making sure we still reject genuinely bad input.
        assert!(parse_grep_line("path:notanumber:text", Path::new("/tmp")).is_none());
    }
}
