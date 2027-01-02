//! Filesystem steps of the explorer that never replace or empty what exists.

use std::borrow::Cow;
use std::io;
use std::path::{
    Path,
    PathBuf,
};
use std::sync::atomic::{
    AtomicU64,
    Ordering,
};

use hjkl_app::trash::TrashRoot;

use super::apply::{
    is_same_file,
    move_entry,
};

/// The most of an entry's name that goes into its trash slot's name, which
/// leaves room for the suffixes within the usual 255 bytes.
const SLOT_NAME_MAX_BYTES: usize = 200;

/// The refusal every explorer step gives for a destination that is taken.
pub(super) fn destination_exists() -> io::Error {
    io::Error::new(
        io::ErrorKind::AlreadyExists,
        "destination exists — refusing to overwrite",
    )
}

/// Word an [`io::ErrorKind::AlreadyExists`] as [`destination_exists`].
fn refusal(e: io::Error) -> io::Error {
    if e.kind() == io::ErrorKind::AlreadyExists {
        destination_exists()
    } else {
        e
    }
}

/// Create an empty file at `path`, which nothing may occupy, a dangling
/// symlink included. The check and the creation are one step (`O_EXCL`).
pub(super) fn create_empty_file(path: &Path) -> io::Result<()> {
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map(drop)
        .map_err(refusal)
}

/// Create the directory `path`, which nothing may occupy. Its parent must
/// exist.
pub(super) fn create_new_dir(path: &Path) -> io::Result<()> {
    std::fs::create_dir(path).map_err(refusal)
}

/// True for a directory itself, not for a symlink to one.
pub(super) fn is_real_dir(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|meta| meta.is_dir())
}

/// Reserve a trash slot for `path` whose name this process never gives out
/// again. The entry can then be restored and moved back into it any number of
/// times, and no journal step finds another entry there.
fn reserve_slot(root: &TrashRoot, path: &Path) -> io::Result<PathBuf> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let name = path
        .file_name()
        .map_or_else(|| Cow::from("unnamed"), |n| n.to_string_lossy());
    let mut end = name.len().min(SLOT_NAME_MAX_BYTES);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    let slot = format!(
        "{}.{}-{}",
        &name[..end],
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    hjkl_app::trash::trash_path_in(root, Path::new(&slot), is_real_dir(path))
}

/// Move `path` into a trash slot of its own and return the slot.
pub(super) fn trash_entry(root: &TrashRoot, path: &Path) -> io::Result<PathBuf> {
    let slot = reserve_slot(root, path)?;
    // The trash can be on another filesystem than `path`; the seam is what
    // keeps the entry from being lost when it is.
    hjkl_app::trash::move_to_trash(path, &slot)?;
    Ok(slot)
}

/// Move `src` to `dst` for an undo or redo, making the parents of `dst` that
/// have gone since. Nothing is made when `src` is not there to be moved.
pub(super) fn move_back(src: &Path, dst: &Path) -> io::Result<()> {
    src.symlink_metadata()?;
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent)?;
    }
    move_no_replace(src, dst)
}

/// True when `dst` is `src` in another letter case on a filesystem that ignores
/// case: `dst` then "exists" only because it is `src` itself. Symlinks are not
/// followed, so a link and its target are never taken for one entry.
pub(super) fn is_case_change(src: &Path, dst: &Path) -> bool {
    let (Some(parent), Some(new), Some(old)) = (dst.parent(), dst.file_name(), src.file_name())
    else {
        return false;
    };
    // The names first: the rest asks the file system.
    new != old
        && new.to_string_lossy().to_lowercase() == old.to_string_lossy().to_lowercase()
        && src
            .parent()
            .is_some_and(|p| p == parent || is_same_file(p, parent))
        && dst.symlink_metadata().is_ok()
        // No entry is listed under the new spelling, so it names `src`.
        && std::fs::read_dir(parent).is_ok_and(|mut entries| {
            entries.all(|entry| entry.is_ok_and(|entry| entry.file_name() != new))
        })
}

/// True when `other` is `path` in other letter case, in every part that differs,
/// on a file system that ignores it there.
pub(super) fn names_in_other_case(path: &Path, other: &Path) -> bool {
    let mut dir = PathBuf::new();
    path != other
        && path.components().count() == other.components().count()
        && path.components().zip(other.components()).all(|(a, b)| {
            let here = dir.join(a);
            let same = a == b || is_case_change(&here, &dir.join(b));
            dir = here;
            same
        })
}

/// Move `src` to `dst`, refusing a `dst` that is taken.
///
/// On Linux and macOS one `rename` does both the check and the move. On other
/// platforms, on a filesystem without such a rename and across filesystems,
/// `dst` is checked before [`move_entry`], and something created there in
/// between is replaced. That window is small for a rename, but across
/// filesystems it lasts as long as the copy.
pub(super) fn move_no_replace(src: &Path, dst: &Path) -> io::Result<()> {
    if is_case_change(src, dst) {
        return move_entry(src, dst);
    }
    match rename_no_replace(src, dst) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(destination_exists()),
        // The ways to say "not like this" differ between systems and
        // filesystems; `move_entry` reports any error that is not about that.
        Err(_) => {
            if dst.symlink_metadata().is_ok() {
                return Err(destination_exists());
            }
            move_entry(src, dst)
        }
    }
}

/// `rename` that fails with [`io::ErrorKind::AlreadyExists`] instead of
/// replacing `dst`.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn rename_no_replace(src: &Path, dst: &Path) -> io::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let src_c = CString::new(src.as_os_str().as_bytes())?;
    let dst_c = CString::new(dst.as_os_str().as_bytes())?;
    // The system call, not glibc's wrapper, which musl does not always have.
    // SAFETY: both pointers are NUL-terminated strings that outlive the call.
    #[cfg(target_os = "linux")]
    let status = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            src_c.as_ptr(),
            libc::AT_FDCWD,
            dst_c.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    // SAFETY: both pointers are NUL-terminated strings that outlive the call.
    #[cfg(target_os = "macos")]
    let status = unsafe { libc::renamex_np(src_c.as_ptr(), dst_c.as_ptr(), libc::RENAME_EXCL) };
    if status != 0 {
        return Err(io::Error::last_os_error());
    }
    // Make the move durable, as `move_entry` does. Best-effort.
    let (new, old) = (dst.parent(), src.parent());
    for dir in [new, old.filter(|_| old != new)].into_iter().flatten() {
        let _ = std::fs::File::open(dir).and_then(|dir| dir.sync_all());
    }
    Ok(())
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn rename_no_replace(_src: &Path, _dst: &Path) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}
