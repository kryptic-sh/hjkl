//! The completion popup of the `:` prompt.

use super::{
    field_caret_byte,
    set_field_text,
};
use crate::app::App;
use crate::completion::{
    Completion,
    CompletionItem,
    CompletionKind,
};

/// Map an `hjkl_ex::CompletionKind` to a `hjkl_completion::CompletionKind`.
fn map_ex_kind(kind: hjkl_ex::CompletionKind) -> CompletionKind {
    match kind {
        hjkl_ex::CompletionKind::Command => CompletionKind::Keyword,
        hjkl_ex::CompletionKind::Path => CompletionKind::File,
        hjkl_ex::CompletionKind::Setting => CompletionKind::Variable,
        hjkl_ex::CompletionKind::SettingValue => CompletionKind::Variable,
        hjkl_ex::CompletionKind::View => CompletionKind::Variable,
        hjkl_ex::CompletionKind::Register => CompletionKind::Other,
        hjkl_ex::CompletionKind::Mark => CompletionKind::Other,
        hjkl_ex::CompletionKind::Colorscheme => CompletionKind::Variable,
        hjkl_ex::CompletionKind::Choice => CompletionKind::Keyword,
        hjkl_ex::CompletionKind::None => CompletionKind::Other,
    }
}

/// Owned data for building an [`hjkl_ex::ArgSources`].
type ArgSourcesData = (
    Option<std::path::PathBuf>, // cwd
    Vec<String>,                // settings
    Vec<String>,                // buffers
    Vec<String>,                // registers
    Vec<String>,                // marks
    Vec<String>,                // colorschemes
);

/// Build the arg sources (cwd / settings / buffers / registers / marks) for
/// use in `complete()` / `refresh_command_completion`. Extracted so both the
/// live-recompute and (optionally) the Tab path can share it.
fn build_arg_sources_data(app: &App) -> ArgSourcesData {
    let cwd = std::env::current_dir().ok();
    let settings: Vec<String> = hjkl_ex::all_setting_names();
    let buffers: Vec<String> = app
        .slots
        .iter()
        .filter_map(|s| {
            let name = s
                .filename
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            if name.is_empty() { None } else { Some(name) }
        })
        .collect();
    let registers: Vec<String> = app.active_editor().with_registers(|r| {
        let mut regs: Vec<String> = Vec::new();
        if !r.unnamed.text.is_empty() {
            regs.push("\"\"".into());
        }
        if !r.yank_zero.text.is_empty() {
            regs.push("\"0".into());
        }
        for (i, slot) in r.delete_ring.iter().enumerate() {
            if !slot.text.is_empty() {
                regs.push(format!("\"{}", i + 1));
            }
        }
        for (i, slot) in r.named.iter().enumerate() {
            if !slot.text.is_empty() {
                regs.push(format!("\"{}", (b'a' + i as u8) as char));
            }
        }
        regs
    });
    let marks: Vec<String> = app
        .active_editor()
        .marks()
        .map(|(c, _)| c.to_string())
        .collect();
    let colorschemes: Vec<String> = crate::theme::bundled_theme_names()
        .into_iter()
        .map(String::from)
        .collect();
    (cwd, settings, buffers, registers, marks, colorschemes)
}

impl App {
    /// Recompute the `:` completion popup from the current field text and
    /// caret position. Called after every text-changing key while the command
    /// prompt is open.
    pub(crate) fn refresh_command_completion(&mut self) {
        if self.command_field.is_none() {
            self.completion = None;
            self.command_completion_range = None;
            return;
        }

        // Only show completion popup while in Insert mode (the user is typing
        // the command). In Normal mode they are navigating/editing the field
        // with vim motions — don't interrupt that with a popup.
        if self
            .command_field
            .as_ref()
            .is_some_and(|f| f.coarse_mode() != hjkl_form::CoarseMode::Insert)
        {
            self.completion = None;
            self.command_completion_range = None;
            return;
        }

        let field = self
            .command_field
            .as_ref()
            .expect("cmdline mode implies command_field (is_none guard above)");
        let line = field.text();
        // Convert char-indexed col to a byte index (safe for ASCII command
        // lines, UTF-8-correct via char_indices for non-ASCII).
        let caret = field_caret_byte(field);
        // Completion is for the command the caret is in: after a `|` that
        // splits, that is not the line's first one.
        let start = crate::app::ex_dispatch::command_start(&line[..caret]);

        // Try command-name position first.
        let (range, metas) = hjkl_ex::complete_command_meta_with_lookup(
            &line[start..],
            caret - start,
            crate::app::command_table::completion_names(),
            crate::app::command_table::resolve,
        );

        if !metas.is_empty() {
            let range = range.start + start..range.end + start;
            // Don't surface the popup on a bare `:` (no command name typed yet):
            // it would dump every command, intercept <C-p>/<C-n> history recall,
            // and force a second <Esc> to close the empty prompt. Wait until the
            // user has typed at least one character of a command name.
            let typed_prefix = &line[range.start..caret.min(range.end)];
            if typed_prefix.is_empty() {
                self.completion = None;
                self.command_completion_range = None;
                return;
            }
            let items: Vec<CompletionItem> = metas
                .iter()
                .map(|m| {
                    let mut item = CompletionItem::new(m.name.clone());
                    item.detail = Some(if m.usage.is_empty() {
                        "no args".to_string()
                    } else {
                        m.usage.to_string()
                    });
                    item.kind = CompletionKind::Keyword;
                    item
                })
                .collect();
            self.command_completion_range = Some(range.clone());
            let mut popup = Completion::new(0, range.start, items);
            // Filter by typed prefix so the popup highlights correctly.
            popup.set_prefix(typed_prefix);
            if popup.is_empty() {
                self.completion = None;
                self.command_completion_range = None;
                return;
            }
            self.completion = Some(popup);
            return;
        }

        // Fall back to arg-position completion.
        let (cwd, settings, buffers, registers, marks, colorschemes) = build_arg_sources_data(self);
        let sources = hjkl_ex::ArgSources {
            cwd: cwd.as_deref(),
            settings: &settings,
            buffers: &buffers,
            registers: &registers,
            marks: &marks,
            colorschemes: &colorschemes,
            // Populated inside `complete_with_lookup` from the resolved
            // command's `arg_choices` for `ArgKind::Enum` args.
            enum_choices: &[],
        };
        let comp = hjkl_ex::complete_with_lookup(
            &line[start..],
            caret - start,
            crate::app::command_table::completion_names(),
            &sources,
            crate::app::command_table::resolve,
        );
        if comp.kind == hjkl_ex::CompletionKind::None || comp.candidates.is_empty() {
            self.completion = None;
            self.command_completion_range = None;
            return;
        }
        let kind = map_ex_kind(comp.kind);
        let items: Vec<CompletionItem> = comp
            .candidates
            .iter()
            .map(|c| {
                let mut item = CompletionItem::new(c.clone());
                item.kind = kind;
                item
            })
            .collect();
        let range = comp.replace_range.start + start..comp.replace_range.end + start;
        self.command_completion_range = Some(range.clone());
        let popup = Completion::new(0, range.start, items);
        self.completion = Some(popup);
    }

    /// Accept the currently selected item from the `:` completion popup:
    /// replaces the token in the command field and closes the popup.
    /// Does NOT execute the command — the user presses Enter again for that.
    /// Compute the command-line text that accepting the currently-selected
    /// completion candidate would produce, without mutating anything. Returns
    /// `None` when there is no popup / no selection / no command field.
    ///
    /// Shared by [`Self::accept_command_completion`] (which applies the result)
    /// and [`Self::command_accept_would_change_line`] (which compares it to the
    /// current line to decide whether Enter should accept or execute directly).
    fn computed_command_accept_text(&self) -> Option<String> {
        let popup = self.completion.as_ref()?;
        let item = popup.selected_item()?;
        let field = self.command_field.as_ref()?;
        let line = field.text();
        let range = self.command_completion_range.as_ref();
        let start = range.map_or(0, |r| r.start);
        let end = range.map_or(line.len(), |r| r.end);

        // Determine if this command takes an argument (add trailing space).
        // We check by trying to resolve the accepted label as a command name.
        // Argument popups must not get that space: a path, buffer or setting
        // named like a command (`:e map`) is still just an argument.
        let takes_arg = !self.command_completion_is_arg()
            && crate::app::command_table::resolve(&item.label)
                .is_some_and(|c| c.arg_kind != hjkl_ex::ArgKind::None);

        let suffix = if takes_arg && end >= line.len() {
            " "
        } else {
            ""
        };

        Some(format!(
            "{}{}{}{}",
            &line[..start],
            item.insert_text,
            suffix,
            &line[end.min(line.len())..],
        ))
    }

    /// `true` when accepting the selected completion would change the command
    /// line. When `false` (the line already equals the candidate — e.g. an
    /// exact match like `:wq`), Enter should execute directly instead of
    /// requiring a second press.
    pub(crate) fn command_accept_would_change_line(&self) -> bool {
        match (
            self.computed_command_accept_text(),
            self.command_field.as_ref(),
        ) {
            (Some(new_text), Some(field)) => new_text != field.text(),
            // No candidate/selection → nothing to accept → don't intercept Enter.
            _ => false,
        }
    }

    /// `true` when the leading command word of the current line resolves to a
    /// real ex command — by canonical name **or alias**. The completion popup
    /// only lists canonical names (e.g. `write`, `wall`), so a typed alias like
    /// `w` never appears as an item; without this check Enter would "accept"
    /// the top-ranked candidate (`wall`) instead of running `:w`. Aliases
    /// resolve here so `:w<Enter>` executes directly.
    pub(crate) fn command_line_is_runnable(&self) -> bool {
        // Resolve the same leading command word the completion popup operates
        // on (see [`Self::command_word_range`]). The word class is deliberately
        // ASCII-only — ex command registry names are ASCII, so a leading
        // non-ASCII-alphanumeric token can never resolve to a command.
        let Some(word) = self.command_word_range() else {
            return false;
        };
        let line = match self.command_field.as_ref() {
            Some(f) => f.text(),
            None => return false,
        };
        let token = &line[word];
        if token.is_empty() {
            return false;
        }
        crate::app::command_table::resolve(token).is_some()
    }

    /// Byte range of the command word of the command being completed, or of
    /// the one the caret is in without a popup — what
    /// [`Self::command_line_is_runnable`] resolves — after any range/count
    /// prefix (`%`, `2`, `.,$`). `None` when the field is closed.
    fn command_word_range(&self) -> Option<std::ops::Range<usize>> {
        let field = self.command_field.as_ref()?;
        let line = field.text();
        // An open popup keeps its range while the caret moves, so its command
        // is the one to judge.
        let at = self
            .command_completion_range
            .as_ref()
            .map_or_else(|| field_caret_byte(field), |range| range.start);
        let command = crate::app::ex_dispatch::command_start(&line[..at.min(line.len())]);
        // Both the prefix and the word are ASCII, so byte and char lengths
        // agree and these offsets index the line safely.
        let prefix = command + hjkl_ex::range_prefix_len(&line[command..]);
        let prefix = prefix.min(line.len());
        let after = &line[prefix..];
        let ws = after.len() - after.trim_start().len();
        let word = after
            .trim_start()
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
            .count();
        let start = prefix + ws;
        Some(start..start + word)
    }

    /// `true` when the open popup is completing an ARGUMENT rather than the
    /// command name — its replace range starts past the leading command word.
    ///
    /// Enter treats the two differently. For a command name, a runnable line
    /// executes instead of accepting, so `:w<Enter>` writes rather than
    /// accepting `wall` (see [`Self::command_line_is_runnable`]). That rule
    /// must not reach argument completion: `:set foldmet`, `:colorscheme drac`
    /// and `:e src/ma` all have a runnable leading word (`set`, `colorscheme`,
    /// `e`), so Enter ran the half-typed line and the popup's selection was
    /// simply discarded unless the user had first moved off item 0.
    pub(crate) fn command_completion_is_arg(&self) -> bool {
        let (Some(range), _) = (
            self.command_completion_range.as_ref(),
            self.command_field.as_ref(),
        ) else {
            return false;
        };
        self.command_word_range()
            .is_some_and(|word| range.start > word.end)
    }

    /// `true` when the open popup is offering colorscheme names — the argument
    /// of `:colorscheme` / `:colo`. Drives the live theme preview.
    pub(crate) fn command_completion_is_colorscheme(&self) -> bool {
        if !self.command_completion_is_arg() {
            return false;
        }
        let Some(field) = self.command_field.as_ref() else {
            return false;
        };
        let line = field.text();
        let Some(word) = self.command_word_range() else {
            return false;
        };
        crate::app::command_table::resolve(&line[word]).is_some_and(|c| c.name == "colorscheme")
    }

    /// Apply the highlighted colorscheme candidate so moving through the popup
    /// shows the theme instead of just its name. The scheme in effect when the
    /// preview started is remembered once, and
    /// [`Self::restore_previewed_theme`] puts it back if the user leaves
    /// without running the command.
    ///
    /// No-op unless the popup is colorscheme completion and the selected label
    /// is a real bundled scheme, so a stale or partial candidate can't leave
    /// the editor in a theme the user never chose.
    pub(crate) fn preview_selected_colorscheme(&mut self) {
        if !self.command_completion_is_colorscheme() {
            return;
        }
        let Some(name) = self
            .completion
            .as_ref()
            .and_then(|p| p.selected_item().map(|i| i.label.clone()))
        else {
            return;
        };
        if name == self.colorscheme {
            return;
        }
        if crate::theme::load_named(&name).is_none() {
            return;
        }
        if self.theme_preview_restore.is_none() {
            self.theme_preview_restore = Some(self.colorscheme.clone());
        }
        self.apply_named_theme(&name);
    }

    /// Put back the colorscheme that was active before the preview started.
    /// Called on every path that leaves the `:` prompt, including the one that
    /// runs the command — the command then applies its own theme, so a
    /// previewed scheme never becomes permanent by accident.
    pub(crate) fn restore_previewed_theme(&mut self) {
        let Some(name) = self.theme_preview_restore.take() else {
            return;
        };
        if name != self.colorscheme {
            self.apply_named_theme(&name);
        }
    }

    pub(crate) fn accept_command_completion(&mut self) {
        let new_text = self.computed_command_accept_text();
        // Clear popup state regardless (accept consumes it).
        self.completion = None;
        self.command_completion_range = None;
        let Some(new_text) = new_text else { return };
        if let Some(field) = self.command_field.as_mut() {
            set_field_text(field, &new_text);
        }
    }
}
