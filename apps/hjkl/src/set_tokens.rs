//! Shared host-owned `:set` token interception.
//!
//! `mouse`, `endofline` and `explorer.open` are host state, not engine options
//! — hjkl's option registry rejects them. The `:set` command entry runs the
//! interception through a [`SetHost`] impl before the line reaches `hjkl-ex`;
//! [`App`](crate::app::App) is the one impl, and it decides what each token
//! means per mode (a non-interactive App has no terminal or explorer to drive).
//!
//! Persistence is deliberately TUI-only: the TUI writes a clean `:set` back to
//! the user's config file (`App::persist_set_options`), while `--headless` and
//! `--embed` run a script App with no config path, so their `:set` applies to
//! the session only — a stated decision, not an oversight.

/// Outcome of intercepting the tokens of one `:set` line.
#[derive(Debug, PartialEq, Eq)]
pub enum SetLine {
    /// No host token was present — dispatch the line unchanged.
    PassThrough,
    /// Every token was consumed — swallow the whole line (nothing to dispatch).
    Swallow,
    /// Some tokens were consumed — dispatch this rebuilt `set …` line instead.
    Rebuild(String),
}

/// Host state a `:set` token can mutate.
pub trait SetHost {
    /// Handle one `mouse`-family token (`mouse`, `nomouse`, `mouse!`,
    /// `mouse?`, `mouse=…`). True = consumed. The TUI updates capture +
    /// per-mode flags and answers `mouse?` via [`Self::info`]; a
    /// non-interactive App has no terminal to toggle.
    fn set_mouse(&mut self, token: &str) -> bool;
    /// Handle one `explorer.open` token (`explorer.open?`, `explorer.open=…`).
    /// True = consumed. The TUI reads/writes the dock preference and answers
    /// queries / errors via [`Self::info`] / [`Self::error`]; a non-interactive
    /// App has no explorer and consumes the token silently.
    fn set_explorer_open(&mut self, token: &str) -> bool;
    /// Apply endofline tokens to the mode's `EolState`, returning the leftover
    /// tokens and the info replies to surface. Implement with
    /// `crate::save::take_endofline_tokens`.
    fn set_endofline<'a>(&mut self, tokens: Vec<&'a str>) -> (Vec<&'a str>, Vec<String>);
    /// Surface an info reply. Default no-op.
    fn info(&mut self, _msg: String) {}
    /// Surface an error reply. Default no-op.
    fn error(&mut self, _msg: String) {}
}

/// Intercept the host-owned tokens of a `set` line. `body` is the text AFTER
/// the leading `set ` (trimmed), exactly as the TUI splits it. Preserves the
/// TUI's order: mouse + explorer.open are matched in one pass over the tokens,
/// endofline runs on the remainder. Returns what to do with the line.
pub fn intercept_set_tokens(body: &str, host: &mut impl SetHost) -> SetLine {
    let mut remaining: Vec<&str> = Vec::new();
    let mut consumed_any = false;
    for tok in body.split_whitespace() {
        if host.set_mouse(tok) || host.set_explorer_open(tok) {
            consumed_any = true;
        } else {
            remaining.push(tok);
        }
    }
    let before = remaining.len();
    let (rest, replies) = host.set_endofline(remaining);
    for reply in replies {
        host.info(reply);
    }
    consumed_any |= rest.len() != before;
    if !consumed_any {
        SetLine::PassThrough
    } else if rest.is_empty() {
        SetLine::Swallow
    } else {
        SetLine::Rebuild(format!("set {}", rest.join(" ")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::save::EolState;

    /// Non-interactive host double for these tests: mouse and explorer tokens
    /// are consumed as no-ops, endofline tokens apply to the test's
    /// [`EolState`].
    struct NonTuiSetHost<'a> {
        eol: &'a mut EolState,
    }

    impl SetHost for NonTuiSetHost<'_> {
        fn set_mouse(&mut self, token: &str) -> bool {
            token == "mouse"
                || token == "nomouse"
                || token == "mouse!"
                || token == "mouse?"
                || token.starts_with("mouse=")
        }

        fn set_explorer_open(&mut self, token: &str) -> bool {
            token == "explorer.open?" || token.starts_with("explorer.open=")
        }

        fn set_endofline<'a>(&mut self, tokens: Vec<&'a str>) -> (Vec<&'a str>, Vec<String>) {
            crate::save::take_endofline_tokens(tokens.into_iter(), self.eol)
        }
    }

    /// Plain engine-owned tokens are not host tokens — the line passes
    /// through untouched, exactly what the TUI dispatches to hjkl-ex.
    #[test]
    fn plain_tokens_pass_through() {
        let mut eol = EolState::default();
        let mut host = NonTuiSetHost { eol: &mut eol };
        assert_eq!(intercept_set_tokens("nu", &mut host), SetLine::PassThrough);
        assert_eq!(
            intercept_set_tokens("ts=4 nu", &mut host),
            SetLine::PassThrough
        );
    }

    /// A line made up entirely of mouse/explorer.open tokens is fully
    /// consumed: nothing reaches hjkl-ex, which would reject them.
    #[test]
    fn mouse_and_explorer_lines_are_swallowed() {
        let mut eol = EolState::default();
        let mut host = NonTuiSetHost { eol: &mut eol };
        assert_eq!(intercept_set_tokens("mouse=a", &mut host), SetLine::Swallow);
        assert_eq!(
            intercept_set_tokens("explorer.open=true", &mut host),
            SetLine::Swallow
        );
        assert_eq!(
            intercept_set_tokens("mouse=a explorer.open=true", &mut host),
            SetLine::Swallow
        );
    }

    /// Host tokens mixed with engine tokens rebuild the line so the engine
    /// tokens still apply (`:set nu nomouse` must turn `number` on).
    #[test]
    fn mixed_lines_are_rebuilt() {
        let mut eol = EolState::default();
        let mut host = NonTuiSetHost { eol: &mut eol };
        assert_eq!(
            intercept_set_tokens("mouse=a nu", &mut host),
            SetLine::Rebuild("set nu".to_string())
        );
        assert_eq!(
            intercept_set_tokens("explorer.open=false ts=8", &mut host),
            SetLine::Rebuild("set ts=8".to_string())
        );
    }

    /// endofline tokens mutate the host's `EolState` and leave the rest of
    /// the line to dispatch; a pure-endofline line is swallowed.
    #[test]
    fn endofline_tokens_apply_to_eol_state() {
        let mut eol = EolState::default();
        let mut host = NonTuiSetHost { eol: &mut eol };
        assert_eq!(
            intercept_set_tokens("endofline nu", &mut host),
            SetLine::Rebuild("set nu".to_string())
        );
        assert!(host.eol.endofline);
        assert_eq!(intercept_set_tokens("noeol", &mut host), SetLine::Swallow);
        assert!(
            !host.eol.endofline,
            "`noeol` must flip the host's EolState, not just be swallowed"
        );
    }
}
