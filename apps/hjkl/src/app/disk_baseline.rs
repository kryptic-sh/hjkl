//! What was last seen of a buffer's file on disk.

use std::fs::Metadata;
use std::io;
use std::path::{
    Path,
    PathBuf,
};
use std::time::SystemTime;

use super::explorer::reconcile::is_same_file;

/// A file as it was when last read or written, under the name it was read for.
///
/// A buffer whose name is no longer that one has nothing recorded about its
/// file, however the name changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskBaseline {
    path: PathBuf,
    mtime: Option<SystemTime>,
    len: u64,
}

/// The file on disk now, against a [`DiskBaseline`].
#[derive(Debug, PartialEq, Eq)]
pub enum OnDisk {
    Unchanged,
    /// Not what was recorded; carries what is there now.
    Changed(DiskBaseline),
    /// A file is there and nothing is recorded for the name; carries it.
    Appeared(DiskBaseline),
    /// No file is there, whether or not there ever was one.
    Deleted,
}

impl DiskBaseline {
    fn of(name: &Path, meta: &Metadata) -> Self {
        Self {
            path: name.to_owned(),
            mtime: meta.modified().ok(),
            len: meta.len(),
        }
    }

    /// Record the file of the buffer named `name`, reached through `at`.
    pub(crate) fn record(name: &Path, at: &Path) -> Option<Self> {
        std::fs::metadata(at).ok().map(|m| Self::of(name, &m))
    }

    /// Compare the file at `at`, for the buffer named `name`, with `recorded`.
    ///
    /// # Errors
    ///
    /// When the file cannot be looked at for another reason than being gone.
    pub(crate) fn compare(recorded: Option<&Self>, name: &Path, at: &Path) -> io::Result<OnDisk> {
        let meta = match std::fs::metadata(at) {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(OnDisk::Deleted),
            Err(e) => return Err(e),
        };
        let now = Self::of(name, &meta);
        Ok(match recorded {
            Some(was) if was.path == name || is_same_file(&was.path, name) => {
                if (was.mtime, was.len) == (now.mtime, now.len) {
                    OnDisk::Unchanged
                } else {
                    OnDisk::Changed(now)
                }
            }
            _ => OnDisk::Appeared(now),
        })
    }

    /// Follow the file to `name`, without looking at it again: a rename keeps
    /// what was recorded, and looking would hide a change nobody had noticed.
    pub(crate) fn renamed_to(&mut self, name: &Path) {
        name.clone_into(&mut self.path);
    }

    pub(crate) fn mtime(&self) -> Option<SystemTime> {
        self.mtime
    }

    pub(crate) fn len(&self) -> u64 {
        self.len
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_says_nothing_about_another_name() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        std::fs::write(&a, "x").unwrap();
        std::fs::copy(&a, &b).unwrap();
        let recorded = DiskBaseline::record(&a, &a);

        let compared = |name: &Path| DiskBaseline::compare(recorded.as_ref(), name, name).unwrap();

        assert_eq!(compared(&a), OnDisk::Unchanged);
        assert!(matches!(compared(&b), OnDisk::Appeared(_)));
        std::fs::remove_file(&a).unwrap();
        assert_eq!(compared(&a), OnDisk::Deleted);
    }
}
