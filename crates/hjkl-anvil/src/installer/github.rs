//! GitHub release installer and TOFU/pinned checksum verification.

use std::io::{
    Read,
    Write,
};
use std::path::{
    Path,
    PathBuf,
};

use hjkl_fs::is_safe_component;
use sha2::{
    Digest,
    Sha256,
};

use super::archive::{
    asset_ext,
    extract_archive,
    find_bin,
};
use super::finalize::{
    atomic_symlink,
    make_executable,
    move_dir_cross_device,
    package_backup_path,
};
use super::{
    Install,
    InstallError,
    InstallStatus,
};
use crate::manifest::{
    GithubMethod,
    InstallMethod,
    ToolSpec,
};
use crate::store::{
    self,
    ChecksumSidecar,
    RevSidecar,
};

/// True if `value` is safe to paste into a single path segment of the Github
/// release URL.
///
/// The host is fixed, but the path is not: a manifest value carrying `/` adds
/// path segments, `..` walks up out of `/<repo>/releases/download/…`, and `?`
/// or `#` truncate the path into a query/fragment — each of which points the
/// fetch at a *different* artifact on github.com. That is only caught by a
/// pinned checksum; on the TOFU path (first install, no pin) whatever comes
/// back becomes the trusted baseline for every later install. Backslashes and
/// whitespace/control characters are rejected too, since they invite parser
/// disagreement between us and the HTTP stack.
///
/// `%` is rejected for the same reason: rejecting a literal `../` while letting
/// `%2e%2e%2f` through would only move the traversal one decoding step away, and
/// no legitimate version or asset name in a release URL contains a percent.
fn is_safe_url_component(value: &str) -> bool {
    !value.is_empty()
        && !value.contains("..")
        && !value.chars().any(|c| {
            matches!(c, '/' | '\\' | '?' | '#' | '%') || c.is_whitespace() || c.is_control()
        })
}

/// True if `repo` is a plain `owner/name` pair — exactly one `/`, both segments
/// non-empty, only `[A-Za-z0-9._-]`, and neither segment a `.`/`..` traversal.
///
/// `repo` is the first thing interpolated into the release URL path, so the same
/// redirection attack as [`is_safe_url_component`] applies, with more room: a
/// repo of `owner/name/../../other` or `owner/name?x=` rewrites the whole path.
/// Restricting to the character set Github actually allows in an owner/repo
/// closes it without needing a URL parser.
fn is_safe_repo(repo: &str) -> bool {
    let Some((owner, name)) = repo.split_once('/') else {
        return false;
    };
    // A second `/` lands inside `name` and is rejected by the char check below,
    // which is what enforces "exactly one separator".
    [owner, name].into_iter().all(|seg| {
        !seg.is_empty()
            && seg != "."
            && seg != ".."
            && seg
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    })
}

/// Map `(OS, ARCH)` → one of the six canonical triples we support.
///
/// `linux-musl` is not auto-detected — it requires an explicit opt-in via a
/// future env var / config field.  Add it there; do not extend this fn.
///
/// TODO: expose an opt-in env var or config key (e.g. `ANVIL_MUSL=1`) that
/// overrides the result to `x86_64-unknown-linux-musl` on Linux/x86_64.
pub fn host_triple() -> Result<&'static str, InstallError> {
    use std::env::consts::{
        ARCH,
        OS,
    };
    Ok(match (OS, ARCH) {
        ("linux", "x86_64") => "x86_64-unknown-linux-gnu",
        ("linux", "aarch64") => "aarch64-unknown-linux-gnu",
        ("macos", "x86_64") => "x86_64-apple-darwin",
        ("macos", "aarch64") => "aarch64-apple-darwin",
        ("windows", "x86_64") => "x86_64-pc-windows-msvc",
        (os, arch) => return Err(InstallError::UnsupportedTriple(format!("{os}/{arch}"))),
    })
}

// ── TOFU / pinned SHA resolution ─────────────────────────────────────────────

/// How we handle the expected checksum for a given (tool, version, triple).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExpectedSha {
    /// Manifest had a real 64-hex hash for this triple — enforce strictly.
    Pinned(String),
    /// A prior TOFU install recorded this hash — enforce to detect tampering.
    Cached(String),
    /// First time seeing this (tool, version, triple) — accept any hash and
    /// record it in the sidecar.
    Tofu,
}

/// Resolve the expected SHA for a download.
///
/// Resolution order:
/// 1. Manifest entry for the triple (non-empty) → `Pinned`.
/// 2. Sidecar entry for `(version, triple)` → `Cached`.
/// 3. Otherwise → `Tofu`.
pub fn resolve_expected_sha(
    gh: &GithubMethod,
    tool: &str,
    version: &str,
    triple: &str,
    paths: &store::AnvilPaths,
) -> Result<ExpectedSha, InstallError> {
    // 1. Check manifest pin.
    if let Some(manifest_sha) = gh.sha256.get(triple)
        && !manifest_sha.is_empty()
    {
        return Ok(ExpectedSha::Pinned(manifest_sha.clone()));
    }

    // 2. Check sidecar cache.
    if let Some(sidecar) = ChecksumSidecar::read_in(paths, tool)?
        && let Some(cached) = sidecar.get(version, triple)
    {
        return Ok(ExpectedSha::Cached(cached.to_string()));
    }

    // 3. TOFU.
    Ok(ExpectedSha::Tofu)
}

// ── Github installer ──────────────────────────────────────────────────────────

pub struct GithubInstaller;

impl Install for GithubInstaller {
    fn install(
        &self,
        name: &str,
        spec: &ToolSpec,
        progress: &dyn Fn(InstallStatus),
    ) -> Result<PathBuf, InstallError> {
        let paths = store::AnvilPaths::from_xdg()?;
        install_github_inner(name, spec, &paths, real_download, progress)
    }
}

/// Real reqwest-backed downloader. Streams in 64 KiB chunks and reports
/// `Downloading` progress for each chunk.
fn real_download(
    url: &str,
    dest: &Path,
    progress: &dyn Fn(InstallStatus),
) -> Result<(), InstallError> {
    // Reject non-2xx responses. Without this a GitHub 404/500 HTML body would
    // be written to the staging file and treated as the artifact — and under
    // TOFU its hash would be recorded as the trusted checksum, or (for raw
    // binary assets) installed and symlinked as the executable.
    let response = reqwest::blocking::get(url)?.error_for_status()?;
    let total = response.content_length();
    let mut downloaded: u64 = 0;

    let mut reader = response;
    let mut file = std::fs::File::create(dest)?;
    let mut buf = [0u8; 65536];

    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])?;
        downloaded += n as u64;
        if downloaded > MAX_DOWNLOAD_BYTES {
            return Err(InstallError::Archive(format!(
                "download exceeds size limit of {MAX_DOWNLOAD_BYTES} bytes"
            )));
        }
        progress(InstallStatus::Downloading {
            bytes_downloaded: downloaded,
            total,
        });
    }

    Ok(())
}

/// Testable core of the Github install pipeline.
///
/// `paths` selects the data/cache roots — production callers pass
/// `store::AnvilPaths::from_xdg()`; tests pass an `AnvilPaths` built from a
/// per-test `TempDir` so parallel tests can never collide on disk, even when
/// reusing the same `name` (audit-r2 fix 4).
///
/// `download` is a closure `(url, dest_path, progress) -> Result<(), InstallError>`.
/// Production: `real_download`. Tests: copy fixture bytes.
pub fn install_github_inner(
    name: &str,
    spec: &ToolSpec,
    paths: &store::AnvilPaths,
    download: impl Fn(&str, &Path, &dyn Fn(InstallStatus)) -> Result<(), InstallError>,
    progress: &dyn Fn(InstallStatus),
) -> Result<PathBuf, InstallError> {
    if !matches!(spec.method, InstallMethod::Github(_)) {
        return Err(InstallError::UnsupportedMethod("not a github method"));
    }

    // `install_github_inner` is public and can be reached without going
    // through `install_blocking`, so re-validate the two identifiers that are
    // joined into filesystem paths below (staging dir, checksum sidecar,
    // extract/symlink paths).
    if !is_safe_component(name) {
        return Err(InstallError::PathEscape(name.to_string()));
    }
    if !is_safe_component(&spec.bin) {
        return Err(InstallError::PathEscape(spec.bin.clone()));
    }

    // Two workers can be installing the same tool at once, and every step past
    // this point is on shared state: one `staging/<name>` download dir, one
    // extract tree, one checksum sidecar read-then-written across steps 1 and
    // 6b, one package dir, one `bin/` symlink. Serialize the whole
    // decide → download → verify → extract → install sequence on the package
    // dir, which is the one path every install of this tool agrees on. The
    // locks are re-entrant per thread, so the atomic symlink and sidecar writes
    // inside nest safely under this one.
    let pkg_dir = store::package_dir_in(paths, name)?;
    if let Some(parent) = pkg_dir.parent() {
        std::fs::create_dir_all(parent)?;
    }
    hjkl_fs::with_lock_exclusive(&pkg_dir, || {
        Ok(install_github_locked(
            name, spec, paths, &pkg_dir, download, progress,
        ))
    })?
}

/// Outcome of downloading and verifying a Github release artifact.
struct VerifiedDownload {
    dl_path: PathBuf,
    sha256: String,
    is_tofu: bool,
}

/// The body of [`install_github_inner`], run while holding the install lock on
/// the tool's package directory.
fn install_github_locked(
    name: &str,
    spec: &ToolSpec,
    paths: &store::AnvilPaths,
    final_pkg: &Path,
    download: impl Fn(&str, &Path, &dyn Fn(InstallStatus)) -> Result<(), InstallError>,
    progress: &dyn Fn(InstallStatus),
) -> Result<PathBuf, InstallError> {
    let InstallMethod::Github(ref gh) = spec.method else {
        return Err(InstallError::UnsupportedMethod("not a github method"));
    };

    // 1. Detect triple → resolve expected sha (manifest pin | cached TOFU | first-time TOFU).
    let triple = host_triple()?;
    let expected = resolve_expected_sha(gh, name, &spec.version, triple, paths)?;

    // 2. Build download URL.
    let (url, ext) = resolve_download_url(gh, &spec.version, triple)?;

    // 3–4. Download to staging file and verify SHA-256.
    let staging_dir = paths.cache_root.join("staging").join(name);
    let verified =
        download_and_verify(name, &url, ext, &staging_dir, &expected, download, progress)?;

    // 5–6. Extract and locate the bin in the extracted tree.
    let (extract_dir, rel_bin) =
        extract_package(&verified.dl_path, ext, &staging_dir, &spec.bin, progress)?;

    // 6b. TOFU: only now — the archive extracted cleanly and contains the
    // expected binary — do we trust this hash and record it as the baseline.
    if verified.is_tofu {
        let mut sidecar = ChecksumSidecar::read_in(paths, name)?.unwrap_or_default();
        sidecar.set(&spec.version, triple, &verified.sha256);
        sidecar.write_in(paths, name)?;
        progress(InstallStatus::TofuRecorded {
            triple: triple.to_string(),
            sha256: verified.sha256.clone(),
        });
    }

    // 7. chmod 0755.
    make_executable(&extract_dir.join(&rel_bin))?;

    // 8. Two-stage rename: staging → final.
    swap_into_place(&extract_dir, final_pkg, progress)?;

    // 9–11. Symlink into bin/, write .rev sidecar, and report Done.
    let bin_path = link_and_record(
        name,
        spec,
        paths,
        final_pkg,
        &rel_bin,
        verified.sha256,
        progress,
    )?;

    // 12. Best-effort cleanup: the downloaded archive (and any residue) under
    // `staging/<name>` is no longer needed once the package is installed. A
    // failure here is non-fatal — a leftover artifact wastes disk, it doesn't
    // break the install — so the result is deliberately ignored.
    let _ = std::fs::remove_dir_all(&staging_dir);

    Ok(bin_path)
}

/// Validate manifest URL components and expand the Github release URL and
/// archive extension.
fn resolve_download_url(
    gh: &GithubMethod,
    version: &str,
    triple: &str,
) -> Result<(String, &'static str), InstallError> {
    // 2. Build download URL.
    //
    // `repo`, `version`, and the expanded asset name are pasted straight into
    // the URL path, so each has to be proven inert first: a value carrying
    // `../`, `?`, or `#` steers the fetch to a different artifact on
    // github.com, and on the TOFU path (first install, no pinned hash) whatever
    // that returns becomes the trusted baseline. The manifest is user-owned
    // config today; this closes the hole before a shared or remote registry
    // makes it reachable by someone other than the user.
    if !is_safe_repo(&gh.repo) {
        return Err(InstallError::UnsafeUrlComponent(gh.repo.clone()));
    }
    if !is_safe_url_component(version) {
        return Err(InstallError::UnsafeUrlComponent(version.to_string()));
    }
    let asset = gh
        .asset_pattern
        .replace("{triple}", triple)
        .replace("{version}", version);
    // Validate the *expanded* asset — the pattern is only safe if what the
    // substitutions produce is.
    if !is_safe_url_component(&asset) {
        return Err(InstallError::UnsafeUrlComponent(asset));
    }
    let url = format!(
        "https://github.com/{}/releases/download/{}/{}",
        gh.repo, version, asset
    );
    Ok((url, asset_ext(&asset)))
}

/// Download the artifact into `staging_dir` and verify its SHA-256 against
/// `expected`.
fn download_and_verify(
    name: &str,
    url: &str,
    ext: &str,
    staging_dir: &Path,
    expected: &ExpectedSha,
    download: impl Fn(&str, &Path, &dyn Fn(InstallStatus)) -> Result<(), InstallError>,
    progress: &dyn Fn(InstallStatus),
) -> Result<VerifiedDownload, InstallError> {
    // 3. Download to staging file.
    std::fs::create_dir_all(staging_dir)?;

    let dl_name = format!("{name}.{ext}");
    let dl_path = staging_dir.join(&dl_name);

    download(url, &dl_path, progress)?;

    // 4. Verify SHA-256 (or note that this is a first-time TOFU record).
    //
    // For a pinned/cached hash we fail closed here, before touching the
    // archive. For TOFU we do NOT record the hash yet: recording it before
    // the archive is proven to be a usable package would let a corrupt or
    // hostile first download poison the trust baseline (a bad hash becomes
    // the "expected" value for every future install). The sidecar write is
    // deferred to step 6b, after extraction + bin location succeed.
    progress(InstallStatus::Verifying);
    let actual_sha = sha256_file(&dl_path)?;
    let is_tofu = match expected {
        ExpectedSha::Pinned(expected_hash) | ExpectedSha::Cached(expected_hash) => {
            if &actual_sha != expected_hash {
                return Err(InstallError::ChecksumMismatch {
                    expected: expected_hash.clone(),
                    actual: actual_sha,
                });
            }
            false
        }
        ExpectedSha::Tofu => true,
    };

    Ok(VerifiedDownload {
        dl_path,
        sha256: actual_sha,
        is_tofu,
    })
}

/// Extract the downloaded archive into a clean `staging_dir/extract` tree and
/// locate `bin_name` within it.
fn extract_package(
    dl_path: &Path,
    ext: &str,
    staging_dir: &Path,
    bin_name: &str,
    progress: &dyn Fn(InstallStatus),
) -> Result<(PathBuf, PathBuf), InstallError> {
    // 5. Extract.
    progress(InstallStatus::Extracting);
    let extract_dir = staging_dir.join("extract");
    // A previous failed install may have left a partial tree here; extracting
    // on top of it would merge stale files into the final package (and
    // `find_bin` could pick up a stale binary).
    if extract_dir.exists() {
        std::fs::remove_dir_all(&extract_dir)?;
    }
    std::fs::create_dir_all(&extract_dir)?;
    extract_archive(dl_path, ext, &extract_dir, bin_name)?;

    // 6. Locate the bin in the extracted tree.
    let rel_bin = find_bin(&extract_dir, bin_name)
        .ok_or_else(|| InstallError::BinNotFound(bin_name.to_string()))?;

    Ok((extract_dir, rel_bin))
}

/// Two-stage move of `extract_dir` into `final_pkg`, rolling back to a backup
/// of any prior install on failure.
fn swap_into_place(
    extract_dir: &Path,
    final_pkg: &Path,
    progress: &dyn Fn(InstallStatus),
) -> Result<(), InstallError> {
    // 8. Two-stage rename: staging → final. `final_pkg` is the path
    // `install_github_inner` locked; its parent is already created there.
    progress(InstallStatus::Installing);
    let bak = package_backup_path(final_pkg);

    // If an old install exists, move it aside.
    if final_pkg.exists() {
        let _ = std::fs::remove_dir_all(&bak); // clean stale bak
        move_dir_cross_device(final_pkg, &bak)?;
    }

    // Move the extracted tree into place.
    match move_dir_cross_device(extract_dir, final_pkg) {
        Ok(()) => {
            // Success — remove backup.
            if bak.exists() {
                let _ = std::fs::remove_dir_all(&bak);
            }
            Ok(())
        }
        Err(e) => {
            // Rollback.
            if bak.exists() {
                let _ = move_dir_cross_device(&bak, final_pkg);
            }
            Err(InstallError::Io(e))
        }
    }
}

/// Symlink the installed binary into `bin/`, write the `.rev` sidecar, and
/// emit `Done`.
fn link_and_record(
    name: &str,
    spec: &ToolSpec,
    paths: &store::AnvilPaths,
    final_pkg: &Path,
    rel_bin: &Path,
    recorded_sha: String,
    progress: &dyn Fn(InstallStatus),
) -> Result<PathBuf, InstallError> {
    // 9. Symlink into bin/.
    let bin_dir = store::bin_dir_in(paths);
    std::fs::create_dir_all(&bin_dir)?;
    let link = bin_dir.join(&spec.bin);
    let bin_abs = final_pkg.join(rel_bin);
    atomic_symlink(&link, &bin_abs)?;

    // 10. Write .rev sidecar.
    let rev = RevSidecar {
        version: spec.version.clone(),
        sha256: recorded_sha,
    };
    store::write_rev_in(paths, name, &rev)?;

    // 11. Done.
    let bin_path = bin_abs;
    progress(InstallStatus::Done {
        bin_path: bin_path.clone(),
    });

    Ok(bin_path)
}

/// SHA-256 a file on disk, return lowercase hex string.
pub(super) fn sha256_file(path: &Path) -> Result<String, InstallError> {
    let mut f = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Cap on a single downloaded artifact so a runaway or endless HTTP body can't
/// fill the disk. Generous — no real dev tool approaches this.
const MAX_DOWNLOAD_BYTES: u64 = 2 * 1024 * 1024 * 1024; // 2 GiB
