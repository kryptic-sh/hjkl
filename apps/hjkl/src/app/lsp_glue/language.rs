//! What language a buffer is in.

use crate::app::App;

/// Extensions whose LSP language id differs from the tree-sitter grammar name
/// the bonsai manifest resolves them to. Everything else goes through the
/// registry ([`language_id_for_ext`]) — the two vocabularies agree for the
/// overwhelming majority of languages.
///
/// - `tsx` / `jsx`: tree-sitter ships separate `tsx` / `jsx` grammars, but
///   tsserver speaks `typescript` / `javascript` (and that's the key users
///   write in `[lsp.servers.*]`).
/// - `h`: the manifest routes `.h` to the `cpp` grammar (the superset parses
///   both), but a C header should attach to the `c` server.
fn language_id_override(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "tsx" => "typescript",
        "jsx" => "javascript",
        "h" => "c",
        _ => return None,
    })
}

/// File extension → LSP language id, resolved through the hjkl-lang registry
/// (the bonsai manifest) with a small override table layered on top.
///
/// Using the registry — the same source of truth that drives syntax
/// highlighting and commentstrings — means a language added to the manifest
/// can attach an LSP server as soon as one is configured for it, instead of
/// silently getting highlighting only because a hand-maintained table in this
/// file never heard of it.
pub(in crate::app) fn language_id_for_ext(
    directory: &hjkl_lang::LanguageDirectory,
    ext: &str,
) -> Option<String> {
    if let Some(id) = language_id_override(ext) {
        return Some(id.to_string());
    }
    directory.name_for_ext(ext)
}

/// Language-name → LSP language id — the name counterpart of
/// [`language_id_for_ext`]. The tree-sitter grammar name and the LSP id agree
/// for almost every language; the exceptions mirror the extension overrides:
/// `tsx` → `typescript`, `jsx` → `javascript`, and `cpp` → `c` (the grammar
/// the manifest routes `.h` to, whose filetype wants the c server). Shell
/// filetypes use hjkl-lang's bundled `bash` grammar/server fallback.
fn language_id_for_name(name: &str) -> String {
    match name {
        "tsx" => "typescript".to_string(),
        "jsx" => "javascript".to_string(),
        "cpp" => "c".to_string(),
        other => hjkl_lang::canonical_grammar_name(other).to_string(),
    }
}

impl App {
    /// LSP language id for `slot_idx` — the slot's resolved filetype
    /// (open-time detection through the filetype seam, or a manual
    /// `:set filetype=`) when set, else the extension lookup. One seam for
    /// every language-keyed consumer, so an extensionless file detected by
    /// shebang/modeline reaches its LSP server, comment lead and status label.
    pub(crate) fn slot_language_id(&self, slot_idx: usize) -> Option<String> {
        let slot = self.slots.get(slot_idx)?;
        if !slot.settings.filetype.is_empty() {
            return Some(language_id_for_name(&slot.settings.filetype));
        }
        let ext = slot.filename.as_ref()?.extension()?.to_str()?;
        language_id_for_ext(&self.directory, ext)
    }

    /// File-type label for the active buffer — the detected language id when
    /// one is resolved (extension, known basename, shebang, modeline `ft=`, or
    /// a manual `:set filetype=`), otherwise the raw extension when the file
    /// has one, otherwise `"(none)"`.
    ///
    /// Used by the status-line right-click menu to show `Filetype: rust`.
    pub(crate) fn active_filetype_label(&self) -> String {
        if let Some(lang) = self.slot_language_id(self.focused_slot_idx()) {
            return lang;
        }
        // No detection — keep the old raw-extension fallback for files that
        // have an extension no grammar claims.
        self.active()
            .filename
            .as_ref()
            .and_then(|p| p.extension())
            .and_then(|e| e.to_str())
            .filter(|e| !e.is_empty())
            .map_or_else(|| "(none)".to_string(), |e| e.to_string())
    }

    /// Single-line comment lead for the active buffer's language (e.g. `"//"`
    /// for Rust/JS/C, `"#"` for Python/shell, `"--"` for Lua/SQL). Used to
    /// prefix end-of-line ghost-text hints (inline blame, diagnostics) so they
    /// read like a trailing comment. Falls back to `"//"` for unknown
    /// languages.
    pub(crate) fn active_comment_lead(&self) -> &'static str {
        self.slot_language_id(self.focused_slot_idx())
            .as_deref()
            .and_then(|lang| hjkl_lang::comment::commentstring_for_lang(lang))
            .map_or("//", |(start, _)| start)
    }
}
