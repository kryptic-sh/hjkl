//! The clipboard of a test build's [`TuiHost`](super::TuiHost): in memory, one
//! per host, so no test reaches the desktop's clipboard or the terminal.

use std::sync::{
    Mutex,
    MutexGuard,
};

use hjkl_clipboard::{
    Backend,
    BackendKind,
    Capabilities,
    Clipboard,
    ClipboardError,
    MimeType,
    Selection,
};

/// Unlike `hjkl_clipboard`'s `MockBackend`, a `get` returns what was last
/// `set`, and a write replaces the whole selection.
///
/// Unlike the desktop's, it is not shared: every window has a host of its own,
/// so text written in one window cannot be read in another.
#[derive(Default)]
struct MemoryClipboard {
    held: Mutex<Vec<(Selection, MimeType, Vec<u8>)>>,
}

impl MemoryClipboard {
    fn held(&self) -> MutexGuard<'_, Vec<(Selection, MimeType, Vec<u8>)>> {
        self.held
            .lock()
            .expect("nothing panics while holding the lock")
    }
}

impl Backend for MemoryClipboard {
    fn kind(&self) -> BackendKind {
        BackendKind::Mock
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities::WRITE
            | Capabilities::READ
            | Capabilities::CLEAR
            | Capabilities::AVAILABLE
            | Capabilities::PRIMARY
    }

    fn set(&self, sel: Selection, mime: MimeType, bytes: &[u8]) -> Result<(), ClipboardError> {
        let mut held = self.held();
        held.retain(|(s, ..)| *s != sel);
        held.push((sel, mime, bytes.to_vec()));
        Ok(())
    }

    fn get(&self, sel: Selection, mime: MimeType) -> Result<Vec<u8>, ClipboardError> {
        self.held()
            .iter()
            .find(|(s, m, _)| *s == sel && *m == mime)
            .map(|(.., bytes)| bytes.clone())
            .ok_or(ClipboardError::UnsupportedMime)
    }

    fn clear(&self, sel: Selection) -> Result<(), ClipboardError> {
        self.held().retain(|(s, ..)| *s != sel);
        Ok(())
    }

    fn available(&self, sel: Selection) -> Result<Vec<MimeType>, ClipboardError> {
        Ok(self
            .held()
            .iter()
            .filter(|(s, ..)| *s == sel)
            .map(|(_, mime, _)| mime.clone())
            .collect())
    }
}

/// An empty in-memory clipboard.
pub(super) fn open() -> Clipboard {
    Clipboard::with_backend(Box::new(MemoryClipboard::default()))
}

#[cfg(test)]
mod tests {
    use super::super::TuiHost;
    use hjkl_clipboard::BackendKind;
    use hjkl_engine::Host;

    #[test]
    fn a_test_host_keeps_its_clipboard_in_memory_and_to_itself() {
        let mut first = TuiHost::new();
        let mut second = TuiHost::new();
        // Before any write, so that a failure leaves the desktop alone.
        for host in [&first, &second] {
            let kind = host.clipboard().map(hjkl_clipboard::Clipboard::kind);
            assert_eq!(kind, Some(BackendKind::Mock));
        }

        assert_eq!(first.read_clipboard(), None);
        first.write_clipboard("yanked".into());
        assert_eq!(first.read_clipboard().as_deref(), Some("yanked"));
        assert_eq!(second.read_clipboard(), None);
        second.write_clipboard("other".into());
        assert_eq!(first.read_clipboard().as_deref(), Some("yanked"));
    }
}
