//! Motion execution, curswant classification, and fold opening.

use super::super::jumplist::is_big_jump;
use super::super::sneak::apply_sneak;
use super::super::state::MAX_COUNT;
use super::super::visual_ops::update_block_vcol;
use super::apply::apply_motion_cursor;
use super::find_bracket::till_succeeds_in_place;
use super::screen::screen_wraps;
use super::search::search_matches_at_cursor;
use crate::vim_state::{
    vim,
    vim_mut,
};
use hjkl_engine::{
    Editor,
    Move,
};
use hjkl_vim_types::{
    LastHorizontalMotion,
    Mode,
    Motion,
};

pub fn execute_motion<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    motion: Motion,
    count: usize,
) {
    let count = count.clamp(1, MAX_COUNT);
    // `;`/`,` smart fallback: if the last horizontal motion was a sneak
    // digraph, repeat via apply_sneak instead of find-char.
    if let Motion::FindRepeat { reverse } = motion
        && vim(ed).last_horizontal_motion == LastHorizontalMotion::Sneak
    {
        if let Some(((c1, c2), fwd)) = vim(ed).last_sneak {
            let effective_fwd = if reverse { !fwd } else { fwd };
            apply_sneak(ed, c1, c2, effective_fwd, count);
        }
        return;
    }
    // FindRepeat needs the stored direction. A `;`/`,` repeat of a `t`/`T`
    // find must skip an immediately-adjacent match (vim's repeat quirk); flag
    // it so the `Motion::Find` dispatch below passes `skip_adjacent`.
    let motion = match motion {
        Motion::FindRepeat { reverse } => match vim(ed).last_find {
            Some((ch, forward, till)) => {
                vim_mut(ed).find_repeat_skip = true;
                Motion::Find {
                    ch,
                    forward: if reverse { !forward } else { forward },
                    till,
                }
            }
            None => return,
        },
        other => other,
    };
    let pre_pos = ed.cursor();
    // Read before the motion, which consumes it.
    let find_repeat = vim(ed).find_repeat_skip;
    apply_motion_cursor(ed, &motion, count);
    let post_pos = ed.cursor();
    if is_big_jump(&motion) && pre_pos != post_pos {
        ed.push_jump(pre_pos);
    }
    // The motion names its own curswant semantics.
    // The landed cursor is re-moved through the matching `Move` variant —
    // for the cursor itself this is a no-op (the motion already landed and
    // clamped), and it rewrites `sticky_col` to the class's rule, replacing
    // the old post-hoc `apply_sticky_col` catch-all.
    match motion_class(&motion) {
        // A `gj` / `gk` between screen lines of one wrapped row is not
        // re-moved: back on the same row that would undo the step. The sticky
        // column stays the whole-line column, where vim's curswant follows the
        // screen line (see `docs/backlog/gj-gk-screen-column.md`).
        MotionClass::Vertical
            if matches!(motion, Motion::ScreenUp | Motion::ScreenDown)
                && pre_pos.0 == post_pos.0
                && screen_wraps(ed) => {}
        // A `j` / `k` that cannot move fails in vim and leaves the cursor where
        // it was, even when the curswant names another column (after `zfj`,
        // say), so the clamp onto the want is skipped.
        MotionClass::Vertical
            if matches!(motion, Motion::Up | Motion::Down) && pre_pos == post_pos => {}
        MotionClass::Vertical => {
            // Re-run the sticky clamp on the landed row. The vertical motion
            // fns already clamped there, so this only confirms the
            // un-clamped want stays stored for the next vertical motion.
            ed.move_cursor(Move::Vertical { row: ed.cursor().0 });
        }
        MotionClass::Jump => {
            // Re-jump to the landed spot; `jump_cursor` sets sticky to the
            // landed column (vim resets curswant on every explicit jump).
            let pos = ed.cursor();
            ed.move_cursor(Move::Jump {
                row: pos.0,
                col: pos.1,
            });
        }
        // An `h` / `l` that cannot move fails in vim (`nv_left` / `nv_right`
        // beep), and a failed command leaves curswant alone: `$lj` still
        // aims for the end of the line.
        MotionClass::Horizontal
            if pre_pos == post_pos
                && matches!(
                    motion,
                    Motion::Left | Motion::Right | Motion::SpaceFwd | Motion::BackspaceBack
                ) => {}
        MotionClass::Horizontal => {
            // Sticky tracks the landed column.
            ed.move_cursor(Move::Horizontal { col: ed.cursor().1 });
            // vim's `nv_dollar` sets curswant to MAXCOL instead, so `j` / `k`
            // after `$` keep to the end of every line they reach. Every
            // reader clamps the want to the row it lands on.
            if matches!(motion, Motion::LineEnd) {
                ed.set_sticky_col(Some(usize::MAX));
            }
        }
    }
    // vim's `bck_word` starts each repetition by moving onto a closed
    // fold's first line, column 0; when that fold starts the buffer there is
    // nothing left to step back over and `b` fails, though the cursor moved.
    let back_word_failed = matches!(motion, Motion::WordBack | Motion::BigWordBack)
        && (1..=pre_pos.0.max(1)).all(|row| ed.buffer().is_row_hidden(row));
    // Some motions succeed without moving: a `t` / `T` onto an adjacent
    // target, and a search whose only match is under the cursor.
    let succeeded_in_place = pre_pos == post_pos
        && match motion {
            Motion::Find {
                ch,
                forward,
                till: true,
            } => till_succeeds_in_place(ed, ch, forward, count, find_repeat),
            Motion::WordAtCursor { .. } | Motion::SearchNext { .. } => {
                ed.settings().wrapscan && search_matches_at_cursor(ed)
            }
            _ => false,
        };
    let succeeded = (pre_pos != post_pos && !back_word_failed) || succeeded_in_place;
    if motion_opens_fold(&motion, count, succeeded) {
        foldopen_cursor(ed);
    }
    // Phase 7b: keep the migration buffer's cursor + viewport in
    // lockstep with the textarea after every motion. Once 7c lands
    // (motions ported onto the buffer's API), this flips: the
    // buffer becomes authoritative and the textarea mirrors it.
    ed.sync_buffer_from_textarea();
}
/// Wrapper around `execute_motion` that also syncs `block_vcol` when in
/// VisualBlock mode. The engine FSM's `step()` already does this (line ~2001);
/// the keymap path (`apply_motion_kind`) must do the same so VisualBlock h/l
/// extend the highlighted region correctly.
///
/// `update_block_vcol` is only a no-op for vertical / non-horizontal motions
/// (Up, Down, FileTop, FileBottom, Search), so passing every motion through is
/// safe — the function's own match arm handles the no-op case.
pub fn execute_motion_with_block_vcol<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    motion: Motion,
    count: usize,
) {
    let motion_copy = motion.clone();
    execute_motion(ed, motion, count);
    if vim(ed).mode == Mode::VisualBlock {
        update_block_vcol(ed, &motion_copy);
    }
}
/// Execute a `hjkl_engine::MotionKind` cursor motion. Called by the host's
/// `Editor::apply_motion` controller method — the keymap dispatch path for
/// Phase 3a of kryptic-sh/hjkl#69.
///
/// Maps each variant to the same internal primitives used by the engine FSM
/// so cursor, sticky column, scroll, and sync semantics are identical.
///
/// # Visual-mode post-motion sync audit (2026-05-13)
///
/// After `execute_motion`, two things are conditional on visual mode:
///
/// 1. **VisualBlock `block_vcol` sync** — `update_block_vcol(ed, &motion)` is
///    called when `mode == Mode::VisualBlock`.  This is replicated here via
///    `execute_motion_with_block_vcol` for every motion variant below.
///
/// 2. **`last_find` update** — `Motion::Find` is dispatched through
///    `Pending::Find → apply_find_char` (in hjkl-vim), which writes `last_find`
///    itself.  A post-motion `last_find` write here would be dead code.  The keymap
///    path writes `last_find` in `apply_find_char` (called from
///    `Editor::find_char`), so no gap exists here.
///
/// No VisualLine-specific or Visual-specific post-motion work exists in the
/// FSM: anchors (`visual_anchor`, `visual_line_anchor`, `block_anchor`) are
/// only written on mode-entry or `o`-swap, never on motion.  The `<`/`>`
/// mark update in `step()` fires only on visual→normal transition, not after
/// each motion.  There are **no further sync gaps** beyond the `block_vcol`
/// fix already applied above.
pub fn apply_motion_kind<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    kind: hjkl_engine::MotionKind,
    count: usize,
) {
    let count = count.max(1);
    let _handled = apply_horizontal_motion_kind(ed, kind, count)
        || apply_vertical_motion_kind(ed, kind, count)
        || apply_word_motion_kind(ed, kind, count)
        || apply_find_and_section_motion_kind(ed, kind, count)
        || apply_viewport_motion_kind(ed, kind, count);
    // `MotionKind` is `#[non_exhaustive]` and now lives in another crate, so
    // the engine can add a motion this FSM has never heard of. Ignoring it
    // is the honest response: a discipline cannot execute a motion it has
    // no binding for. Every variant that exists today is handled above.
}

#[derive(Clone, Copy)]
enum VerticalDirection {
    Down,
    Up,
}

#[derive(Clone, Copy)]
enum PageScroll {
    HalfDown,
    HalfUp,
    FullDown,
    FullUp,
}

fn apply_horizontal_motion_kind<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    kind: hjkl_engine::MotionKind,
    count: usize,
) -> bool {
    let (motion, effective_count) = match kind {
        hjkl_engine::MotionKind::CharLeft => (Motion::Left, count),
        hjkl_engine::MotionKind::CharRight => (Motion::Right, count),
        // `0`: first column of the current line.
        // count is ignored — matches vim `0` semantics.
        hjkl_engine::MotionKind::LineStart => (Motion::LineStart, 1),
        // `<Home>`: as `0`, but leaves a closed fold closed.
        hjkl_engine::MotionKind::Home => (Motion::Home, 1),
        // `^`: first non-blank column on the current line.
        // count is ignored — matches vim `^` semantics.
        hjkl_engine::MotionKind::FirstNonBlank => (Motion::FirstNonBlank, 1),
        // `[count]$` / `<End>`: move count-1 lines down then land
        // at the last character of the destination line.
        hjkl_engine::MotionKind::LineEnd => (Motion::LineEnd, count),
        _ => return false,
    };
    execute_motion_with_block_vcol(ed, motion, effective_count);
    true
}

fn apply_first_non_blank_vertical<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    count: usize,
    dir: VerticalDirection,
) {
    let folds = hjkl_engine::SnapshotFoldProvider::from_buffer(ed.buffer());
    let mut sticky = ed.sticky_col();
    let tabstop = ed.settings().tabstop;
    match dir {
        VerticalDirection::Down => {
            hjkl_engine::motions::move_down(ed.buffer_mut(), &folds, count, &mut sticky, tabstop);
        }
        VerticalDirection::Up => {
            hjkl_engine::motions::move_up(ed.buffer_mut(), &folds, count, &mut sticky, tabstop);
        }
    }
    ed.set_sticky_col(sticky);
    hjkl_engine::motions::move_first_non_blank(ed.buffer_mut());
    let pos = ed.cursor();
    ed.move_cursor(Move::Jump {
        row: pos.0,
        col: pos.1,
    });
    ed.sync_buffer_from_textarea();
}

fn apply_vertical_motion_kind<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    kind: hjkl_engine::MotionKind,
    count: usize,
) -> bool {
    let motion = match kind {
        hjkl_engine::MotionKind::LineDown => Motion::Down,
        hjkl_engine::MotionKind::LineUp => Motion::Up,
        hjkl_engine::MotionKind::FirstNonBlankDown => {
            // `+`: move down `count` lines then land on first non-blank.
            // Not a big-jump (no jump-list entry). The landed first
            // non-blank column becomes the sticky target — vim's `+` sets
            // curswant to where it lands (jump class). Mirrors
            // scroll_cursor_rows semantics but goes through the fold-aware
            // buffer motion path.
            apply_first_non_blank_vertical(ed, count, VerticalDirection::Down);
            return true;
        }
        hjkl_engine::MotionKind::FirstNonBlankUp => {
            // `-`: move up `count` lines then land on first non-blank.
            // Same pattern as FirstNonBlankDown, direction reversed.
            apply_first_non_blank_vertical(ed, count, VerticalDirection::Up);
            return true;
        }
        hjkl_engine::MotionKind::FirstNonBlankLine => Motion::FirstNonBlankLine,
        hjkl_engine::MotionKind::GotoLine => {
            // `G`: bare `G` → last line; `count G` → jump to line `count`.
            // apply_motion_kind normalises the raw count to count.max(1),
            // so count == 1 means "bare G" (last line) and count > 1
            // means "go to line N". execute_motion's FileBottom arm applies
            // the same `count > 1` check before calling move_bottom, so the
            // convention aligns: pass count straight through.
            // FileBottom is vertical — update_block_vcol is a no-op here
            // (preserves vcol), so the helper is safe to use.
            Motion::FileBottom
        }
        _ => return false,
    };
    execute_motion_with_block_vcol(ed, motion, count);
    true
}

fn apply_word_motion_kind<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    kind: hjkl_engine::MotionKind,
    count: usize,
) -> bool {
    let motion = match kind {
        hjkl_engine::MotionKind::WordForward => Motion::WordFwd,
        hjkl_engine::MotionKind::BigWordForward => Motion::BigWordFwd,
        hjkl_engine::MotionKind::WordBackward => Motion::WordBack,
        hjkl_engine::MotionKind::BigWordBackward => Motion::BigWordBack,
        hjkl_engine::MotionKind::WordEnd => Motion::WordEnd,
        hjkl_engine::MotionKind::BigWordEnd => Motion::BigWordEnd,
        _ => return false,
    };
    execute_motion_with_block_vcol(ed, motion, count);
    true
}

fn apply_find_and_section_motion_kind<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    kind: hjkl_engine::MotionKind,
    count: usize,
) -> bool {
    let motion = match kind {
        // `;` — repeat last f/F/t/T in the same direction.
        // execute_motion resolves FindRepeat via vim(ed).last_find;
        // no-op if no prior find exists (None arm returns early).
        hjkl_engine::MotionKind::FindRepeat => Motion::FindRepeat { reverse: false },
        // `,` — repeat last f/F/t/T in the reverse direction.
        // execute_motion resolves FindRepeat via vim(ed).last_find;
        // no-op if no prior find exists (None arm returns early).
        hjkl_engine::MotionKind::FindRepeatReverse => Motion::FindRepeat { reverse: true },
        // `%` — jump to the matching bracket.
        // count is passed through; engine-side matching_bracket handles
        // the no-match case as a no-op (cursor stays). Engine FSM arm
        // for `%` in parse_motion is kept intact for macro-replay.
        hjkl_engine::MotionKind::BracketMatch => Motion::MatchBracket,
        hjkl_engine::MotionKind::SectionBackward => Motion::SectionBackward,
        hjkl_engine::MotionKind::SectionForward => Motion::SectionForward,
        hjkl_engine::MotionKind::SectionEndBackward => Motion::SectionEndBackward,
        hjkl_engine::MotionKind::SectionEndForward => Motion::SectionEndForward,
        _ => return false,
    };
    execute_motion_with_block_vcol(ed, motion, count);
    true
}

fn apply_page_scroll<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    scroll: PageScroll,
    count: usize,
) {
    let delta = match scroll {
        PageScroll::HalfDown => ed.viewport_half_rows(count) as isize,
        PageScroll::HalfUp => -(ed.viewport_half_rows(count) as isize),
        PageScroll::FullDown => ed.viewport_full_rows(count) as isize,
        PageScroll::FullUp => -(ed.viewport_full_rows(count) as isize),
    };
    ed.scroll_cursor_rows(delta);
}

fn apply_viewport_motion_kind<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    kind: hjkl_engine::MotionKind,
    count: usize,
) -> bool {
    let motion = match kind {
        // `H` — cursor to top of visible viewport, then count-1 rows down.
        // Engine FSM arm for `H` in parse_motion is kept intact for macro-replay.
        hjkl_engine::MotionKind::ViewportTop => Motion::ViewportTop,
        // `M` — cursor to middle of visible viewport; count ignored.
        // Engine FSM arm for `M` in parse_motion is kept intact for macro-replay.
        hjkl_engine::MotionKind::ViewportMiddle => Motion::ViewportMiddle,
        // `L` — cursor to bottom of visible viewport, then count-1 rows up.
        // Engine FSM arm for `L` in parse_motion is kept intact for macro-replay.
        hjkl_engine::MotionKind::ViewportBottom => Motion::ViewportBottom,
        hjkl_engine::MotionKind::HalfPageDown => {
            // `<C-d>` — half page down, count multiplies the distance.
            // Calls scroll_cursor_rows directly rather than adding a Motion enum
            // variant, keeping engine Motion churn minimal.
            apply_page_scroll(ed, PageScroll::HalfDown, count);
            return true;
        }
        hjkl_engine::MotionKind::HalfPageUp => {
            // `<C-u>` — half page up, count multiplies the distance.
            // Direct call mirrors the FSM Ctrl-u arm. No new Motion variant.
            apply_page_scroll(ed, PageScroll::HalfUp, count);
            return true;
        }
        hjkl_engine::MotionKind::FullPageDown => {
            // `<C-f>` — full page down (2-line overlap), count multiplies.
            // Direct call mirrors the FSM Ctrl-f arm. No new Motion variant.
            apply_page_scroll(ed, PageScroll::FullDown, count);
            return true;
        }
        hjkl_engine::MotionKind::FullPageUp => {
            // `<C-b>` — full page up (2-line overlap), count multiplies.
            // Direct call mirrors the FSM Ctrl-b arm. No new Motion variant.
            apply_page_scroll(ed, PageScroll::FullUp, count);
            return true;
        }
        _ => return false,
    };
    execute_motion_with_block_vcol(ed, motion, count);
    true
}
/// Which of the three `Move` curswant classes a plain motion belongs to
/// (`docs/backlog/cursor-move-migration.md`). Each variant names its own
/// curswant semantics,
/// replacing the old post-hoc `apply_sticky_col` catch-all;
/// `execute_motion` re-moves the landed cursor through the matching `Move`
/// variant.
///
/// There is deliberately no `Raw` class: `Move::Raw` is for pure
/// repositions owned by surrounding code (operator park/restore, host
/// state sync), and no plain motion is one — every motion either preserves
/// the sticky column (Vertical) or syncs it to the landed column (Jump /
/// Horizontal). The match below is exhaustive, so a Motion variant added
/// later must be classified here to compile.
///
/// See [`hjkl_engine::Move`] for the semantics of each class.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MotionClass {
    /// `j` / `k` and their screen-line equivalents — preserve the sticky
    /// column across rows.
    Vertical,
    /// Explicit jumps — the landing column is a target, not a relative
    /// step; vim resets curswant to the landed column.
    Jump,
    /// Relative moves within a row (or a row-relative target like `$`, `^`,
    /// `f`) — sticky tracks the landed column.
    Horizontal,
}

fn motion_class(motion: &Motion) -> MotionClass {
    use MotionClass::*;
    match motion {
        // Vertical: only these preserve the sticky column. Everything else
        // (search, gg / G, word jumps, ...) lands at the match's own column
        // so the sticky value syncs to the new cursor column.
        Motion::Up | Motion::Down | Motion::ScreenUp | Motion::ScreenDown => Vertical,
        // Jump: explicit target landings — `gg`/`G`, `%`, `[(`/`])`,
        // `*`/`#`, `n`/`N`, `H`/`M`/`L`, `{`/`}`, `(`/`)`, `[[`/`]]`/
        // `[]`/`][`, and the first-non-blank linewise motions `+`/`-`/`_`
        // (vim sets curswant to the landed first-non-blank column).
        Motion::FileTop
        | Motion::FileBottom
        | Motion::MatchBracket
        | Motion::UnmatchedBracket { .. }
        | Motion::WordAtCursor { .. }
        | Motion::SearchNext { .. }
        | Motion::ViewportTop
        | Motion::ViewportMiddle
        | Motion::ViewportBottom
        | Motion::ParagraphPrev
        | Motion::ParagraphNext
        | Motion::SentencePrev
        | Motion::SentenceNext
        | Motion::SectionBackward
        | Motion::SectionForward
        | Motion::SectionEndBackward
        | Motion::SectionEndForward
        | Motion::FirstNonBlankNextLine
        | Motion::FirstNonBlankPrevLine
        | Motion::FirstNonBlankLine => Jump,
        // Horizontal: moves whose landed column is the sticky target on the
        // same row. `FindRepeat` is resolved to `Find` (or the sneak
        // early-return) before it ever reaches the classifier.
        Motion::Left
        | Motion::Right
        | Motion::SpaceFwd
        | Motion::BackspaceBack
        | Motion::WordFwd
        | Motion::BigWordFwd
        | Motion::WordBack
        | Motion::BigWordBack
        | Motion::WordEnd
        | Motion::BigWordEnd
        | Motion::ChangeWordEnd { .. }
        | Motion::WordEndBack
        | Motion::BigWordEndBack
        | Motion::LineStart
        | Motion::Home
        | Motion::FirstNonBlank
        | Motion::LineEnd
        | Motion::Find { .. }
        | Motion::FindRepeat { .. }
        | Motion::LastNonBlank
        | Motion::LineMiddle
        | Motion::ScreenLineMiddle
        | Motion::ScreenLineStart
        | Motion::ScreenLineFirstNonBlank
        | Motion::ScreenLineEnd
        | Motion::GotoColumn => Horizontal,
        #[cfg(not(hjkl_exhaustive))]
        _ => Horizontal,
        // No Motion variant classifies Raw — see the enum docs.
    }
}
/// Vim's `foldOpenCursor()` as `'foldopen'` runs it after a command: open
/// every closed fold holding the cursor row. Vim only does this for a command
/// typed in Normal mode — not under an operator (callers on an operator path
/// never get here), not in Visual, and not while `@q` replays keys
/// (`KeyTyped` is false there) — so the gate lives here, once.
pub fn foldopen_cursor<H: hjkl_engine::types::Host>(ed: &mut Editor<hjkl_buffer::View, H>) {
    let st = vim(ed);
    if st.mode != Mode::Normal || st.replaying_macro {
        return;
    }
    let row = ed.cursor().0;
    ed.buffer_mut().open_folds_containing(row);
}
/// Whether vim's default `'foldopen'` (`block,hor,mark,percent,quickfix,
/// search,tag,undo`) opens the folds under the cursor once `motion` finishes
/// as a Normal-mode command. Each arm is the flag vim's own handler checks;
/// `succeeded` is the handler's success test, as `execute_motion` reads it
/// back (mostly "the cursor moved"), which is why a failed `l` at the end of
/// a line opens nothing. Measured against nvim 0.12.5:
/// `ge`/`gE`, `g_`, `gm`/`gM`, `|`, `H`/`M`/`L`, `+`/`-`/`_`, `gg`/`G` and
/// `j`/`k` leave the fold closed, and so do `g0` / `g^` / `g$`.
fn motion_opens_fold(motion: &Motion, count: usize, succeeded: bool) -> bool {
    match motion {
        // `hor`: `nv_beginline()` succeeds without moving, and so does
        // `nv_dollar()` unless a count runs it off the end of the buffer.
        Motion::LineStart | Motion::FirstNonBlank => true,
        // `percent`: a `%` that finds no bracket still opens the fold under
        // the cursor in nvim 0.12.5 (`zfj%j` from a bracket-less line ends
        // below the fold's first line).
        Motion::MatchBracket => true,
        Motion::LineEnd => succeeded || count == 1,
        // `hor`.
        Motion::Left
        | Motion::Right
        | Motion::SpaceFwd
        | Motion::BackspaceBack
        | Motion::WordFwd
        | Motion::BigWordFwd
        | Motion::WordBack
        | Motion::BigWordBack
        | Motion::WordEnd
        | Motion::BigWordEnd
        | Motion::Find { .. }
        | Motion::FindRepeat { .. }
        // `block`.
        | Motion::UnmatchedBracket { .. }
        | Motion::ParagraphPrev
        | Motion::ParagraphNext
        | Motion::SentencePrev
        | Motion::SentenceNext
        | Motion::SectionBackward
        | Motion::SectionForward
        | Motion::SectionEndBackward
        | Motion::SectionEndForward
        // `search`.
        | Motion::WordAtCursor { .. }
        | Motion::SearchNext { .. } => succeeded,
        Motion::Up
        | Motion::Down
        | Motion::ScreenUp
        | Motion::ScreenDown
        | Motion::ChangeWordEnd { .. }
        | Motion::WordEndBack
        | Motion::BigWordEndBack
        | Motion::FileTop
        | Motion::FileBottom
        | Motion::ViewportTop
        | Motion::ViewportMiddle
        | Motion::ViewportBottom
        | Motion::LastNonBlank
        | Motion::LineMiddle
        | Motion::ScreenLineMiddle
        | Motion::ScreenLineStart
        | Motion::ScreenLineFirstNonBlank
        | Motion::ScreenLineEnd
        | Motion::FirstNonBlankNextLine
        | Motion::FirstNonBlankPrevLine
        | Motion::FirstNonBlankLine
        | Motion::Home
        | Motion::GotoColumn => false,
        #[cfg(not(hjkl_exhaustive))]
        _ => false,
    }
}
