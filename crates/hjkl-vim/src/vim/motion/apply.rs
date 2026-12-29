//! Cursor application for each `Motion` variant.

use super::super::state::{
    MAX_COUNT,
    last_content_row,
};
use super::find_bracket::{
    find_char_on_line,
    goto_unmatched_bracket,
    matching_bracket,
};
use super::screen::{
    screen_line_span,
    screen_text_width,
};
use super::search::word_at_cursor_search;
use crate::vim_state::{
    vim,
    vim_mut,
};
use hjkl_engine::Editor;
use hjkl_engine::buf_helpers::{
    buf_line,
    buf_line_chars,
    buf_set_cursor_rc,
};
use hjkl_vim_types::Motion;

/// The `cursor_down(count - 1)` that vim's `nv_dollar` and `g_` run before
/// moving along the line; false when it fails, which aborts the command.
/// It fails only on the last line: a count that overshoots the buffer still
/// succeeds, clamped (`5$` on three rows lands on row 2). Without this, `2$`
/// on a one-line buffer moved to the line end and `2C` / `2D` emptied the
/// line, where vim does nothing at all.
fn count_lines_down<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    count: usize,
) -> bool {
    if count <= 1 {
        return true;
    }
    if ed.cursor().0 >= last_content_row(ed) {
        return false;
    }
    let folds = hjkl_engine::SnapshotFoldProvider::from_buffer(ed.buffer());
    let mut sticky = ed.sticky_col();
    let tabstop = ed.settings().tabstop;
    hjkl_engine::motions::move_down(ed.buffer_mut(), &folds, count - 1, &mut sticky, tabstop);
    ed.set_sticky_col(sticky);
    true
}
pub fn apply_motion_cursor<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    motion: &Motion,
    count: usize,
) {
    apply_motion_cursor_ctx(ed, motion, count, false)
}
pub fn apply_motion_cursor_ctx<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    motion: &Motion,
    count: usize,
    as_operator: bool,
) {
    // Clamp the count where it fans out into the per-motion `0..count` walk.
    // Two bounds:
    //  - vim's documented ceiling (`:h count`) for folded counts; and
    //  - the buffer's character count, since a motion can never make progress
    //    past the end of the buffer — without this a pathological prefix
    //    (`999999999w`, `<big>dw`) would spin the walk up to ~1e9 times,
    //    freezing the UI, even though the result is identical to stopping at
    //    the buffer edge.
    let count = count
        .min(MAX_COUNT)
        .min(ed.buffer().rope().len_chars().saturating_add(1));
    match motion {
        Motion::Left => apply_char_motion(ed, CharMotion::Left, count, as_operator),
        Motion::Right => apply_char_motion(ed, CharMotion::Right, count, as_operator),
        Motion::SpaceFwd => apply_char_motion(ed, CharMotion::SpaceFwd, count, as_operator),
        Motion::BackspaceBack => {
            apply_char_motion(ed, CharMotion::BackspaceBack, count, as_operator);
        }
        Motion::Up => apply_vertical_motion(ed, VerticalMotion::Up, count),
        Motion::Down => apply_vertical_motion(ed, VerticalMotion::Down, count),
        Motion::ScreenUp => apply_vertical_motion(ed, VerticalMotion::ScreenUp, count),
        Motion::ScreenDown => apply_vertical_motion(ed, VerticalMotion::ScreenDown, count),
        Motion::WordFwd => {
            apply_word_motion(ed, WordMotion::Fwd { big: false }, count, as_operator);
        }
        Motion::BigWordFwd => {
            apply_word_motion(ed, WordMotion::Fwd { big: true }, count, as_operator);
        }
        Motion::WordBack => {
            apply_word_motion(ed, WordMotion::Back { big: false }, count, as_operator);
        }
        Motion::BigWordBack => {
            apply_word_motion(ed, WordMotion::Back { big: true }, count, as_operator);
        }
        Motion::WordEnd => {
            apply_word_motion(
                ed,
                WordMotion::End {
                    big: false,
                    stop: false,
                },
                count,
                as_operator,
            );
        }
        Motion::BigWordEnd => {
            apply_word_motion(
                ed,
                WordMotion::End {
                    big: true,
                    stop: false,
                },
                count,
                as_operator,
            );
        }
        Motion::ChangeWordEnd { big } => {
            apply_word_motion(
                ed,
                WordMotion::End {
                    big: *big,
                    stop: true,
                },
                count,
                as_operator,
            );
        }
        Motion::WordEndBack => {
            apply_word_motion(ed, WordMotion::EndBack { big: false }, count, as_operator);
        }
        Motion::BigWordEndBack => {
            apply_word_motion(ed, WordMotion::EndBack { big: true }, count, as_operator);
        }
        Motion::LineStart | Motion::Home => {
            apply_line_motion(ed, LineMotion::Start, count, as_operator);
        }
        Motion::FirstNonBlank => {
            apply_line_motion(ed, LineMotion::FirstNonBlank, count, as_operator);
        }
        Motion::LineEnd => apply_line_motion(ed, LineMotion::End, count, as_operator),
        Motion::LastNonBlank => {
            apply_line_motion(ed, LineMotion::LastNonBlank, count, as_operator);
        }
        Motion::LineMiddle => apply_line_motion(ed, LineMotion::Middle, count, as_operator),
        Motion::GotoColumn => apply_line_motion(ed, LineMotion::GotoColumn, count, as_operator),
        Motion::FileTop => apply_file_motion(ed, false, count),
        Motion::FileBottom => apply_file_motion(ed, true, count),
        Motion::Find { ch, forward, till } => {
            apply_find_motion(ed, *ch, *forward, *till, count);
        }
        Motion::FindRepeat { .. } => {} // already resolved upstream
        Motion::MatchBracket => {
            let _ = matching_bracket(ed);
        }
        Motion::UnmatchedBracket { forward, open } => {
            goto_unmatched_bracket(ed, *forward, *open, count);
        }
        Motion::WordAtCursor {
            forward,
            whole_word,
        } => {
            word_at_cursor_search(ed, *forward, *whole_word, count);
        }
        Motion::SearchNext { reverse } => apply_search_next(ed, *reverse, count),
        Motion::ViewportTop => apply_viewport_motion(ed, ViewportMotion::Top, count),
        Motion::ViewportMiddle => apply_viewport_motion(ed, ViewportMotion::Middle, count),
        Motion::ViewportBottom => apply_viewport_motion(ed, ViewportMotion::Bottom, count),
        Motion::ScreenLineMiddle => {
            apply_screen_line_motion(ed, ScreenLineMotion::Middle, count, as_operator);
        }
        Motion::ScreenLineStart => {
            apply_screen_line_motion(ed, ScreenLineMotion::Start, count, as_operator);
        }
        Motion::ScreenLineFirstNonBlank => {
            apply_screen_line_motion(ed, ScreenLineMotion::FirstNonBlank, count, as_operator);
        }
        Motion::ScreenLineEnd => {
            apply_screen_line_motion(ed, ScreenLineMotion::End, count, as_operator);
        }
        Motion::ParagraphPrev => {
            hjkl_engine::motions::move_paragraph_prev(ed.buffer_mut(), count);
        }
        Motion::ParagraphNext => {
            hjkl_engine::motions::move_paragraph_next(ed.buffer_mut(), count);
        }
        Motion::SentencePrev => apply_sentence_motion(ed, false, count, as_operator),
        Motion::SentenceNext => apply_sentence_motion(ed, true, count, as_operator),
        Motion::SectionBackward => {
            hjkl_engine::motions::move_section_backward(ed.buffer_mut(), count);
        }
        Motion::SectionForward => {
            hjkl_engine::motions::move_section_forward(ed.buffer_mut(), count);
        }
        Motion::SectionEndBackward => {
            hjkl_engine::motions::move_section_end_backward(ed.buffer_mut(), count);
        }
        Motion::SectionEndForward => {
            hjkl_engine::motions::move_section_end_forward(ed.buffer_mut(), count);
        }
        Motion::FirstNonBlankNextLine => {
            apply_first_non_blank_line_motion(ed, LinewiseFirstNonBlank::Next, count);
        }
        Motion::FirstNonBlankPrevLine => {
            apply_first_non_blank_line_motion(ed, LinewiseFirstNonBlank::Prev, count);
        }
        Motion::FirstNonBlankLine => {
            apply_first_non_blank_line_motion(ed, LinewiseFirstNonBlank::Current, count);
        }
        #[cfg(not(hjkl_exhaustive))]
        _ => {}
    }
}

// ─── Motion family helpers for `apply_motion_cursor_ctx` ────────────────────

enum CharMotion {
    Left,
    Right,
    SpaceFwd,
    BackspaceBack,
}

fn apply_char_motion<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    kind: CharMotion,
    count: usize,
    as_operator: bool,
) {
    match kind {
        CharMotion::Left => {
            // `h` — View clamps at col 0 (no wrap), matching vim.
            hjkl_engine::motions::move_left(ed.buffer_mut(), count);
        }
        CharMotion::Right => {
            // `l` — operator-motion context (`dl`/`cl`/`yl`) is allowed
            // one past the last char so the range includes it, and so is
            // Visual mode (vim's `nv_right` `past_line`), where the NUL
            // selects the line break; Normal mode clamps at the last char.
            if as_operator || vim(ed).is_visual() {
                hjkl_engine::motions::move_right_to_end(ed.buffer_mut(), count);
            } else {
                hjkl_engine::motions::move_right_in_line(ed.buffer_mut(), count);
            }
        }
        CharMotion::SpaceFwd => {
            // `<Space>` — wraps to next line at EOL in cursor context; mid-line
            // char delete like `l` under an operator (`d<Space>`).
            if as_operator {
                hjkl_engine::motions::move_right_to_end(ed.buffer_mut(), count);
            } else {
                hjkl_engine::motions::move_space_fwd(ed.buffer_mut(), count);
            }
        }
        CharMotion::BackspaceBack => {
            // `<BS>` — wraps to prev line's last char at BOL in cursor context;
            // mid-line char move like `h` under an operator (`d<BS>`).
            if as_operator {
                hjkl_engine::motions::move_left(ed.buffer_mut(), count);
            } else {
                hjkl_engine::motions::move_backspace_back(ed.buffer_mut(), count);
            }
        }
    }
}

enum VerticalMotion {
    Up,
    Down,
    ScreenUp,
    ScreenDown,
}

fn apply_vertical_motion<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    kind: VerticalMotion,
    count: usize,
) {
    let folds = hjkl_engine::SnapshotFoldProvider::from_buffer(ed.buffer());
    let mut sticky = ed.sticky_col();
    let tabstop = ed.settings().tabstop;
    match kind {
        VerticalMotion::Up => {
            // Final col is clamped by the `Move::Vertical` re-move in
            // `execute_motion` below — push the post-move row to the
            // textarea and let the vertical clamp finish the work.
            hjkl_engine::motions::move_up(ed.buffer_mut(), &folds, count, &mut sticky, tabstop);
        }
        VerticalMotion::Down => {
            hjkl_engine::motions::move_down(ed.buffer_mut(), &folds, count, &mut sticky, tabstop);
        }
        VerticalMotion::ScreenUp => {
            let v = *ed.host().viewport();
            hjkl_engine::motions::move_screen_up(
                ed.buffer_mut(),
                &folds,
                &v,
                count,
                &mut sticky,
                tabstop,
            );
        }
        VerticalMotion::ScreenDown => {
            let v = *ed.host().viewport();
            hjkl_engine::motions::move_screen_down(
                ed.buffer_mut(),
                &folds,
                &v,
                count,
                &mut sticky,
                tabstop,
            );
        }
    }
    ed.set_sticky_col(sticky);
}

enum WordMotion {
    Fwd { big: bool },
    Back { big: bool },
    End { big: bool, stop: bool },
    EndBack { big: bool },
}

fn apply_word_motion<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    kind: WordMotion,
    count: usize,
    as_operator: bool,
) {
    let iskeyword = ed.settings().iskeyword.clone();
    match kind {
        WordMotion::Fwd { big } => {
            let folds = hjkl_engine::SnapshotFoldProvider::from_buffer(ed.buffer());
            hjkl_engine::motions::move_word_fwd(ed.buffer_mut(), &folds, big, count, &iskeyword);
            // Cursor context: clamp to the last char of the line so a counted
            // `w` past EOF never lands past the last character.
            if !as_operator {
                let (row, col) = ed.cursor();
                let line_len = buf_line_chars(ed.buffer(), row);
                if col > line_len.saturating_sub(1) {
                    ed.jump_cursor(row, line_len.saturating_sub(1));
                }
            }
        }
        WordMotion::Back { big } => {
            let folds = hjkl_engine::SnapshotFoldProvider::from_buffer(ed.buffer());
            hjkl_engine::motions::move_word_back(ed.buffer_mut(), &folds, big, count, &iskeyword);
        }
        WordMotion::End { big, stop } => {
            let folds = hjkl_engine::SnapshotFoldProvider::from_buffer(ed.buffer());
            hjkl_engine::motions::move_word_end(
                ed.buffer_mut(),
                &folds,
                big,
                count,
                stop,
                &iskeyword,
            );
        }
        WordMotion::EndBack { big } => {
            hjkl_engine::motions::move_word_end_back(ed.buffer_mut(), big, count, &iskeyword);
        }
    }
}

enum LineMotion {
    Start,
    FirstNonBlank,
    End,
    LastNonBlank,
    Middle,
    GotoColumn,
}

fn apply_line_motion<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    kind: LineMotion,
    count: usize,
    as_operator: bool,
) {
    match kind {
        LineMotion::Start => {
            hjkl_engine::motions::move_line_start(ed.buffer_mut());
        }
        LineMotion::FirstNonBlank => {
            hjkl_engine::motions::move_first_non_blank(ed.buffer_mut());
        }
        LineMotion::End => {
            // `[count]$`: move count-1 lines down, then to line end.
            // Vim normal-mode `$` lands on the last char, not one past it;
            // Visual mode lands on the NUL, so `v$` takes the line break.
            if count_lines_down(ed, count) {
                if vim(ed).is_visual() && !as_operator {
                    let row = ed.cursor().0;
                    let len = buf_line_chars(ed.buffer(), row);
                    buf_set_cursor_rc(ed.buffer_mut(), row, len);
                } else {
                    hjkl_engine::motions::move_line_end(ed.buffer_mut());
                }
            }
        }
        LineMotion::LastNonBlank => {
            // `[count]g_`: count-1 lines down, as `$`.
            if count_lines_down(ed, count) {
                hjkl_engine::motions::move_last_non_blank(ed.buffer_mut());
            }
        }
        LineMotion::Middle => {
            let row = ed.cursor().0;
            let line_chars = buf_line_chars(ed.buffer(), row);
            // Vim's `gM`: column = floor(chars / 2). Empty / single-char
            // lines stay at col 0.
            let target = line_chars / 2;
            ed.jump_cursor(row, target);
        }
        LineMotion::GotoColumn => {
            hjkl_engine::motions::move_goto_column(ed.buffer_mut(), count);
        }
    }
}

fn apply_file_motion<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    bottom: bool,
    count: usize,
) {
    if bottom {
        // `count G` jumps to line `count`; bare `G` lands at
        // the buffer bottom (`View::move_bottom(0)`).
        if count > 1 {
            hjkl_engine::motions::move_bottom(ed.buffer_mut(), count);
        } else {
            hjkl_engine::motions::move_bottom(ed.buffer_mut(), 0);
        }
    } else {
        // `count gg` jumps to line `count` (first non-blank);
        // bare `gg` lands at the top.
        if count > 1 {
            hjkl_engine::motions::move_bottom(ed.buffer_mut(), count);
        } else {
            hjkl_engine::motions::move_top(ed.buffer_mut());
        }
    }
}

fn apply_find_motion<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    ch: char,
    forward: bool,
    till: bool,
    count: usize,
) {
    // Skip an adjacent target when this is a `;`/`,` repeat, and on the
    // 2nd..Nth step of a counted `t`/`T` (the cursor lands one cell
    // short each time, so a naive repeat would stick).
    // vim's `searchc` fails when the line holds fewer than `count`
    // targets, and the cursor stays where it started rather than on
    // the last target found (`3fx` on "xaxbxc" from column 0).
    let repeat = std::mem::take(&mut vim_mut(ed).find_repeat_skip);
    let start = ed.cursor();
    for i in 0..count {
        let skip_adjacent = repeat || i > 0;
        if !find_char_on_line(ed, ch, forward, till, skip_adjacent) {
            buf_set_cursor_rc(ed.buffer_mut(), start.0, start.1);
            break;
        }
    }
}

fn apply_search_next<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    reverse: bool,
    count: usize,
) {
    // Re-push the last query so the buffer's search state is
    // correct even if the host happened to clear it (e.g. while
    // a Visual mode draw was in progress).
    if let Some(pattern) = ed.last_search_pattern() {
        ed.push_search_pattern(&pattern);
    }
    if ed.search_state().pattern.is_none() {
        return;
    }
    // `n` repeats the last search in its committed direction;
    // `N` inverts. So a `?` search makes `n` walk backward and
    // `N` walk forward.
    let forward = ed.last_search_forward() != reverse;
    // The last search's offset (`/pat/e`) applies again.
    let offset = ed.last_search_offset();
    crate::search_prompt::search_with_offset(ed, forward, offset.as_deref(), count);
}

enum ViewportMotion {
    Top,
    Middle,
    Bottom,
}

fn apply_viewport_motion<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    kind: ViewportMotion,
    count: usize,
) {
    let v = *ed.host().viewport();
    match kind {
        ViewportMotion::Top => {
            hjkl_engine::motions::move_viewport_top(ed.buffer_mut(), &v, count.saturating_sub(1));
        }
        ViewportMotion::Middle => {
            hjkl_engine::motions::move_viewport_middle(ed.buffer_mut(), &v);
        }
        ViewportMotion::Bottom => {
            hjkl_engine::motions::move_viewport_bottom(
                ed.buffer_mut(),
                &v,
                count.saturating_sub(1),
            );
        }
    }
}

enum ScreenLineMotion {
    Middle,
    Start,
    FirstNonBlank,
    End,
}

fn apply_screen_line_motion<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    kind: ScreenLineMotion,
    count: usize,
    as_operator: bool,
) {
    match kind {
        ScreenLineMotion::Middle => {
            // Vim's `gm`: half the text width past the screen line's start
            // (where `g0` goes), clamped to the last char of the line.
            let row = ed.cursor().0;
            let width = usize::from(screen_text_width(ed));
            let last = buf_line_chars(ed.buffer(), row).saturating_sub(1);
            let target = (screen_line_span(ed).0 + width / 2).min(last);
            ed.jump_cursor(row, target);
        }
        ScreenLineMotion::Start => {
            let row = ed.cursor().0;
            ed.jump_cursor(row, screen_line_span(ed).0);
        }
        ScreenLineMotion::FirstNonBlank => {
            // vim steps right over blanks with `oneright`, which never goes
            // past the line's last character.
            let row = ed.cursor().0;
            let line: Vec<char> = buf_line(ed.buffer(), row)
                .unwrap_or_default()
                .chars()
                .collect();
            let start = screen_line_span(ed).0;
            let target = (start..line.len())
                .find(|&c| !matches!(line[c], ' ' | '\t'))
                .unwrap_or_else(|| line.len().saturating_sub(1));
            ed.jump_cursor(row, target);
        }
        ScreenLineMotion::End => {
            // `[count]g$`: count-1 screen lines down first; unlike `$`,
            // running out of lines still moves along the last one.
            if count > 1 {
                apply_motion_cursor_ctx(ed, &Motion::ScreenDown, count - 1, as_operator);
            }
            let row = ed.cursor().0;
            let len = buf_line_chars(ed.buffer(), row);
            let (start, end) = screen_line_span(ed);
            let width = usize::from(screen_text_width(ed));
            // vim aims at the screen line's last cell; past the line's end
            // that is the NUL in Visual, as `v$` takes it.
            let past_end = end == len && (width == 0 || end - start < width);
            if past_end && vim(ed).is_visual() && !as_operator {
                buf_set_cursor_rc(ed.buffer_mut(), row, len);
            } else {
                ed.jump_cursor(row, end.saturating_sub(1).max(start));
            }
        }
    }
}

fn apply_sentence_motion<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    forward: bool,
    count: usize,
    as_operator: bool,
) {
    if forward {
        // A `)` landing on the NUL past a line's end steps back onto the
        // last character in Normal mode (vim's `adjust_cursor`) and stays
        // on it in Visual, as `$` does.
        if let Some((row, col)) = crate::vim::text_object::sentence_forward(ed, count) {
            let on_nul = col > 0 && col == buf_line_chars(ed.buffer(), row);
            if on_nul && vim(ed).is_visual() && !as_operator {
                buf_set_cursor_rc(ed.buffer_mut(), row, col);
            } else {
                ed.jump_cursor(row, if on_nul { col - 1 } else { col });
            }
        }
    } else {
        // `(` / `)` are all-or-nothing under a count: vim's `findsent` returns
        // FAIL as soon as one repetition has nowhere left to go, and
        // `nv_brace` then beeps with the cursor untouched. Moving as far as
        // possible is what made `2)` on a single sentence-less line land on
        // the last char instead of staying put.
        if let Some((row, col)) = crate::vim::text_object::sentence_backward(ed, count) {
            ed.jump_cursor(row, col);
        }
    }
}

enum LinewiseFirstNonBlank {
    Next,
    Prev,
    Current,
}

fn apply_first_non_blank_line_motion<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    kind: LinewiseFirstNonBlank,
    count: usize,
) {
    use hjkl_engine::types::FoldProvider;

    // `+` / `<CR>` / `-` move with vim's `cursor_down` / `cursor_up`: a
    // closed fold counts as one line, a count past the edge stops there,
    // and the motion fails only when no line is left below / above the
    // cursor's fold. `[count]_` is `cursor_down(count - 1)` (vim's
    // `nv_lineop`), so a bare `_` stays on its line.
    let (down, count) = match kind {
        LinewiseFirstNonBlank::Next => (true, count),
        LinewiseFirstNonBlank::Prev => (false, count),
        LinewiseFirstNonBlank::Current if count <= 1 => {
            hjkl_engine::motions::move_first_non_blank(ed.buffer_mut());
            return;
        }
        LinewiseFirstNonBlank::Current => (true, count - 1),
    };
    let folds = hjkl_engine::SnapshotFoldProvider::from_buffer(ed.buffer());
    let mut row = ed.cursor().0;
    // `cursor_up` starts from the first line of the cursor's fold.
    if !down
        && folds.is_row_hidden(row)
        && let Some(first) = folds.prev_visible_row(row)
    {
        row = first;
        let col = ed.cursor().1;
        buf_set_cursor_rc(ed.buffer_mut(), row, col);
    }
    let has_line = if down {
        folds
            .next_visible_row(row, last_content_row(ed) + 1)
            .is_some()
    } else {
        folds.prev_visible_row(row).is_some()
    };
    if has_line {
        let mut sticky = ed.sticky_col();
        let tabstop = ed.settings().tabstop;
        if down {
            hjkl_engine::motions::move_down(ed.buffer_mut(), &folds, count, &mut sticky, tabstop);
        } else {
            hjkl_engine::motions::move_up(ed.buffer_mut(), &folds, count, &mut sticky, tabstop);
        }
        hjkl_engine::motions::move_first_non_blank(ed.buffer_mut());
    }
}
pub fn move_first_non_whitespace<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
) {
    // Some call sites invoke this right after `dd` / `<<` / `>>` etc
    // mutates the textarea content, so the migration buffer hasn't
    // seen the new lines OR new cursor yet. Mirror the full content
    // across before delegating, then push the result back so the
    // textarea reflects the resolved column too.
    ed.sync_buffer_content_from_textarea();
    hjkl_engine::motions::move_first_non_blank(ed.buffer_mut());
}
/// Where `I` starts inserting: before the first non-blank, or — on a row that
/// is all whitespace — after it. That is vim's `beginline(BL_WHITE)` without
/// the `BL_FIX` that keeps `^` on the row's last char.
pub fn move_to_insert_start<H: hjkl_engine::types::Host>(ed: &mut Editor<hjkl_buffer::View, H>) {
    move_first_non_whitespace(ed);
    let row = ed.cursor().0;
    let line = buf_line(ed.buffer(), row).unwrap_or_default();
    if !line.is_empty() && line.chars().all(super::super::vim_buf::is_vim_white) {
        buf_set_cursor_rc(ed.buffer_mut(), row, line.chars().count());
    }
}
/// Clamp the buffer cursor to normal-mode valid position: col may not
/// exceed `line.chars().count().saturating_sub(1)` (or 0 on an empty
/// line). Vim applies this clamp on every return to Normal mode after an
/// operator or Esc-from-insert.
pub fn clamp_cursor_to_normal_mode<H: hjkl_engine::types::Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
) {
    let (row, col) = ed.cursor();
    let line_chars = buf_line_chars(ed.buffer(), row);
    let max_col = line_chars.saturating_sub(1);
    if col > max_col {
        buf_set_cursor_rc(ed.buffer_mut(), row, max_col);
    }
}
