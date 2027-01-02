//! The swap-file listing of a bare `-r`.

use std::fmt::Write as _;
use std::io;
use std::path::PathBuf;

use crate::printable;

/// `-r` (bare): enumerate `hjkl_app::swap::swap_dir()` for `*.swp` files,
/// read each header, and print a concise listing to stdout. Mirrors
/// `vim -r` (bare form, which lists swap files instead of opening one).
/// Unreadable / non-swap entries in the directory are silently skipped, same
/// tolerance `scan_orphan_scratch_swaps_in` applies elsewhere.
pub fn list_swap_files() -> io::Result<()> {
    let dir = hjkl_app::swap::swap_dir()?;
    let mut entries: Vec<(PathBuf, hjkl_app::swap::SwapHeader, bool)> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for entry in rd.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("swp") {
                continue;
            }
            if let Ok((header, _body)) = hjkl_app::swap::read_swap(&path) {
                let alive = hjkl_app::swap::pid_is_alive(header.writer_pid);
                entries.push((path, header, alive));
            }
        }
    }
    print!("{}", format_swap_listing(&entries));
    Ok(())
}

/// Pure formatter for [`list_swap_files`]'s `-r` (bare) listing — factored
/// out so it's unit-testable without touching real XDG directories. `alive`
/// is whether `header.writer_pid` is still a live process (crash vs. an
/// active concurrent session).
fn format_swap_listing(entries: &[(PathBuf, hjkl_app::swap::SwapHeader, bool)]) -> String {
    if entries.is_empty() {
        return "No swap files found\n".to_string();
    }
    // Stable, greppable order regardless of readdir's OS-dependent ordering.
    let mut sorted: Vec<&(PathBuf, hjkl_app::swap::SwapHeader, bool)> = entries.iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));

    let mut out = String::new();
    out.push_str("Swap files found:\n");
    for (swap_path, header, alive) in sorted {
        let file = if header.canonical_path.is_empty() {
            "[No Name]"
        } else {
            header.canonical_path.as_str()
        };
        let status = if *alive {
            "still running"
        } else {
            "process gone"
        };
        let _ = writeln!(
            out,
            "  {}",
            printable::name(&swap_path.display().to_string())
        );
        let _ = writeln!(out, "    file:  {}", printable::name(file));
        let _ = writeln!(out, "    pid:   {} ({status})", header.writer_pid);
        let _ = writeln!(
            out,
            "    saved: {} ms since epoch",
            header.write_time_unix_ms
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `format_swap_listing` — pure formatter unit test, independent of real
    /// XDG I/O (the subprocess route in `tests/recover_list.rs` covers the
    /// real `swap_dir()` + binary end-to-end).
    #[test]
    fn format_swap_listing_empty_and_populated() {
        assert_eq!(format_swap_listing(&[]), "No swap files found\n");

        let header = hjkl_app::swap::SwapHeader {
            magic: hjkl_app::swap::SwapHeader::MAGIC,
            version: hjkl_app::swap::SwapHeader::VERSION,
            canonical_path: "/home/user/crashed.txt".to_string(),
            file_mtime_unix_ms: 1_700_000_000_000,
            write_time_unix_ms: 1_700_000_001_000,
            cursor: (0, 0),
            writer_pid: 999_999_999, // almost certainly dead
        };
        let out =
            format_swap_listing(&[(PathBuf::from("/cache/hjkl/swap/abc123.swp"), header, false)]);
        assert!(out.contains("/home/user/crashed.txt"), "got: {out}");
        assert!(out.contains("/cache/hjkl/swap/abc123.swp"), "got: {out}");
        assert!(out.contains("process gone"), "got: {out}");
        assert!(out.contains("999999999"), "got: {out}");
    }

    #[test]
    fn a_listing_shows_control_characters_in_names_as_symbols() {
        let header = hjkl_app::swap::SwapHeader {
            magic: hjkl_app::swap::SwapHeader::MAGIC,
            version: hjkl_app::swap::SwapHeader::VERSION,
            canonical_path: "/tmp/a\u{1b}b\nc".to_string(),
            file_mtime_unix_ms: 0,
            write_time_unix_ms: 0,
            cursor: (0, 0),
            writer_pid: 1,
        };
        let out = format_swap_listing(&[(PathBuf::from("/swap/d\u{7}e.swp"), header, false)]);
        assert!(out.contains("  /swap/d\u{2407}e.swp\n"), "got: {out:?}");
        assert!(
            out.contains("file:  /tmp/a\u{241b}b\u{240a}c\n"),
            "got: {out:?}"
        );
        assert!(
            out.chars().all(|ch| ch == '\n' || !ch.is_control()),
            "got: {out:?}"
        );
    }
}
