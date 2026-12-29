//! Staging-to-final package publishing, atomic symlinking, and `.rev` sidecars.

use std::io;
use std::path::{
    Path,
    PathBuf,
};

use super::{
    InstallError,
    InstallStatus,
};
use crate::manifest::ToolSpec;
use crate::store::{
    self,
    RevSidecar,
};

/// Rollback backup path for a package directory: a sibling named
/// `<pkgname>.bak`.
///
/// Derived by appending to the whole file name, never with
/// `Path::with_extension`, which *replaces* a trailing extension instead.
/// Package names are validated as a single path component but a dot is legal
/// inside one, so `with_extension("bak")` maps `foo.bar`, `foo.baz`, and plain
/// `foo` all onto the same `foo.bak`. The per-package install lock serializes
/// installs of the same tool but not of two *different* tools, so colliding
/// backups let one install `remove_dir_all` another's live rollback target — or
/// roll back by restoring the wrong package tree over it.
pub(super) fn package_backup_path(final_pkg: &Path) -> PathBuf {
    match final_pkg.file_name() {
        Some(name) => {
            let mut bak = name.to_os_string();
            bak.push(".bak");
            final_pkg.with_file_name(bak)
        }
        // Root / `..` — no file name to append to. Unreachable for a validated
        // package dir; keep the result distinct from the input so a caller can
        // never `remove_dir_all` the package itself.
        None => final_pkg.join("hjkl-anvil.bak"),
    }
}

/// Move a directory tree across filesystem boundaries (EXDEV), through the disk
/// I/O seam ([`hjkl_fs::move_atomic`]: `rename`, then a staged copy-then-delete).
///
/// The package tree is downloaded and extracted under the cache root and lands
/// under the data root, so `$XDG_CACHE_HOME` and `$XDG_DATA_HOME` on different
/// filesystems is the case this exists for — the `rename` simply fails there.
///
/// The seam improves on the hand-rolled walk this replaces in three ways that
/// matter for an archive whose contents nobody vetted:
///
/// - The fallback copy is **staged** beside its destination and swapped in, so
///   an install that dies mid-copy leaves no half-populated package directory
///   for `find_bin` to pick a stale binary out of later.
/// - Symlinks in the extracted tree are reproduced as symlinks. The old walk
///   classified with `is_dir()` (which follows) and copied with `fs::copy` (which
///   also follows), so a link became a full copy of its target — and a link to a
///   directory was recursed into.
/// - A fifo or device node in the tree is an error rather than a hang: `fs::copy`
///   on a fifo blocks forever waiting for a writer.
///
/// The source is never removed until the copy is complete, so a failed move
/// still leaves the extracted tree where it was.
pub(super) fn move_dir_cross_device(src: &Path, dst: &Path) -> io::Result<()> {
    // Default options: files keep the source's mode (the `chmod 0755` applied to
    // the binary before this point survives the move, as it did with `fs::copy`),
    // and the copy is durable — an install is exactly the write a user expects to
    // still be there after a crash.
    hjkl_fs::move_atomic(src, dst, &hjkl_fs::WriteOptions::default())
}

/// Create the symlink atomically, through the disk-I/O seam
/// ([`hjkl_fs::symlink_atomic`]: stage beside the destination, then rename).
///
/// The seam's staging name (`.<file_name>.hjkl-tmp.<pid>`) satisfies what the
/// old `.anvil-tmp` suffix was written for: it is *appended* to the whole file
/// name rather than replacing an extension, so `foo.sh` and `foo.py` never
/// collide on one staging path, and it carries the pid so two concurrent
/// workers cannot pick the same name. It also improves on it — the seam retries
/// a taken staging name instead of `remove_file`-ing it, so a bin that happens
/// to be named like a staging file is never deleted, and the leading dot keeps
/// it out of directory listings.
///
/// The staging link is a sibling of `link_path`, so the rename is always within
/// one directory and can never hit EXDEV — the old `move_file_cross_device`
/// fallback here was unreachable (and, for a symlink, wrong: `fs::copy` follows
/// the link, so it would have replaced the link with a regular copy of its
/// target). `move_dir_cross_device`, which moves the package tree from the
/// cache root to the data root and *can* genuinely cross devices, is untouched.
///
/// On Windows, symlink creation requires elevated privileges or Developer Mode.
/// TODO: On Windows, consider copying the binary instead of symlinking.
pub(super) fn atomic_symlink(link_path: &Path, target: &Path) -> Result<(), InstallError> {
    hjkl_fs::symlink_atomic(link_path, target).map_err(|e| match e.kind() {
        // Keep the public error surface identical: non-unix platforms still
        // report the unsupported-platform case as `Archive`, everything else is
        // `Io`.
        io::ErrorKind::Unsupported => InstallError::Archive(
            "symlinks not supported on this platform; TODO: implement copy fallback".to_string(),
        ),
        _ => InstallError::Io(e),
    })
}

/// Emit `chmod 0755` on Unix; no-op on other platforms.
pub(super) fn make_executable(path: &Path) -> Result<(), InstallError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(path)?.permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(path, perms)?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

/// Shared finishing sequence used by Cargo, Npm, Pip, and GoInstall:
///
/// 1. Atomic symlink `<bin_dir>/<spec.bin>` → `bin_path_in_pkg`.
/// 2. Write `.rev` sidecar with `version` and `sha` (empty sha for these
///    methods).
/// 3. Emit `Done { bin_path }`.
///
/// Returns the absolute path of the binary inside the package directory.
pub(super) fn finalize_install(
    name: &str,
    spec: &ToolSpec,
    bin_path_in_pkg: &Path,
    sha: &str,
    paths: &store::AnvilPaths,
    progress: &dyn Fn(InstallStatus),
) -> Result<PathBuf, InstallError> {
    // Symlink + sidecar are one publish step: a reader that sees the new
    // `.rev` must not still be looking at the previous symlink. Two workers
    // finishing the same tool at once would otherwise interleave them, so hold
    // the same package-dir lock the Github path uses (re-entrant, so the
    // symlink's own staging is safe inside it).
    let pkg_dir = store::package_dir_in(paths, name)?;
    if let Some(parent) = pkg_dir.parent() {
        std::fs::create_dir_all(parent)?;
    }
    hjkl_fs::with_lock_exclusive(&pkg_dir, || {
        Ok(finalize_install_locked(
            name,
            spec,
            bin_path_in_pkg,
            sha,
            paths,
            progress,
        ))
    })?
}

/// The body of [`finalize_install`], run under the package-dir install lock.
fn finalize_install_locked(
    name: &str,
    spec: &ToolSpec,
    bin_path_in_pkg: &Path,
    sha: &str,
    paths: &store::AnvilPaths,
    progress: &dyn Fn(InstallStatus),
) -> Result<PathBuf, InstallError> {
    // 1. Symlink into bin/.
    let bin_dir = store::bin_dir_in(paths);
    std::fs::create_dir_all(&bin_dir)?;
    let link = bin_dir.join(&spec.bin);
    atomic_symlink(&link, bin_path_in_pkg)?;

    // 2. Write .rev sidecar.
    let rev = RevSidecar {
        version: spec.version.clone(),
        sha256: sha.to_string(),
    };
    store::write_rev_in(paths, name, &rev)?;

    // 3. Done.
    let bin_path = bin_path_in_pkg.to_path_buf();
    progress(InstallStatus::Done {
        bin_path: bin_path.clone(),
    });
    Ok(bin_path)
}
