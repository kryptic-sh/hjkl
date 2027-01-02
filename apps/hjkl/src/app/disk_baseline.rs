//! What was last seen of a buffer's file on disk.

use std::fs::Metadata;
use std::io;
use std::path::{
    Path,
    PathBuf,
};
use std::time::SystemTime;

use super::explorer::apply::is_same_file;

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

    /// Read the file at `at`, for the buffer named `name`, with `read`, and
    /// record it.
    ///
    /// A regular file is looked at before the read: a write by another program
    /// in between then shows as a change, where a look afterwards would hide
    /// it. Anything else, such as a FIFO, is looked at after: its writer moves
    /// the modification time while it is read, so an earlier look would show a
    /// change, and the reload that follows would wait for a writer that is
    /// gone. Where the first look finds nothing, nothing is recorded, so a file
    /// made in between shows as one that appeared.
    ///
    /// # Errors
    ///
    /// What `read` returns.
    pub(crate) fn record_and_read(
        name: &Path,
        at: &Path,
        read: impl FnOnce(&Path) -> io::Result<String>,
    ) -> io::Result<(String, Option<Self>)> {
        let recorded = match std::fs::metadata(at) {
            Ok(meta) if meta.is_file() => Some(Self::of(name, &meta)),
            Ok(_) => {
                let content = read(at)?;
                return Ok((content, Self::record(name, at)));
            }
            Err(_) => None,
        };
        Ok((read(at)?, recorded))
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

    #[test]
    fn a_write_after_the_look_shows_as_a_change() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a");
        std::fs::write(&a, "old").unwrap();

        let (content, recorded) = DiskBaseline::record_and_read(&a, &a, |at| {
            let content = std::fs::read_to_string(at)?;
            std::fs::write(at, "written by another")?;
            Ok(content)
        })
        .unwrap();

        assert_eq!(content, "old");
        let now = DiskBaseline::compare(recorded.as_ref(), &a, &a).unwrap();
        assert!(matches!(now, OnDisk::Changed(_)), "{now:?}");
    }

    #[test]
    fn a_file_made_after_the_look_is_one_that_appeared() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a");

        let (content, recorded) = DiskBaseline::record_and_read(&a, &a, |at| {
            std::fs::write(at, "new")?;
            std::fs::read_to_string(at)
        })
        .unwrap();

        assert_eq!(content, "new");
        let now = DiskBaseline::compare(recorded.as_ref(), &a, &a).unwrap();
        assert!(matches!(now, OnDisk::Appeared(_)), "{now:?}");
    }

    #[cfg(unix)]
    #[test]
    fn a_fifo_is_recorded_after_its_content_is_read() {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        use std::sync::mpsc;
        use std::time::Duration;

        let dir = tempfile::tempdir().unwrap();
        let pipe = dir.path().join("pipe");
        let c_pipe = CString::new(pipe.as_os_str().as_bytes()).unwrap();
        // SAFETY: `c_pipe` is a NUL-terminated path that outlives the call.
        assert_eq!(unsafe { libc::mkfifo(c_pipe.as_ptr(), 0o600) }, 0);
        // An old time, so the writer's write moves it whatever the clock's step.
        let epoch = [libc::timeval {
            tv_sec: 0,
            tv_usec: 0,
        }; 2];
        // SAFETY: `c_pipe` as above, and `epoch` holds the two times read.
        assert_eq!(unsafe { libc::utimes(c_pipe.as_ptr(), epoch.as_ptr()) }, 0);

        let writer = std::thread::spawn({
            let pipe = pipe.clone();
            move || std::fs::write(pipe, "from the writer")
        });
        let (done, result) = mpsc::channel();
        std::thread::spawn({
            let pipe = pipe.clone();
            move || {
                done.send(DiskBaseline::record_and_read(&pipe, &pipe, |at| {
                    std::fs::read_to_string(at)
                }))
            }
        });
        let (content, recorded) = result
            .recv_timeout(Duration::from_secs(30))
            .expect("reading the fifo hung")
            .unwrap();
        writer.join().unwrap().unwrap();

        assert_eq!(content, "from the writer");
        let now = DiskBaseline::compare(recorded.as_ref(), &pipe, &pipe).unwrap();
        assert_eq!(now, OnDisk::Unchanged);
    }
}
