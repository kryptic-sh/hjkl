//! Putting a server's edits into the buffers.

use crate::app::{
    App,
    canon_for_match,
};

use super::EditBasis;
use super::position::wire_position_to_pos;

/// Apply one document's text edits, whose ranges all refer to the text the
/// server holds: the text `view` holds, followed by a newline when
/// `final_newline` is set. `encoding` gives the ranges' units. The buffer is
/// left holding what loading the resulting file would.
pub(super) fn apply_text_edits(
    view: &mut hjkl_buffer::View,
    edits: Vec<lsp_types::TextEdit>,
    encoding: hjkl_lsp::PositionEncoding,
    final_newline: bool,
) {
    use hjkl_engine::{
        BufferEdit,
        Pos,
    };

    let rope = view.rope();
    let last_row = rope.len_lines().saturating_sub(1);
    let ended_in_lf = rope.len_chars() > 0 && rope.char(rope.len_chars() - 1) == '\n';
    // A position on the row after the final newline needs that newline in the
    // buffer while the edits apply. A `\r` before it makes the two one break,
    // so the empty row the buffer has after the `\r` is that row.
    let ends_in_cr = rope.len_chars() > 0 && rope.char(rope.len_chars() - 1) == '\r';
    let text_rows = if ends_in_cr {
        last_row
    } else {
        rope.len_lines()
    };
    let added_newline = final_newline
        && edits
            .iter()
            .any(|te| te.range.start.line.max(te.range.end.line) as usize >= text_rows);
    if added_newline {
        let col = hjkl_buffer::rope_line_str(&rope, last_row).chars().count();
        BufferEdit::insert_at(view, Pos::new(last_row as u32, col as u32), "\n");
    }

    // Resolve every range before the first edit: a column past the end of its
    // line means the line's end as the server saw it.
    let rope = view.rope();
    let resolve =
        |p: lsp_types::Position| wire_position_to_pos(&rope, p.line, p.character, encoding);
    let mut resolved: Vec<(std::ops::Range<Pos>, String)> = edits
        .into_iter()
        .map(|te| {
            let start = resolve(te.range.start);
            // An inverted range inserts at its start.
            let end = resolve(te.range.end).max(start);
            (start..end, te.new_text)
        })
        .collect();

    // Latest end first, so that no edit moves a position still to be used, and
    // latest start first among equal ends, so that an insert goes in before the
    // replacement ending where it stands. The sort is stable: reversing first
    // applies edits with the same range last-first, which leaves their texts in
    // array order, as the LSP specification asks of inserts at one position.
    resolved.reverse();
    resolved.sort_by_key(|(range, _)| std::cmp::Reverse((range.end, range.start)));
    for (range, new_text) in resolved {
        BufferEdit::replace_range(view, range, &new_text);
    }

    // Loading a file drops its final newline. Drop the one added above, or,
    // where the server's text had none, one the edits have left at its end. A
    // newline that was never added is still outside the buffer.
    if added_newline || (!final_newline && !ended_in_lf) {
        let rope = view.rope();
        if rope.len_chars() > 0 && rope.char(rope.len_chars() - 1) == '\n' {
            let rows = rope.len_lines();
            let col = hjkl_buffer::rope_line_str(&rope, rows - 2).chars().count();
            let from = Pos::new(rows as u32 - 2, col as u32);
            BufferEdit::delete_range(view, from..Pos::new(rows as u32 - 1, 0));
        }
    }
}

/// The text edits of one entry of a `WorkspaceEdit`.
struct DocumentEdit {
    url: url::Url,
    /// The document version the server made them for, if it named one.
    version: Option<i32>,
    edits: Vec<lsp_types::TextEdit>,
}

impl DocumentEdit {
    /// # Errors
    ///
    /// A URI that does not parse.
    fn new(tde: lsp_types::TextDocumentEdit) -> Result<Self, String> {
        Ok(Self {
            url: url::Url::parse(tde.text_document.uri.as_str())
                .map_err(|e| format!("bad URI: {e}"))?,
            version: tde.text_document.version,
            edits: tde
                .edits
                .into_iter()
                .map(|e| match e {
                    lsp_types::OneOf::Left(te) => te,
                    lsp_types::OneOf::Right(annotated) => annotated.text_edit,
                })
                .collect(),
        })
    }
}

/// The text edits `edit` carries, one entry for each time it names a document,
/// in its order.
///
/// # Errors
///
/// A URI that does not parse, or something the editor does not support: a
/// change that needs confirmation, or creating, renaming or deleting a file.
fn document_edits(edit: lsp_types::WorkspaceEdit) -> Result<Vec<DocumentEdit>, String> {
    // An annotated edit parses as a plain one, so the annotations are the only
    // sign of it.
    if edit
        .change_annotations
        .iter()
        .flat_map(|annotations| annotations.values())
        .any(|annotation| annotation.needs_confirmation == Some(true))
    {
        return Err("changes that need confirmation are not supported, edit not applied".into());
    }

    if let Some(doc_changes) = edit.document_changes {
        match doc_changes {
            lsp_types::DocumentChanges::Edits(edits) => {
                edits.into_iter().map(DocumentEdit::new).collect()
            }
            lsp_types::DocumentChanges::Operations(ops) => ops
                .into_iter()
                .map(|op| match op {
                    lsp_types::DocumentChangeOperation::Edit(tde) => DocumentEdit::new(tde),
                    lsp_types::DocumentChangeOperation::Op(_) => Err(
                        "creating, renaming and deleting files is not supported, edit not applied"
                            .into(),
                    ),
                })
                .collect(),
        }
    } else {
        edit.changes
            .into_iter()
            .flatten()
            .map(|(uri, edits)| {
                url::Url::parse(uri.as_str())
                    .map(|url| DocumentEdit {
                        url,
                        version: None,
                        edits,
                    })
                    .map_err(|e| format!("bad URI: {e}"))
            })
            .collect()
    }
}

/// The edits of one document: its URL, the path it names if it names a
/// file, and every edit aimed at it with the versions they were made for.
struct FileEdits {
    url: url::Url,
    path: Option<std::path::PathBuf>,
    versions: Vec<i32>,
    edits: Vec<lsp_types::TextEdit>,
}

/// One file's edits and the slot that takes them.
struct Target {
    slot_idx: usize,
    /// The slot was opened for these edits.
    opened: bool,
    path: std::path::PathBuf,
    edits: Vec<lsp_types::TextEdit>,
}

/// Join the entries that `key_of` says are for one buffer, in the order of their
/// first appearance.
fn merge_by_file<K: PartialEq>(
    file_edits: Vec<DocumentEdit>,
    key_of: impl Fn(&std::path::Path) -> K,
) -> Vec<FileEdits> {
    // Merge entries that name the SAME file before applying anything.
    // `documentChanges` is a JSON array and the spec lets a server emit
    // several `TextDocumentEdit`s for one document, every one with ranges
    // computed against the ORIGINAL document. `apply_text_edits` keeps
    // applied edits from shifting queued ones only within one call, so
    // applying a second entry on its own would land at stale offsets and
    // silently corrupt the buffer. Concatenating a file's entries puts all
    // of its edits in one call. Keep the entries in their order: it
    // decides the order of the texts that inserts at one position leave.
    //
    // Group on what `key_of` makes of the path, not on the raw URL string: two
    // spellings (percent-encoding, `..` segments, symlinks) can name one
    // buffer. A URL that resolves to no path can't be compared this way, so
    // each such entry stays its own group and still hits the `non-file URI`
    // error of `edit_targets` with its own URL. First-appearance order is
    // preserved (no sort by path) so application order stays deterministic.
    let mut merged: Vec<(Option<K>, FileEdits)> = Vec::new();
    for DocumentEdit {
        url,
        version,
        edits,
    } in file_edits
    {
        let path = hjkl_lsp::uri::to_path(&url);
        let key = path.as_deref().map(&key_of);
        let existing = key.as_ref().and_then(|key| {
            merged
                .iter_mut()
                .find(|(other, _)| other.as_ref() == Some(key))
        });
        match existing {
            Some((_, file)) => {
                file.versions.extend(version);
                file.edits.extend(edits);
            }
            None => merged.push((
                key,
                FileEdits {
                    url,
                    path,
                    versions: version.into_iter().collect(),
                    edits,
                },
            )),
        }
    }
    merged.into_iter().map(|(_, file)| file).collect()
}

/// The most symlinks [`destination`] follows to a file that does not exist.
const LINK_HOPS_MAX: usize = 40;

/// Where `path` leads, whether or not there is a file there yet.
fn destination(path: &std::path::Path) -> std::path::PathBuf {
    let mut path = hjkl_fs::canonicalize_nearest(path);
    // A link to a missing file is left as it is named, but writing to it
    // creates its target.
    for _ in 0..LINK_HOPS_MAX {
        let Ok(to) = std::fs::read_link(&path) else {
            break;
        };
        path = hjkl_fs::canonicalize_nearest(&path.with_file_name(to));
    }
    path
}

/// Whether `tp` lies in one of `workspace_roots` once the symlinks of both are
/// resolved.
fn is_in_a_root(tp: &std::path::Path, workspace_roots: &[std::path::PathBuf]) -> bool {
    let target = destination(tp);
    workspace_roots
        .iter()
        .any(|root| target.starts_with(hjkl_fs::canonicalize_nearest(root)))
}

impl App {
    // ── WorkspaceEdit application ─────────────────────────────────────────

    /// The E21 refusal for editing slot `idx`, or `None` when it may be
    /// edited: `'modifiable'` is off, or a window showing the slot is in the
    /// read-only blame view. The focused slot reads its live editor's
    /// `modifiable`; another slot reads its settings template, which `:set`
    /// keeps in step. The blame overlay is per window, so any window showing
    /// the slot refuses, not just the focused one.
    pub(crate) fn slot_unmodifiable_reason(&self, idx: usize) -> Option<&'static str> {
        let modifiable = if idx == self.focused_slot_idx() {
            self.active_editor().is_modifiable()
        } else {
            self.slots[idx].settings().modifiable
        };
        if !modifiable {
            return Some(hjkl_engine::E21_NOMODIFIABLE);
        }
        self.windows_for_slot(idx)
            .into_iter()
            .any(|wid| self.window_editor(wid).view_mode() == hjkl_engine::ViewMode::Blame)
            .then_some(hjkl_engine::E21_BLAME_VIEW)
    }

    /// Apply a `WorkspaceEdit` to the open slots (and open new ones as needed).
    /// Returns the count of files changed on success, or an error string. An
    /// edit that fails changes no buffer.
    ///
    /// `basis` is that of the request `edit` answers. Every `TextEdit.range`
    /// in the edit is in that ONE server's wire units, regardless of which
    /// file (and thus which server's own attached document) each edit
    /// targets, so its one encoding is correct for the whole call (audit R2,
    /// UTF-16 fix).
    pub(crate) fn apply_workspace_edit(
        &mut self,
        edit: lsp_types::WorkspaceEdit,
        basis: &EditBasis,
    ) -> Result<usize, String> {
        let result = self.apply_workspace_edit_inner(edit, basis);
        // Settle every slot the edit touched, and those it opened even when it
        // was then refused.
        self.settle();
        result
    }

    fn apply_workspace_edit_inner(
        &mut self,
        edit: lsp_types::WorkspaceEdit,
        basis: &EditBasis,
    ) -> Result<usize, String> {
        // The buffer an entry goes to: a `link` and its target open in two
        // buffers stay two, while both names of one open file go to it.
        let mut file_edits = merge_by_file(document_edits(edit)?, |path| {
            match self.slot_for_path(path, basis.requester) {
                Some(idx) => (Some(idx), None),
                None => (None, Some(canon_for_match(path))),
            }
        });
        // A file with no edits is not changed: neither opened nor counted.
        file_edits.retain(|file| !file.edits.is_empty());
        // Nothing after this fails, so an edit is applied whole or not at all.
        let targets = self.edit_targets(file_edits, basis)?;

        let workspace_roots = self.lsp_workspace_roots();
        let mut out_of_root: Vec<std::path::PathBuf> = Vec::new();

        // DISTINCT files, not entries — the caller reports this to the user as
        // "{count} files changed", and a server that split one file across two
        // `TextDocumentEdit`s must not inflate it.
        let count = targets.len();
        for Target {
            slot_idx,
            opened,
            path,
            edits,
        } in targets
        {
            // A server may direct edits at files OUTSIDE every workspace root
            // (e.g. `~/.bashrc`). Still apply them — buffers are not saved
            // automatically and legitimate multi-root / out-of-tree setups
            // exist — but record the path so the user gets a visible warning
            // before a hurried `:w` / `:wa` persists them.
            if !is_in_a_root(&path, &workspace_roots) {
                out_of_root.push(path);
            }
            self.apply_to_slot(slot_idx, opened, edits, basis.encoding);
        }

        self.warn_out_of_root(&out_of_root);

        Ok(count)
    }

    /// Find or open the slot of every file and check that each can take its
    /// edits. Buffers already open are checked before any file is opened.
    ///
    /// # Errors
    ///
    /// A URI that names no file, a file that cannot be opened, or a slot that
    /// refuses its edits.
    fn edit_targets(
        &mut self,
        file_edits: Vec<FileEdits>,
        basis: &EditBasis,
    ) -> Result<Vec<Target>, String> {
        let files = file_edits
            .into_iter()
            .map(|file| match file.path {
                Some(path) => Ok((path, file.versions, file.edits)),
                None => Err(format!("non-file URI: {}", file.url)),
            })
            .collect::<Result<Vec<_>, String>>()?;
        for (path, versions, edits) in &files {
            if let Some(idx) = self.slot_for_path(path, basis.requester) {
                self.check_edit_target(idx, false, versions, edits, basis)?;
            }
        }
        let mut targets = Vec::with_capacity(files.len());
        for (path, versions, edits) in files {
            let (slot_idx, opened) = self.slot_for_edit(&path, basis.requester)?;
            if opened {
                self.check_edit_target(slot_idx, true, &versions, &edits, basis)?;
            }
            targets.push(Target {
                slot_idx,
                opened,
                path,
                edits,
            });
        }
        Ok(targets)
    }

    /// The directories a workspace edit is expected to stay within.
    fn lsp_workspace_roots(&self) -> Vec<std::path::PathBuf> {
        // Active LSP workspace roots, for the out-of-root warning.
        // When no server is tracked yet (`lsp_state` empty) fall back to the
        // process cwd so the containment check still means something.
        if self.lsp_state.is_empty() {
            std::env::current_dir().ok().into_iter().collect()
        } else {
            self.lsp_state.keys().map(|k| k.root.clone()).collect()
        }
    }

    /// The slot that holds `tp`, opening one when none does, and whether it
    /// was opened now.
    ///
    /// # Errors
    ///
    /// The file cannot be opened.
    fn slot_for_edit(
        &mut self,
        tp: &std::path::Path,
        requester: Option<hjkl_lsp::BufferId>,
    ) -> Result<(usize, bool), String> {
        match self.slot_for_path(tp, requester) {
            Some(idx) => Ok((idx, false)),
            None => {
                let idx = self.open_new_slot(tp.to_path_buf())?;
                self.check_and_arm_opened_slot(idx);
                Ok((idx, true))
            }
        }
    }

    /// Apply one document's `edits` to slot `slot_idx`, which
    /// [`Self::check_edit_target`] has passed, as one undo step. `opened` says
    /// the slot was opened for this edit.
    fn apply_to_slot(
        &mut self,
        slot_idx: usize,
        opened: bool,
        edits: Vec<lsp_types::TextEdit>,
        encoding: hjkl_lsp::PositionEncoding,
    ) {
        // A file opened just now was read from the disk by the server,
        // before its `didOpen` reached it.
        let final_newline = if opened {
            self.slots[slot_idx].eol.newline_on_disk
        } else {
            self.lsp_server_has_final_newline(slot_idx)
        };
        // One undo step per touched slot for the whole batch.
        self.push_undo_for_slot(slot_idx);

        // This runs ONCE over every edit aimed at this file (merged by
        // `merge_by_file`), which is what makes the ordering hold across
        // entry boundaries too.
        apply_text_edits(
            self.slots[slot_idx].buffer_mut(),
            edits,
            encoding,
            final_newline,
        );
        // The edits bump `dirty_gen` only. Record them as a
        // content reset + dirty so settle resets the syntax tree, tells
        // the LSP (full sync) and clears `[New File]` for every touched
        // slot, focused or not.
        let view = self.slots[slot_idx].buffer_mut();
        view.set_pending_content_reset(true);
        view.mark_content_dirty();
    }

    /// Warn about the files an edit reached outside the workspace roots, if any.
    fn warn_out_of_root(&mut self, out_of_root: &[std::path::PathBuf]) {
        if !out_of_root.is_empty() {
            let names = out_of_root
                .iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join(", ");
            self.bus.warn(format!(
                "LSP: workspace edit modified file(s) OUTSIDE the workspace root: {names} — review before saving"
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    /// A `WorkspaceEdit` targeting a file OUTSIDE every active LSP workspace
    /// root must still apply (buffers are never auto-saved, and multi-root /
    /// out-of-tree setups are legitimate) but must push a visible WARN toast
    /// naming the out-of-root file so the user is alerted before `:w`.
    #[test]
    #[allow(clippy::mutable_key_type)] // lsp_types::Uri interns via Cell internally
    fn workspace_edit_outside_root_warns() {
        use std::str::FromStr;

        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let victim = outside.path().join("victim.txt");
        std::fs::write(&victim, "hello\n").unwrap();

        let mut app = super::App::new(None, false, None, None).unwrap();
        // Pretend a server is running rooted at `root`.
        app.lsp_state.insert(
            hjkl_lsp::ServerKey {
                language: "rust".into(),
                root: root.path().to_path_buf(),
            },
            crate::app::LspServerInfo {
                initialized: true,
                capabilities: serde_json::Value::Null,
            },
        );

        let url = hjkl_lsp::uri::from_path(&victim).unwrap();
        let uri = lsp_types::Uri::from_str(url.as_str()).unwrap();
        let te = lsp_types::TextEdit {
            range: lsp_types::Range::new(
                lsp_types::Position::new(0, 0),
                lsp_types::Position::new(0, 5),
            ),
            new_text: "howdy".into(),
        };
        let mut changes = std::collections::HashMap::new();
        changes.insert(uri, vec![te]);
        let edit = lsp_types::WorkspaceEdit {
            changes: Some(changes),
            ..Default::default()
        };

        let applied = app
            .apply_workspace_edit(edit, &hjkl_lsp::PositionEncoding::Utf8.into())
            .unwrap();
        assert_eq!(applied, 1, "the out-of-root edit must still be applied");

        let warned = app
            .bus
            .history()
            .any(|h| h.severity == hjkl_holler::Severity::Warn && h.body.contains("victim.txt"));
        assert!(warned, "expected a WARN toast naming the out-of-root file");
    }
}
