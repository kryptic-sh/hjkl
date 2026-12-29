//! Archive extraction, path-traversal guards, and binary lookup.

use std::io::{
    self,
    Read as _,
};
use std::path::{
    Component,
    Path,
    PathBuf,
};

use super::InstallError;

/// Returns `Ok(joined_path)` if joined_path stays inside `root`. Rejects
/// parent-dir traversal, root prefixes, and absolute paths.
///
/// Neither `root` nor `entry` is required to exist on disk — this is a
/// pure-path check.
pub fn safe_join(root: &Path, entry: &Path) -> Result<PathBuf, InstallError> {
    let mut out = root.to_path_buf();
    for comp in entry.components() {
        match comp {
            Component::Normal(c) => out.push(c),
            Component::CurDir => {} // skip `.`
            // Reject parent-dir traversal, root prefixes, absolute paths.
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(InstallError::PathEscape(entry.display().to_string()));
            }
        }
    }
    Ok(out)
}

/// Determine the archive extension from the asset filename.  Returns one of
/// `"tar.gz"`, `"tgz"`, `"gz"`, `"zip"`, or `""` (raw binary).
pub(super) fn asset_ext(asset_name: &str) -> &'static str {
    let name = asset_name.to_ascii_lowercase();
    if name.ends_with(".tar.gz") || name.ends_with(".tgz") {
        "tar.gz"
    } else if name.ends_with(".gz") {
        "gz"
    } else if name.ends_with(".zip") {
        "zip"
    } else {
        ""
    }
}

/// Search `dir` for a file named `bin_name`.  Returns the path relative to
/// `dir` on success.
///
/// The probe is ordered, not first-hit-wins: `bin/<name>` first, then `<name>`
/// at the tree root, then a recursive search. An archive is free to ship both a
/// real `bin/rg` and, say, a `docs/examples/rg`, and the recursive walk is
/// driven by `read_dir`, whose order the platform does not define — so picking
/// the first match found meant the same archive could symlink a different file
/// on a different machine, or on the same machine twice.
///
/// The recursive fallback stays because real archives do nest the binary (under
/// a versioned top-level directory, most often), but its candidates are sorted
/// before one is chosen so the answer is at least stable for a given tree.
pub(super) fn find_bin(dir: &Path, bin_name: &str) -> Option<PathBuf> {
    // 1. The conventional location.
    let conventional = Path::new("bin").join(bin_name);
    if dir.join(&conventional).is_file() {
        return Some(conventional);
    }

    // 2. Flat archives put the binary straight at the root.
    let at_root = PathBuf::from(bin_name);
    if dir.join(&at_root).is_file() {
        return Some(at_root);
    }

    // 3. Anywhere else in the tree — shallowest first, then lexicographic, so
    //    the choice does not depend on `read_dir` order.
    let mut candidates: Vec<PathBuf> = walkdir(dir)
        .into_iter()
        .filter(|entry| entry.file_name().is_some_and(|fname| fname == bin_name))
        .filter_map(|entry| entry.strip_prefix(dir).ok().map(Path::to_path_buf))
        .collect();
    candidates.sort_by(|a, b| {
        a.components()
            .count()
            .cmp(&b.components().count())
            .then_with(|| a.cmp(b))
    });
    candidates.into_iter().next()
}

/// Simple recursive directory walker that yields `PathBuf` for every file.
fn walkdir(root: &Path) -> Vec<PathBuf> {
    let mut result = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                result.push(path);
            }
        }
    }
    result
}

/// Cap on the total bytes written while extracting one archive so a
/// decompression bomb (a tiny gz/zip inflating to terabytes) errors out
/// instead of filling the disk.
const MAX_EXTRACT_BYTES: u64 = 2 * 1024 * 1024 * 1024; // 2 GiB

/// `io::copy` against a shared byte budget: errors if the copy would exceed the
/// remaining budget (decompression-bomb guard) and decrements it otherwise.
pub(super) fn copy_capped<R: io::Read, W: io::Write>(
    r: &mut R,
    w: &mut W,
    budget: &mut u64,
) -> Result<(), InstallError> {
    // Read at most budget+1 so we can distinguish "exactly at the limit" from
    // "over the limit".
    let copied = io::copy(&mut r.take(budget.saturating_add(1)), w)?;
    if copied > *budget {
        return Err(InstallError::Archive(
            "archive expands beyond size limit".to_string(),
        ));
    }
    *budget -= copied;
    Ok(())
}

/// Extract an archive into `dest_dir` based on `ext`.
///
/// - `"tar.gz"` / `"tgz"` → flate2 + tar
/// - `"gz"` (no tar)      → single-file gzip, write to `bin_name`
/// - `"zip"`              → zip::ZipArchive
/// - `""`  (raw)          → copy dl_path → dest_dir/bin_name
///
/// Every entry path is validated by [`safe_join`]; total output is bounded by
/// [`MAX_EXTRACT_BYTES`].
pub(super) fn extract_archive(
    dl_path: &Path,
    ext: &str,
    dest_dir: &Path,
    bin_name: &str,
) -> Result<(), InstallError> {
    // Shared decompression budget across every file in the archive.
    let mut budget = MAX_EXTRACT_BYTES;
    match ext {
        "tar.gz" | "tgz" => {
            let f = std::fs::File::open(dl_path)?;
            let gz = flate2::read::GzDecoder::new(f);
            let mut archive = tar::Archive::new(gz);
            for entry in archive
                .entries()
                .map_err(|e| InstallError::Archive(e.to_string()))?
            {
                let mut entry = entry.map_err(|e| InstallError::Archive(e.to_string()))?;
                let entry_path = entry
                    .path()
                    .map_err(|e| InstallError::Archive(e.to_string()))?
                    .to_path_buf();
                let out = safe_join(dest_dir, &entry_path)?;
                if let Some(parent) = out.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                // Only extract regular files (skip symlinks, dirs, etc. in the
                // archive — dirs are created via create_dir_all above).
                if entry.header().entry_type().is_file() {
                    let mut dest_file = std::fs::File::create(&out)?;
                    copy_capped(&mut entry, &mut dest_file, &mut budget)?;
                } else if entry.header().entry_type() == tar::EntryType::Directory {
                    std::fs::create_dir_all(&out)?;
                }
            }
        }
        "gz" => {
            // Single-file gzip — no inner name; write directly to bin_name.
            let f = std::fs::File::open(dl_path)?;
            let mut gz = flate2::read::GzDecoder::new(f);
            let out = dest_dir.join(bin_name);
            let mut dest_file = std::fs::File::create(&out)?;
            copy_capped(&mut gz, &mut dest_file, &mut budget)?;
        }
        "zip" => {
            let f = std::fs::File::open(dl_path)?;
            let mut archive =
                zip::ZipArchive::new(f).map_err(|e| InstallError::Archive(e.to_string()))?;
            for i in 0..archive.len() {
                let mut entry = archive
                    .by_index(i)
                    .map_err(|e| InstallError::Archive(e.to_string()))?;
                let entry_path = PathBuf::from(
                    &*entry
                        .name()
                        .map_err(|e| InstallError::Archive(e.to_string()))?,
                );
                let out = safe_join(dest_dir, &entry_path)?;
                if entry.is_dir() {
                    std::fs::create_dir_all(&out)?;
                } else {
                    if let Some(parent) = out.parent() {
                        std::fs::create_dir_all(parent)?;
                    }
                    let mut dest_file = std::fs::File::create(&out)?;
                    copy_capped(&mut entry, &mut dest_file, &mut budget)?;
                }
            }
        }
        _ => {
            // Raw binary — copy as-is.
            let out = dest_dir.join(bin_name);
            std::fs::copy(dl_path, &out)?;
        }
    }
    Ok(())
}
