//! Expansion of an ex command's argument.

use super::super::App;
use super::super::command_table;

/// The `%` expansion rule for a command `word`: the app table's rule when the
/// table owns the word, else `hjkl_ex::expand_rule` on the canonical `hjkl-ex`
/// name (a special form or unknown word goes to `expand_rule` raw).
fn classify_expand_rule(word: &str) -> hjkl_ex::ExpandRule {
    if let Some(spec) = command_table::lookup(word) {
        return spec.expand;
    }
    match command_table::resolve(word) {
        Some(cmd) => hjkl_ex::expand_rule(cmd.name),
        None => hjkl_ex::expand_rule(word),
    }
}

/// Split the text after the leading range into the command word and the byte
/// offset where its argument starts.
///
/// A shell filter (`:!cmd`, `:%!cmd`) has the word `!` with the shell command
/// as its argument. Every other word is the [`hjkl_ex::split_name_args`] name
/// — the leading alphabetic run plus an optional `!` — so a glued argument
/// stays on the argument side and expands (`:e#`, `:e%`, `:e%.bak`, `:w%`,
/// `:r%`). A longer non-whitespace token is the word only when it is an exact
/// app or host table entry name containing non-alphanumerics (`b#`), so
/// `:b#` reaches the `b#` command instead of `:b` with a `#` argument.
fn expand_word(after_range: &str) -> (&str, usize) {
    if after_range.starts_with('!') {
        return ("!", 1);
    }
    let (word, _args) = hjkl_ex::split_name_args(after_range);
    let word_len = word.len();
    let (token, _rest) = command_table::split_word(after_range);
    if token.len() > word_len
        && token.chars().any(|c| !c.is_ascii_alphanumeric())
        && command_table::entries().any(|spec| spec.name == token)
    {
        return (token, token.len());
    }
    (word, word_len)
}

/// Extract the `<cword>` / `<cWORD>` / `<cfile>` tokens under the active
/// buffer's cursor as owned strings. Each is `None` when the cursor sits on
/// whitespace (or off the relevant char class), matching vim's empty
/// expansion. The cursor column is a **char** index; the primitives index the
/// line string by chars, so no byte/char conversion is needed here.
pub fn cursor_word_tokens(app: &App) -> (Option<String>, Option<String>, Option<String>) {
    let (row, col) = app.active_editor().cursor();
    let line = hjkl_buffer::rope_line_str(&app.active_editor().buffer().rope(), row);
    (
        hjkl_ex::word_under_cursor(&line, col),
        hjkl_ex::big_word_under_cursor(&line, col),
        hjkl_ex::filename_under_cursor(&line, col),
    )
}

/// Build an [`hjkl_ex::ExpandContext`] from current app state for Phase 7
/// filename expansion (`%`, `#`, `<cword>`, `<cWORD>`, `<cfile>`).
///
/// `cword` / `cwword` / `cfile` are sourced from the active buffer's cursor
/// via [`cursor_word_tokens`] (owned strings, so they don't extend any borrow
/// of `app`). Shared with the Tab-time inline expansion in prompt/command.rs. `pub`
/// only because clippy flags `pub(crate)` in this private module.
pub fn build_expand_context(app: &App) -> hjkl_ex::ExpandContext<'_> {
    let alt_path = app
        .prev_active
        .and_then(|id| app.slot_of(id))
        .and_then(|i| app.slots.get(i))
        .and_then(|s| s.filename.as_deref());

    let (cword, cwword, cfile) = cursor_word_tokens(app);

    hjkl_ex::ExpandContext {
        current_path: app.active().filename.as_deref(),
        alt_path,
        cword: cword.map(std::borrow::Cow::Owned),
        cwword: cwword.map(std::borrow::Cow::Owned),
        cfile: cfile.map(std::borrow::Cow::Owned),
        cwd: None,
    }
}

/// For a token that follows `head` on the command line: the canonical name of
/// the command in whose argument it stands, and whether it starts that
/// argument. `None` where dispatch does not expand: in a range, as a command
/// word, or in the argument of a command without [`hjkl_ex::ExpandRule::Args`].
pub fn expanding_argument(head: &str) -> Option<(&str, bool)> {
    let command = &head[super::command_start(head)..];
    let after_range = &command[hjkl_ex::range_prefix_len(command)..];
    let (word, word_len) = expand_word(after_range);
    if word.is_empty() || classify_expand_rule(word) != hjkl_ex::ExpandRule::Args {
        return None;
    }
    let canonical = command_table::resolve(word).map_or(word, |cmd| cmd.name);
    Some((canonical, after_range[word_len..].trim().is_empty()))
}

impl App {
    /// The trimmed line `raw` with its argument expanded. `after_range` is its
    /// text past the leading range, which is `range_len` bytes long.
    ///
    /// Expand `%`, `#`, `<cword>`, `<cWORD>` and `<cfile>` in the command's
    /// argument only where the command's `ExpandRule` says so — the app
    /// table's rule when it owns the word, else `hjkl_ex::expand_rule`.
    /// Neither the leading range (a leading `%` is "whole buffer", `:%s`)
    /// nor the command word itself (`:b#` is a command name) is expanded;
    /// only the argument slice after the word is. What the argument is follows
    /// from the typed text ([`hjkl_ex::expand_command_args`]).
    pub(super) fn expand_argument(&self, raw: &str, after_range: &str, range_len: usize) -> String {
        let (word, word_len) = expand_word(after_range);
        if classify_expand_rule(word) == hjkl_ex::ExpandRule::Args {
            let ctx = build_expand_context(self);
            let head = &raw[..range_len];
            let (word_text, args) = after_range.split_at(word_len);
            let canonical = command_table::resolve(word).map_or(word, |cmd| cmd.name);
            let expanded = hjkl_ex::expand_command_args(&ctx, canonical, args);
            // A glued argument's expansion would otherwise join the command
            // word: `:w%` with a relative or Windows path becomes `wrel.txt`,
            // read back as the command `wrel`, and with a name that starts
            // with `!` it becomes `w!…`, the command `w!`. One space keeps the
            // word boundary the original line had.
            let sep = if !args.starts_with(char::is_whitespace)
                && (expanded != args || expanded.starts_with(|c: char| c.is_ascii_alphanumeric()))
            {
                " "
            } else {
                ""
            };
            format!("{head}{word_text}{sep}{expanded}")
        } else {
            raw.to_string()
        }
    }
}
