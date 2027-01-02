//! The `:LspInfo` popup: server, attach and tool status.

use hjkl_info_popup::InfoPopup;

use super::App;

impl App {
    /// `:LspInfo` — show running LSP servers + diagnostic info about the
    /// active buffer's attach state. Designed to surface the most common
    /// causes of "why isn't LSP working".
    pub(crate) fn show_lsp_info(&mut self) {
        let mut lines = Vec::new();

        // Top: enabled / disabled state.
        if self.lsp.is_none() {
            lines.push("LSP: disabled (set [lsp] enabled = true in config)".into());
            self.info_popup = Some(InfoPopup::new("lsp info", lines.join("\n")));
            return;
        }
        lines.push("LSP: enabled".into());

        // Active buffer diagnostic.
        let slot = self.active();
        match slot.filename.as_ref() {
            None => lines.push("Active buffer: [No Name] — no LSP attach possible".into()),
            Some(p) => {
                let lang = self.slot_language_id(self.focused_slot_idx());
                lines.push(format!("Active buffer: {}", p.display()));
                match lang {
                    None => lines.push("  → no language id mapped for this file".into()),
                    Some(lang_id) => {
                        let configured = self.config.lsp.servers.contains_key(lang_id.as_str());
                        lines.push(format!("  → language: {lang_id}"));
                        if !configured {
                            lines.push(format!(
                                "  → NO server configured for {lang_id} \
                                 (add [lsp.servers.{lang_id}] to your config.toml)"
                            ));
                        } else {
                            lines.push(format!(
                                "  → server configured: {}",
                                self.config.lsp.servers[lang_id.as_str()].command
                            ));
                        }
                    }
                }
            }
        }

        lines.push(String::new());

        // Configured servers in user config.
        lines.push("Configured servers:".into());
        if self.config.lsp.servers.is_empty() {
            lines.push("  (none — add [lsp.servers.<lang>] blocks)".into());
        } else {
            for (lang, cfg) in &self.config.lsp.servers {
                lines.push(format!("  {lang}: {}", cfg.command));
            }
        }

        lines.push(String::new());

        // Running servers.
        if self.lsp_state.is_empty() {
            lines.push("Running servers: (none)".into());
        } else {
            lines.push("Running servers:".into());
            for (i, (key, info)) in self.lsp_state.iter().enumerate() {
                let state = if info.initialized {
                    "initialized"
                } else {
                    "starting"
                };
                let caps = summarize_capabilities(&info.capabilities);
                lines.push(format!(
                    "  [{}] {} @ {}",
                    i + 1,
                    key.language,
                    key.root.display()
                ));
                lines.push(format!("      state: {state}"));
                if !caps.is_empty() {
                    lines.push(format!("      capabilities: {caps}"));
                }
            }
        }

        // Anvil section: show anvil status for each configured server's binary.
        lines.push(String::new());
        lines.push("Anvil tool status:".into());
        if let Some(registry) = self.anvil_registry.as_ref() {
            let mut found_any = false;
            for (lang, cfg) in &self.config.lsp.servers {
                let server_bin = &cfg.command;
                // Look up the binary name in the registry.
                if let Some(spec) = registry.get(server_bin) {
                    found_any = true;
                    match hjkl_anvil::store::read_rev(server_bin) {
                        Ok(Some(rev)) => {
                            lines.push(format!(
                                "  {lang} / {server_bin} (anvil: installed {})",
                                rev.version
                            ));
                        }
                        Ok(None) => {
                            lines.push(format!(
                                "  {lang} / {server_bin} (anvil: not installed, available {})",
                                spec.version
                            ));
                        }
                        Err(_) => {
                            lines.push(format!("  {lang} / {server_bin} (anvil: store error)"));
                        }
                    }
                } else {
                    lines.push(format!("  {lang} / {server_bin} (anvil: not in registry)"));
                }
            }
            if !found_any {
                lines.push("  (no LSP servers configured)".into());
            }
        } else {
            lines.push("  (registry not available)".into());
        }

        self.info_popup = Some(InfoPopup::new("lsp info", lines.join("\n")));
    }
}

/// Build a comma-separated list of capability names present in an LSP
/// server capabilities JSON object.
fn summarize_capabilities(caps: &serde_json::Value) -> String {
    let known = &[
        ("hoverProvider", "hover"),
        ("definitionProvider", "definition"),
        ("completionProvider", "completion"),
        ("referencesProvider", "references"),
        ("documentFormattingProvider", "formatting"),
        ("renameProvider", "rename"),
        ("codeActionProvider", "codeAction"),
        ("signatureHelpProvider", "signatureHelp"),
    ];
    let mut out = Vec::new();
    if let Some(obj) = caps.as_object() {
        for (key, label) in known {
            if obj
                .get(*key)
                .is_some_and(|v| v.as_bool().unwrap_or(true) && !v.is_null())
            {
                out.push(*label);
            }
        }
    }
    out.join(", ")
}
