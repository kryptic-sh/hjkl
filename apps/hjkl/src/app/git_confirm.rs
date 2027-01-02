//! The y/n question asked before a git action that loses changes.

use std::path::PathBuf;

use ttyr::event::{
    KeyCode,
    KeyEvent,
};

use crate::app::App;

/// The action waiting for its answer.
pub enum GitConfirm {
    /// Discard the worktree changes under this absolute path (explorer `gr`).
    Discard(PathBuf),
    /// Drop the stash whose commit is `oid` (Alt+D in the stash picker).
    DropStash { oid: git2::Oid, message: String },
}

impl GitConfirm {
    /// The question the status line shows.
    pub(crate) fn prompt(&self) -> String {
        match self {
            Self::Discard(path) => {
                let name = path.file_name().map_or_else(
                    || path.to_string_lossy().into_owned(),
                    |n| n.to_string_lossy().into_owned(),
                );
                format!("Discard changes to {name}? (y/n)")
            }
            // The message goes last: a narrow status line cuts it, not the keys.
            Self::DropStash { message, .. } => format!("Drop stash? (y/n) {message}"),
        }
    }
}

impl App {
    /// Route a key while a [`GitConfirm`] is pending. `y` does it. A discard
    /// is cancelled by `n` or Esc and ignores other keys; a stash drop is
    /// cancelled by any other key.
    pub(crate) fn handle_git_confirm_key(&mut self, key: &KeyEvent) {
        let Some(confirm) = self.git_confirm.take() else {
            return;
        };
        match (key.key, confirm) {
            (KeyCode::Char('y' | 'Y'), GitConfirm::Discard(path)) => {
                self.explorer_commit_git_discard(path);
            }
            (KeyCode::Char('y' | 'Y'), GitConfirm::DropStash { oid, .. }) => {
                self.do_stash_drop(oid);
            }
            (KeyCode::Char('n' | 'N') | KeyCode::Esc, GitConfirm::Discard(_))
            | (_, GitConfirm::DropStash { .. }) => {}
            (_, confirm @ GitConfirm::Discard(_)) => self.git_confirm = Some(confirm),
        }
    }
}
