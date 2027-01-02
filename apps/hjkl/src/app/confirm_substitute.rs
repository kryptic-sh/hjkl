//! Interactive `:s/pat/rep/c` confirm-mode handler.
//!
//! When [`App::confirming_substitute`] is `Some`, key presses are routed here
//! instead of the editor engine. The user is prompted once per candidate match:
//!
//! - `y` — accept current match, advance.
//! - `n` — skip current match, advance.
//! - `a` — accept this and all remaining; finish.
//! - `q` / `Esc` — abort (keep any already-accepted matches).
//! - `l` — accept current then finish ("last").

// Used when handling SubstituteConfirm to compute char-column from byte offset.
use hjkl_buffer::rope_line_str;
use hjkl_engine::{
    Query,
    apply_collected_matches,
};
use ttyr::event::{
    KeyCode,
    KeyEvent,
    KeyModifiers,
};

use super::App;
use super::Origin;
use super::ex_dispatch::ex_error_text;

/// The refusal for a `:s///c` whose origin cannot show a prompt
/// ([`Origin::can_prompt`]): an unanswerable prompt would hang the session, so
/// the command reports this and leaves the buffer unchanged.
const SUBSTITUTE_CONFIRM_NEEDS_PROMPT: &str =
    ":s///c needs a prompt, which this caller cannot show";

/// State for an interactive `:s/pat/rep/c` confirm session.
///
/// The event loop routes `y`/`n`/`a`/`q`/`l`/`Esc` to
/// [`App::handle_confirm_substitute_key`] while this is `Some`.
pub struct ConfirmingSubstitute {
    /// Buffer the matches were found in.
    pub buffer_id: u64,
    /// All candidate matches in document order.
    pub matches: Vec<hjkl_engine::SubstituteMatch>,
    /// Which matches the user has accepted so far. Parallel to `matches`.
    pub accepted: Vec<bool>,
    /// Index of the match currently being prompted.
    pub idx: usize,
}

impl App {
    /// Open a confirm session on the `matches` of a `:s///c`, unless there are
    /// none or `origin` cannot be prompted.
    pub(super) fn start_confirm_substitute(
        &mut self,
        matches: Vec<hjkl_engine::SubstituteMatch>,
        origin: Origin,
    ) {
        if matches.is_empty() {
            self.bus.warn("Pattern not found");
            return;
        }
        // A caller that cannot answer a prompt gets an error instead
        // of a prompt nobody can show, and the buffer stays untouched.
        if !origin.can_prompt() {
            self.bus
                .error(ex_error_text(SUBSTITUTE_CONFIRM_NEEDS_PROMPT));
            return;
        }
        let len = matches.len();
        // Jump cursor to the first match so it is visible.
        //
        // `row` / `byte_start` were recorded when the match set was
        // collected, and nothing structurally prevents the buffer from
        // having changed since. A stale row would panic in
        // `rope.line()` and a stale (or non-boundary) byte offset would
        // panic slicing the line, so both are treated as untrusted:
        // clamp the row, and fall back to the line's char count when
        // the offset does not name a real prefix. Landing the cursor in
        // the wrong place is recoverable; taking down the editor over a
        // `:s///c` prompt is not.
        let (first_row, first_col) = {
            let rope = hjkl_engine::Query::rope(self.active_editor().buffer());
            let row = (matches[0].row as usize).min(rope.len_lines().saturating_sub(1));
            let line = rope_line_str(&rope, row);
            let col = line
                .get(..matches[0].byte_start as usize)
                .map_or_else(|| line.chars().count(), |p| p.chars().count());
            (row, col)
        };
        self.active_editor_mut().jump_cursor(first_row, first_col);
        self.sync_after_engine_mutation();

        self.confirming_substitute = Some(crate::app::ConfirmingSubstitute {
            buffer_id: self.active().buffer_id,
            matches,
            accepted: vec![false; len],
            idx: 0,
        });
        // Status line renders the prompt by reading confirming_substitute directly.
    }

    /// Route a keypress to the confirm-substitute prompt.
    ///
    /// Called from `buffer_question_key` when
    /// `confirming_substitute.is_some()`. Returns `true` when the key was
    /// consumed (always true for this handler).
    pub(crate) fn handle_confirm_substitute_key(&mut self, key: KeyEvent) -> bool {
        let action = match (key.key, key.modifiers) {
            (KeyCode::Char('y'), KeyModifiers::NONE) => ConfirmAction::Accept,
            (KeyCode::Char('n'), KeyModifiers::NONE) => ConfirmAction::Skip,
            (KeyCode::Char('a'), KeyModifiers::NONE) => ConfirmAction::AcceptAll,
            (KeyCode::Char('l'), KeyModifiers::NONE) => ConfirmAction::Last,
            (KeyCode::Char('q'), KeyModifiers::NONE) | (KeyCode::Esc, _) => ConfirmAction::Quit,
            _ => {
                // Any other key: re-show the prompt and consume the key.
                return true;
            }
        };

        // A session whose buffer is gone ends quietly.
        let gone = self
            .confirming_substitute
            .as_ref()
            .is_some_and(|cs| self.slot_of(cs.buffer_id).is_none());
        if gone {
            self.confirming_substitute = None;
        }
        // Borrow the session state.
        let Some(cs) = self.confirming_substitute.as_mut() else {
            return true;
        };

        match action {
            ConfirmAction::Accept => {
                cs.accepted[cs.idx] = true;
                advance_or_finish(cs);
            }
            ConfirmAction::Skip => {
                advance_or_finish(cs);
            }
            ConfirmAction::AcceptAll => {
                let idx = cs.idx;
                for a in &mut cs.accepted[idx..] {
                    *a = true;
                }
                // Mark as done by pushing idx past end.
                cs.idx = cs.matches.len();
            }
            ConfirmAction::Last => {
                cs.accepted[cs.idx] = true;
                cs.idx = cs.matches.len(); // Force finish.
            }
            ConfirmAction::Quit => {
                cs.idx = cs.matches.len(); // Force finish.
            }
        }

        let done = self
            .confirming_substitute
            .as_ref()
            .is_none_or(|cs| cs.idx >= cs.matches.len());
        if done {
            // Session is done — apply accepted matches.
            self.finish_confirm_substitute();
        } else {
            // Advance cursor to next match.
            self.jump_to_current_confirm_match();
        }

        true
    }

    /// Apply all accepted matches and clear the session.
    fn finish_confirm_substitute(&mut self) {
        let Some(cs) = self.confirming_substitute.take() else {
            return;
        };
        let accepted_count = cs.accepted.iter().filter(|&&b| b).count();
        if accepted_count == 0 {
            self.bus.info("0 substitutions on 0 lines");
            return;
        }

        let Some(idx) = self.slot_of(cs.buffer_id) else {
            return;
        };
        // Apply through a throwaway editor onto the slot's shared Buffer
        // (#151 Stage 2b): `apply_collected_matches` needs a real `Editor`
        // (it funnels through `mark_content_dirty` / sets a post-apply
        // cursor), but that cursor write is not meant to move the visible
        // window cursor — matching the pre-refactor behavior where it
        // landed on the (unobserved) slot bridge editor's own cursor, not
        // the active window's. Content + dirty-gen changes are visible to
        // every window regardless, since they live on the shared `Buffer`.
        let mut scratch = self.make_view_editor(idx);
        scratch.push_undo();
        let applied = apply_collected_matches(&mut scratch, &cs.matches, &cs.accepted);
        self.settle();

        // Count distinct lines changed.
        let lines_changed = {
            let mut rows: Vec<u32> = cs
                .matches
                .iter()
                .zip(cs.accepted.iter())
                .filter_map(|(m, &ok)| if ok { Some(m.row) } else { None })
                .collect();
            rows.sort_unstable();
            rows.dedup();
            rows.len()
        };

        self.bus
            .info(format!("{applied} substitutions on {lines_changed} lines"));
    }

    /// Move the cursor to the current confirm match and sync the viewport.
    pub(crate) fn jump_to_current_confirm_match(&mut self) {
        let (row, col) = match self.confirming_substitute.as_ref() {
            Some(cs) if cs.idx < cs.matches.len() && cs.buffer_id == self.active().buffer_id => {
                let m = &cs.matches[cs.idx];
                // `row` / `byte_start` were recorded when the match set was
                // collected, and nothing structurally prevents the buffer from
                // having changed since (external autoreload rewrites the file,
                // or the user mouse-switches buffers mid-confirm). A stale row
                // would panic in `rope_line_str` and a stale (or non-boundary)
                // byte offset would panic slicing the line, so both are
                // treated as untrusted: clamp the row, and fall back to the
                // line's char count when the offset does not name a real
                // prefix. Landing the cursor in the wrong place is
                // recoverable; taking down the editor over a `:s///c` prompt
                // is not.
                let rope = Query::rope(self.active_editor().buffer());
                let r = (m.row as usize).min(rope.len_lines().saturating_sub(1));
                let col = {
                    let line = hjkl_buffer::rope_line_str(&rope, r);
                    line.get(..m.byte_start as usize)
                        .map_or_else(|| line.chars().count(), |p| p.chars().count())
                };
                (r, col)
            }
            _ => return,
        };
        self.active_editor_mut().jump_cursor(row, col);
        self.sync_after_engine_mutation();
    }
}

/// Which action the user took for the current match.
enum ConfirmAction {
    Accept,
    Skip,
    AcceptAll,
    Last,
    Quit,
}

/// Advance `cs.idx` to the next match, or mark session as done.
fn advance_or_finish(cs: &mut ConfirmingSubstitute) {
    cs.idx += 1;
    // idx >= len signals "done" — checked by the caller.
}
