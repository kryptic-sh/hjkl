//! Path completion and directory-listing cache for ex commands.

use std::sync::Mutex;

/// Expand a leading `~` and any `$VAR` / `${VAR}` occurrences in `s` for the
/// purpose of a directory scan. Pure/testable: `home` substitutes a leading
/// bare `~` or `~` plus a separator, and `getenv` resolves variables.
///
/// - Leading `~` (bare) or `~/…` → `home` (`~/x` → `<home>/x`); on Windows `~\…`
///   too, as vim expands it there. `~user` is left untouched (no passwd lookup).
/// - `$NAME` / `${NAME}` anywhere → `getenv(NAME)`. Unknown variables are left
///   literally in place, so the resulting path simply won't exist and the scan
///   yields nothing rather than erroring.
///
/// This expands ONLY for the scan; callers keep the original typed prefix on the
/// returned candidates so accepting one preserves the `~` / `$VAR` the user typed.
fn expand_path_prefix(s: &str, home: &str, getenv: impl Fn(&str) -> Option<String>) -> String {
    // Expand a leading `~` (bare, or before a platform separator) to `home`.
    // `~user` is left as-is.
    let tilde_expanded = match s.strip_prefix('~') {
        Some("") => home.to_string(),
        Some(rest) if rest.starts_with(std::path::is_separator) => format!("{home}{rest}"),
        _ => s.to_string(),
    };

    // Expand `$NAME` / `${NAME}`; unknown vars are left literal.
    let mut out = String::with_capacity(tilde_expanded.len());
    let mut rest = tilde_expanded.as_str();
    while let Some(pos) = rest.find('$') {
        out.push_str(&rest[..pos]);
        let after = &rest[pos..]; // starts with '$'
        if let Some(braced) = after.strip_prefix("${") {
            if let Some(close) = braced.find('}') {
                let name = &braced[..close];
                match getenv(name) {
                    Some(val) => out.push_str(&val),
                    None => {
                        out.push_str("${");
                        out.push_str(name);
                        out.push('}');
                    }
                }
                rest = &braced[close + 1..];
                continue;
            }
            // No closing brace → treat `$` literally, keep scanning.
            out.push('$');
            rest = &after[1..];
            continue;
        }
        // `$NAME` — name is a run of `[A-Za-z0-9_]` (all ASCII, 1 byte each).
        let name_len = after[1..]
            .bytes()
            .take_while(|b| *b == b'_' || b.is_ascii_alphanumeric())
            .count();
        if name_len > 0 {
            let name = &after[1..1 + name_len];
            match getenv(name) {
                Some(val) => out.push_str(&val),
                None => {
                    out.push('$');
                    out.push_str(name);
                }
            }
            rest = &after[1 + name_len..];
        } else {
            // Lone `$` → literal.
            out.push('$');
            rest = &after[1..];
        }
    }
    out.push_str(rest);
    out
}

/// Last directory listing served by `complete_path_entries`, keyed by the
/// directory path and its mtime. One entry suffices: while typing one path,
/// the scan dir only changes when the caret crosses a `/`. A changed mtime
/// between keystrokes (a file added/removed/renamed in the dir) invalidates
/// it; the stale window is a dir that changes without its mtime moving.
struct PathEntriesCache {
    dir: std::path::PathBuf,
    mtime: std::time::SystemTime,
    /// (entry name, is_dir) for EVERY entry, hidden included — the
    /// hidden/prefix/dirs-only filters vary per keystroke and apply at
    /// query time.
    entries: Vec<(String, bool)>,
    /// Rescan count; tests read this to prove a repeat call on an unchanged
    /// dir hits the cache instead of re-reading the directory.
    pub scans: u64,
}
static PATH_ENTRIES_CACHE: Mutex<Option<PathEntriesCache>> = Mutex::new(None);

/// The directory `~` and a bare `:cd` resolve to.
pub fn home_dir() -> Option<String> {
    home_dir_from(std::env::var("HOME").ok(), std::env::home_dir())
}

/// `$HOME` when set and non-empty — Git Bash and MSYS set it on Windows too,
/// and vim honors it there — else the platform's profile directory (`profile`,
/// from `std::env::home_dir`). Windows normally has no `HOME`, so reading it
/// alone expanded `~` to nothing and sent a bare `:cd` to `.`.
fn home_dir_from(home_env: Option<String>, profile: Option<std::path::PathBuf>) -> Option<String> {
    home_env
        .filter(|h| !h.is_empty())
        .or_else(|| profile.map(|p| p.to_string_lossy().into_owned()))
}

/// Scan `cwd` for entries whose names begin with `file_part` (respecting the
/// `dir_part` prefix).  Appends `/` to directories.  Hidden entries (starting
/// with `.`) are skipped unless `file_part` itself starts with `.`.
///
/// A leading `~` / `~/` and `$VAR` / `${VAR}` in the directory portion are
/// expanded for the scan only; the returned candidates keep the original typed
/// `dir_part`, so accepting one preserves the `~` / `$VAR` the user typed.
///
/// When `dirs_only` is true, non-directory entries are filtered out (`:cd`
/// completion); directories still get their trailing `/`.
pub(super) fn complete_path_entries(
    prefix: &str,
    cwd: &std::path::Path,
    dirs_only: bool,
) -> Vec<String> {
    complete_path_entries_with(&PATH_ENTRIES_CACHE, prefix, cwd, dirs_only)
}

/// [`complete_path_entries`] over the listing cache `cache`: the
/// process-wide [`PATH_ENTRIES_CACHE`] in the editor, a private one in tests
/// that count its rescans.
fn complete_path_entries_with(
    cache: &Mutex<Option<PathEntriesCache>>,
    prefix: &str,
    cwd: &std::path::Path,
    dirs_only: bool,
) -> Vec<String> {
    // A bare `~` scans the home dir with entries prefixed `~/`.
    let prefix = if prefix == "~" { "~/" } else { prefix };
    // Split prefix at the last separator into (dir_part, file_part) — `/`, and
    // `\` too on Windows, where `C:\Us` is the natural thing to type.
    let (dir_part, file_part) = match prefix.rfind(std::path::is_separator) {
        Some(idx) => (&prefix[..=idx], &prefix[idx + 1..]),
        None => ("", prefix),
    };
    // Expand `~`/`$VAR` in the dir part for the scan; candidates keep `dir_part`.
    let home = home_dir().unwrap_or_default();
    let expanded_dir = expand_path_prefix(dir_part, &home, |k| std::env::var(k).ok());
    let scan_dir = if expanded_dir.is_empty() {
        cwd.to_path_buf()
    } else if std::path::Path::new(&expanded_dir).is_absolute() {
        std::path::PathBuf::from(&expanded_dir)
    } else {
        cwd.join(&expanded_dir)
    };
    // An unstat-able dir yields nothing, as before (a `read_dir` that fails
    // right after a successful `metadata` is a race we simply don't cache).
    let Ok(mtime) = std::fs::metadata(&scan_dir).and_then(|m| m.modified()) else {
        return Vec::new();
    };
    // Serve the listing from the one-entry cache when the dir is unchanged.
    let mut cache = cache.lock().expect("path entries cache poisoned");
    if !matches!(&*cache, Some(c) if c.dir == scan_dir && c.mtime == mtime) {
        let Ok(rd) = std::fs::read_dir(&scan_dir) else {
            return Vec::new();
        };
        // Every entry, hidden included — the query-time filters below apply
        // per keystroke and must see the whole directory.
        let mut entries: Vec<(String, bool)> = rd
            .filter_map(|e| e.ok())
            .filter_map(|e| {
                let name = e.file_name();
                let name_str = name.to_str()?.to_string();
                let is_dir = e.file_type().ok()?.is_dir();
                Some((name_str, is_dir))
            })
            .collect();
        entries.sort();
        let scans = cache.as_ref().map_or(0, |c| c.scans) + 1;
        *cache = Some(PathEntriesCache {
            dir: scan_dir,
            mtime,
            entries,
            scans,
        });
    }
    let cached = cache.as_ref().expect("path entries cache filled above");
    let show_hidden = file_part.starts_with('.');
    let mut results: Vec<String> = cached
        .entries
        .iter()
        .filter(|(name_str, is_dir)| {
            // Skip hidden unless file_part starts with '.'
            if !show_hidden && name_str.starts_with('.') {
                return false;
            }
            if !name_str.starts_with(file_part) {
                return false;
            }
            if dirs_only && !*is_dir {
                return false;
            }
            true
        })
        .map(|(name_str, is_dir)| {
            let suffix = if *is_dir { "/" } else { "" };
            format!("{dir_part}{name_str}{suffix}")
        })
        .collect();
    results.sort();
    results
}

#[cfg(test)]
mod tests {
    use super::super::tests::HomeGuard;
    use super::*;

    // ── ~ / $VAR path-prefix expansion (issue #305) ───────────────────────────

    #[test]
    fn expand_path_prefix_tilde() {
        let home = "/home/me";
        let none = |_: &str| None;
        // Bare `~` and `~/` expand to home; `~/sub/` keeps the tail.
        assert_eq!(expand_path_prefix("~", home, none), "/home/me");
        assert_eq!(expand_path_prefix("~/", home, none), "/home/me/");
        assert_eq!(expand_path_prefix("~/sub/", home, none), "/home/me/sub/");
        // `~user` is left untouched (no passwd lookup).
        assert_eq!(expand_path_prefix("~bob/x/", home, none), "~bob/x/");
        // A `~` not at the start is a literal char, not a home marker.
        assert_eq!(expand_path_prefix("a/~/", home, none), "a/~/");
        // `~\` is home on Windows, where `\` separates; elsewhere `\` is a
        // filename char and `~\x` a literal name.
        let expected = if cfg!(windows) {
            r"/home/me\sub\"
        } else {
            r"~\sub\"
        };
        assert_eq!(expand_path_prefix(r"~\sub\", home, none), expected);
    }

    #[test]
    fn expand_path_prefix_vars() {
        let get = |k: &str| (k == "FOO").then(|| "/opt/foo".to_string());
        // `$VAR` and `${VAR}` both expand.
        assert_eq!(expand_path_prefix("$FOO/", "", get), "/opt/foo/");
        assert_eq!(expand_path_prefix("${FOO}/bar/", "", get), "/opt/foo/bar/");
        // A var mid-prefix expands in place.
        assert_eq!(expand_path_prefix("pre/$FOO/", "", get), "pre//opt/foo/");
        // Unknown vars are left literal (so the scan simply finds nothing).
        assert_eq!(expand_path_prefix("$NOPE/", "", get), "$NOPE/");
        assert_eq!(expand_path_prefix("${NOPE}/", "", get), "${NOPE}/");
        // Lone `$` and empty braces stay literal.
        assert_eq!(expand_path_prefix("$", "", get), "$");
        assert_eq!(expand_path_prefix("$/x", "", get), "$/x");
    }

    #[test]
    fn expand_path_prefix_tilde_then_var() {
        let home = "/home/me";
        let get = |k: &str| (k == "SUB").then(|| "docs".to_string());
        // Leading `~` expands first, then the `$VAR` in the tail.
        assert_eq!(expand_path_prefix("~/$SUB/", home, get), "/home/me/docs/");
    }

    #[test]
    fn home_dir_prefers_home_env_then_the_profile_dir() {
        let profile = Some(std::path::PathBuf::from("profile"));
        assert_eq!(
            home_dir_from(Some("env-home".into()), profile.clone()).as_deref(),
            Some("env-home")
        );
        // Windows normally has no HOME: fall back to the profile directory.
        assert_eq!(
            home_dir_from(None, profile.clone()).as_deref(),
            Some("profile")
        );
        assert_eq!(
            home_dir_from(Some(String::new()), profile).as_deref(),
            Some("profile")
        );
        assert_eq!(home_dir_from(None, None), None);
    }

    /// The platform's own separator splits the prefix — `\` on Windows.
    #[test]
    fn complete_path_entries_splits_on_the_native_separator() {
        let cwd = tempfile::tempdir().unwrap();
        std::fs::create_dir(cwd.path().join("sub")).unwrap();
        std::fs::write(cwd.path().join("sub").join("file.txt"), b"x").unwrap();
        let sep = std::path::MAIN_SEPARATOR;
        let found = complete_path_entries(&format!("sub{sep}fi"), cwd.path(), false);
        assert_eq!(found, vec![format!("sub{sep}file.txt")]);
    }

    #[test]
    fn complete_path_entries_expands_tilde_and_preserves_prefix() {
        // Point HOME at a temp dir with a known layout, then assert the returned
        // candidates keep the typed `~/` prefix (not the expanded absolute path).
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir(home.path().join("Documents")).unwrap();
        std::fs::write(home.path().join("notes.txt"), b"x").unwrap();
        let cwd = tempfile::tempdir().unwrap();
        let _home = HomeGuard::set(home.path());

        let all = complete_path_entries("~/", cwd.path(), false);
        assert!(
            all.contains(&"~/Documents/".to_string()),
            "expected ~/Documents/ in {all:?}"
        );
        assert!(
            all.contains(&"~/notes.txt".to_string()),
            "expected ~/notes.txt in {all:?}"
        );

        // Filtering on a partial tail keeps the `~/` prefix too.
        let docs = complete_path_entries("~/Doc", cwd.path(), false);
        assert_eq!(docs, vec!["~/Documents/".to_string()]);

        // `~` before the platform's own separator — `~\Doc` on Windows.
        let sep = std::path::MAIN_SEPARATOR;
        let docs = complete_path_entries(&format!("~{sep}Doc"), cwd.path(), false);
        assert_eq!(docs, vec![format!("~{sep}Documents/")]);

        // A `$HOME/`-style prefix expands and preserves the typed `$HOME/`.
        let via_var = complete_path_entries("$HOME/no", cwd.path(), false);
        assert_eq!(via_var, vec!["$HOME/notes.txt".to_string()]);

        // Unknown var → directory doesn't exist → no candidates.
        let nope = complete_path_entries("$NOPE_305/", cwd.path(), false);
        assert!(
            nope.is_empty(),
            "expected empty for unknown var, got {nope:?}"
        );
    }

    // ── path-listing cache ────────────────────────────────────────────────────

    #[test]
    fn complete_path_entries_caches_listing_until_dir_mtime_changes() {
        // A private cache, so no other test's scans land in the counter.
        let cache = Mutex::new(None);
        let dir = tempfile::tempdir().unwrap();
        let temp_dir = dir.path();
        std::fs::write(temp_dir.join("alpha.txt"), b"x").unwrap();
        std::fs::write(temp_dir.join("beta.txt"), b"x").unwrap();
        let list = |cwd: &std::path::Path| complete_path_entries_with(&cache, "", cwd, false);
        let scans = || cache.lock().unwrap().as_ref().map_or(0, |c| c.scans);
        let has = |cands: &[String], name: &str| cands.iter().any(|c| c == name);

        // The first call scans the dir; the repeat call on the UNCHANGED dir
        // must hit the cache.
        let r1 = list(temp_dir);
        assert_eq!(scans(), 1);
        let r2 = list(temp_dir);
        assert_eq!(
            scans(),
            1,
            "repeat call on an unchanged dir must hit the cache instead of re-reading"
        );
        assert!(has(&r1, "alpha.txt") && has(&r2, "beta.txt"), "{r2:?}");

        // A new file bumps the dir's mtime → the next call must rescan and see
        // it. On filesystems whose dir mtime does not move on entry creation
        // (the cache's documented stale window — observed on the Windows CI
        // runner) the same-dir rescan cannot be observed; there the cache is
        // instead proven to invalidate on a different scan dir below.
        let mtime_before = std::fs::metadata(temp_dir)
            .and_then(|m| m.modified())
            .unwrap();
        std::fs::write(temp_dir.join("gamma.txt"), b"x").unwrap();
        let mtime_after = std::fs::metadata(temp_dir)
            .and_then(|m| m.modified())
            .unwrap();
        if mtime_after == mtime_before {
            // Force the mtime forward so the same-dir path stays testable on
            // coarse-mtime filesystems. Unix opens a directory as a File and
            // `set_times` it; Windows cannot (opening a directory needs
            // FILE_FLAG_BACKUP_SEMANTICS, which std does not expose).
            #[cfg(not(windows))]
            {
                let bumped = mtime_after + std::time::Duration::from_millis(1);
                let times = std::fs::FileTimes::new()
                    .set_accessed(bumped)
                    .set_modified(bumped);
                std::fs::File::open(temp_dir)
                    .unwrap()
                    .set_times(times)
                    .unwrap();
            }
        }
        let mtime_moved = std::fs::metadata(temp_dir)
            .and_then(|m| m.modified())
            .unwrap()
            != mtime_before;
        if mtime_moved {
            let r3 = list(temp_dir);
            assert_eq!(scans(), 2, "a dir mtime change must invalidate the cache");
            assert!(has(&r3, "gamma.txt"), "{r3:?}");
        } else {
            // The dir mtime did not move and could not be forced (Windows):
            // this is the cache's documented stale window. Prove it still
            // invalidates on a different scan dir.
            let other = temp_dir.join("other");
            std::fs::create_dir_all(&other).unwrap();
            std::fs::write(other.join("delta.txt"), b"x").unwrap();
            let r = list(&other);
            assert_eq!(scans(), 2, "a different scan dir must rescan");
            assert!(
                has(&r, "delta.txt"),
                "the new scan dir's entries must be listed: {r:?}"
            );
        }
    }
}
