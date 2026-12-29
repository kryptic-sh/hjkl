//! Vim FSM: Visual-mode text-object extension (`i<ch>` / `a<ch>`).

use crate::vim::{
    Pos,
    RangeKind,
    TextObject,
    VisualTextObject,
};
use hjkl_engine::types::Host;
use hjkl_engine::{
    Editor,
    FsmMode,
    VimMode,
};

pub fn visual_text_obj_extend_counted<H: Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    ch: char,
    inner: bool,
    count: usize,
) {
    let count = count.max(1);
    let Some(obj) = crate::vim::text_object_from_char(ch) else {
        return;
    };
    let handled = match obj {
        TextObject::Bracket(open) => extend_bracket(ed, open, inner, count),
        TextObject::XmlTag => extend_tag(ed, inner, count),
        TextObject::Word { big } => extend_word(ed, inner, big, count),
        TextObject::Sentence => extend_sentence(ed, inner, count),
        TextObject::Paragraph => extend_paragraph(ed, inner, count),
        TextObject::Quote(_) => false,
    };
    if !handled {
        extend_range_fallback(ed, obj, inner, count);
    }
}

fn visual_or_block_anchor<H: Host>(ed: &Editor<hjkl_buffer::View, H>) -> Option<Pos> {
    match crate::vim_state::vim(ed).mode {
        FsmMode::Visual => Some(crate::vim_state::vim(ed).visual_anchor),
        FsmMode::VisualBlock => Some(crate::vim_state::vim(ed).block_anchor),
        FsmMode::Normal | FsmMode::Insert | FsmMode::VisualLine => None,
    }
}

fn visual_char_or_line_anchor<H: Host>(ed: &Editor<hjkl_buffer::View, H>) -> Option<Pos> {
    match crate::vim_state::vim(ed).mode {
        FsmMode::Visual | FsmMode::VisualLine => Some(crate::vim_state::vim(ed).visual_anchor),
        FsmMode::Normal | FsmMode::Insert | FsmMode::VisualBlock => None,
    }
}

fn is_one_cell_selection<H: Host>(ed: &Editor<hjkl_buffer::View, H>) -> bool {
    match crate::vim_state::vim(ed).mode {
        FsmMode::Visual | FsmMode::VisualLine => {
            crate::vim_state::vim(ed).visual_anchor == ed.cursor()
        }
        FsmMode::VisualBlock => crate::vim_state::vim(ed).block_anchor == ed.cursor(),
        FsmMode::Normal | FsmMode::Insert => false,
    }
}

fn set_charwise_selection<H: Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    anchor: Pos,
    cursor: Pos,
) {
    crate::vim_state::vim_mut(ed).mode = FsmMode::Visual;
    crate::vim_state::vim_mut(ed).current_mode = VimMode::Visual;
    crate::vim_state::vim_mut(ed).visual_anchor = anchor;
    ed.jump_cursor(cursor.0, cursor.1);
}

fn extend_bracket<H: Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    open: char,
    inner: bool,
    count: usize,
) -> bool {
    // Bracket objects on a charwise or block selection bigger than one
    // cell follow vim's `current_block` with Visual active: select the
    // block charwise, or do nothing when none encloses the selection.
    let Some(anchor) = visual_or_block_anchor(ed) else {
        return false;
    };
    if anchor == ed.cursor() {
        return false;
    }
    if let Some((start, end)) = crate::vim::bracket_visual(ed, anchor, open, inner, count) {
        set_charwise_selection(ed, start, end);
    }
    true
}

fn extend_tag_one_cell<H: Host>(ed: &mut Editor<hjkl_buffer::View, H>) -> bool {
    // A one-cell `it` whose inner text is that very cell selects the
    // whole pair instead, charwise: vim's `current_tagblock` retries with
    // `do_include` when the inner range equals the selection.
    let (row, col) = ed.cursor();
    // With no text between the tags vim takes the one cell where it
    // would start, the close tag's `<`.
    let inner_range = crate::vim::tag_text_object(ed, true).map(|(start, end)| {
        if start == end {
            (start, (start.0, start.1 + 1))
        } else {
            (start, end)
        }
    });
    if let Some((start, end)) = inner_range
        && end == (start.0, start.1 + 1)
        && start != (row, col)
    {
        set_charwise_selection(ed, start, start);
        return true;
    }
    if inner_range == Some(((row, col), (row, col + 1)))
        && let Some((start, end)) = crate::vim::tag_text_object(ed, false)
    {
        let cursor = crate::vim::retreat_one(ed, end);
        set_charwise_selection(ed, start, cursor);
        return true;
    }
    false
}

fn extend_tag<H: Host>(ed: &mut Editor<hjkl_buffer::View, H>, inner: bool, count: usize) -> bool {
    if inner && count == 1 && is_one_cell_selection(ed) && extend_tag_one_cell(ed) {
        return true;
    }
    // Tag objects likewise follow vim's `current_tagblock`: the pair
    // around the selection, charwise, or nothing when none fits. A
    // one-cell selection takes this path only with a count; without one
    // it is `it` / `at` on the tag under the cursor.
    if let Some(anchor) = visual_or_block_anchor(ed)
        && (anchor != ed.cursor() || count > 1)
    {
        if let Some((start, end)) = crate::vim::tag_visual(ed, anchor, inner, count) {
            set_charwise_selection(ed, start, end);
        }
        return true;
    }
    false
}

fn apply_visual_text_object<H: Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    picked: Option<VisualTextObject>,
    force_charwise_from_line: bool,
) {
    match picked {
        Some(VisualTextObject::Extend((row, col))) => {
            if force_charwise_from_line && crate::vim_state::vim(ed).mode == FsmMode::VisualLine {
                crate::vim_state::vim_mut(ed).mode = FsmMode::Visual;
                crate::vim_state::vim_mut(ed).current_mode = VimMode::Visual;
            }
            ed.jump_cursor(row, col);
            if crate::vim_state::vim(ed).mode == FsmMode::VisualBlock {
                crate::vim_state::vim_mut(ed).block_vcol = col;
                crate::vim_state::vim_mut(ed).block_to_eol = false;
            }
        }
        Some(VisualTextObject::Select(start, end)) => {
            set_charwise_selection(ed, start, end);
        }
        None => {}
    }
}

fn extend_word<H: Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    inner: bool,
    big: bool,
    count: usize,
) -> bool {
    // Words follow vim's `current_word` with Visual active: select the
    // object charwise, or extend the selection keeping anchor and mode (a
    // word object makes a Visual-line selection charwise, as vim's
    // `current_word` does).
    let Some(anchor) = visual_char_or_line_anchor(ed) else {
        return false;
    };
    let picked = crate::vim::word_visual(ed, anchor, inner, big, count);
    apply_visual_text_object(ed, picked, true);
    true
}

fn extend_sentence<H: Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    inner: bool,
    count: usize,
) -> bool {
    // Sentences follow vim's `current_sent` with Visual active: select
    // the object charwise, or extend the selection keeping anchor and
    // mode.
    // A one-row Visual block takes `current_sent`'s Visual path too: it
    // extends the block, or selects the sentence afresh as a charwise
    // selection, as vim's `current_sent` sets `VIsual_mode = 'v'`.
    let block_row_anchor = (crate::vim_state::vim(ed).mode == FsmMode::VisualBlock
        && crate::vim_state::vim(ed).block_anchor.0 == ed.cursor().0)
        .then(|| crate::vim_state::vim(ed).block_anchor);
    if let Some(anchor) = visual_char_or_line_anchor(ed).or(block_row_anchor) {
        let picked = crate::vim::sentence_visual(ed, anchor, inner, count);
        apply_visual_text_object(ed, picked, false);
        return true;
    }
    // vim's `current_sent` extends a block taller than one row by the
    // same Visual walk as a charwise selection: mode and anchor stay, and
    // the cursor lands where the walk from the cursor ends, in either
    // direction. The block's logical column can sit right of the cursor
    // (a `j` / `k` onto a shorter row clamps only the cursor), so the
    // walk starts from that column.
    if crate::vim_state::vim(ed).mode == FsmMode::VisualBlock
        && ed.cursor().0 != crate::vim_state::vim(ed).block_anchor.0
    {
        let (cur_row, cur_col) = ed.cursor();
        let block_vcol = crate::vim_state::vim(ed).block_vcol;
        let probe_col = ed.line(cur_row).map_or(0, |line| {
            block_vcol.min(line.chars().count().saturating_sub(1))
        });
        ed.jump_cursor(cur_row, probe_col);
        let anchor = crate::vim_state::vim(ed).block_anchor;
        match crate::vim::sentence_visual(ed, anchor, inner, count) {
            Some(VisualTextObject::Extend((row, col))) => {
                ed.jump_cursor(row, col);
                crate::vim_state::vim_mut(ed).block_vcol = col;
                crate::vim_state::vim_mut(ed).block_to_eol = false;
            }
            Some(VisualTextObject::Select(..)) | None => {
                ed.jump_cursor(cur_row, cur_col);
            }
        }
        return true;
    }
    false
}

fn extend_paragraph<H: Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    inner: bool,
    count: usize,
) -> bool {
    // vim's `current_par` in Visual-line mode extends the selection
    // instead of selecting afresh when it is taller than one line, or
    // when the fresh object starts on the cursor's own line ("when doing
    // `Vipipip` nothing happens in a single white line, we get the same
    // area. So extend it instead."). A Visual block taller than one row
    // extends the same way, keeping its mode and anchor, with
    // `block_vcol` moved to the landing column so `block_bounds` sees the
    // new geometry.
    let anchor_row = match crate::vim_state::vim(ed).mode {
        FsmMode::VisualLine => Some(crate::vim_state::vim(ed).visual_line_anchor),
        FsmMode::VisualBlock => Some(crate::vim_state::vim(ed).block_anchor.0),
        FsmMode::Normal | FsmMode::Insert | FsmMode::Visual => None,
    };
    let Some(anchor_row) = anchor_row else {
        return false;
    };
    let cur_row = ed.cursor().0;
    let block = crate::vim_state::vim(ed).mode == FsmMode::VisualBlock;
    let extend = cur_row != anchor_row
        || (!block
            && crate::vim::text_object_range(ed, TextObject::Paragraph, inner, count)
                .is_some_and(|(start, _, _)| start.0 == cur_row));
    if !extend {
        return false;
    }
    if let Some(row) = crate::vim::paragraph_extend_landing(ed, cur_row, anchor_row, inner, count) {
        ed.jump_cursor(row, 0);
        if block {
            crate::vim_state::vim_mut(ed).block_vcol = 0;
            crate::vim_state::vim_mut(ed).block_to_eol = false;
        }
    }
    true
}

fn grow_matching_visual_range<H: Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    obj: TextObject,
    inner: bool,
    start: Pos,
    end: Pos,
    kind: RangeKind,
) -> (Pos, Pos) {
    // B6: `:h v_ip` — when the selection ALREADY exactly equals this
    // text object's natural bounds (the user is re-applying `iw` / `i(`
    // etc. to a selection it already produced, e.g. `viwiw`), the
    // object GROWS instead of re-selecting the identical (so
    // no-op-looking) range. Growth is implemented generically here by
    // probing the SAME text object past the current end and unioning
    // the two ranges. The paragraph objects, the linewise ones, extend
    // through vim's own walk before the fresh range above.
    // Compare the SELECTION'S END (which the cursor always tracks, by
    // this function's own construction below) against the freshly
    // computed object's end — NOT the anchor. After a grow, the anchor
    // stays pinned at the FIRST application's start while the end keeps
    // moving, so an anchor-based check would only ever match once
    // (verified against real nvim: `vipipipd`, three applications,
    // grows a second time too — the anchor-based check breaks that).
    //
    // vim extends a charwise selection only once it is bigger than one
    // character: a one-character object on a fresh `v` (`viw` on a
    // one-letter word, `vis` on an empty line) is selected again, not
    // grown.
    let already_matches = kind != RangeKind::Linewise
        && crate::vim_state::vim(ed).mode == FsmMode::Visual
        && crate::vim_state::vim(ed).visual_anchor != ed.cursor()
        && ed.cursor() == crate::vim::retreat_one(ed, end);
    if !already_matches {
        return (start, end);
    }
    // When growing, keep the EXISTING anchor (the first application's
    // start) — `start` above is the freshly computed single-object's
    // start, which is NOT where the accumulated selection began.
    //
    // The probe is `end` itself: `end` for an Exclusive object already
    // points ONE PAST the last selected char, i.e. exactly where the
    // next same-line unit begins (verified against real nvim: `viwiw`
    // on "foo bar baz" grows "foo" to "foo " — the following WHITESPACE
    // run on the SAME row, not a jump to the next line).
    let existing_start = crate::vim_state::vim(ed).visual_anchor;
    let probe = end;
    let saved_cursor = ed.cursor();
    ed.jump_cursor(probe.0, probe.1);
    let grown = crate::vim::text_object_range(ed, obj, inner, 1)
        .filter(|&(_, _, grown_kind)| grown_kind == kind)
        .map(|(_, grown_end, _)| grown_end);
    ed.jump_cursor(saved_cursor.0, saved_cursor.1);
    match grown {
        Some(grown_end) if grown_end > end => (existing_start, grown_end),
        Some(_) | None => (existing_start, end),
    }
}

fn apply_range_selection<H: Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    start: Pos,
    end: Pos,
    kind: RangeKind,
) {
    match kind {
        RangeKind::Linewise => {
            crate::vim_state::vim_mut(ed).visual_anchor = start;
            crate::vim_state::vim_mut(ed).visual_line_anchor = start.0;
            crate::vim_state::vim_mut(ed).mode = FsmMode::VisualLine;
            crate::vim_state::vim_mut(ed).current_mode = VimMode::VisualLine;
            ed.jump_cursor(end.0, 0);
        }
        RangeKind::Exclusive | RangeKind::Inclusive => {
            let cursor = crate::vim::retreat_one(ed, end);
            set_charwise_selection(ed, start, cursor);
        }
    }
}

fn extend_range_fallback<H: Host>(
    ed: &mut Editor<hjkl_buffer::View, H>,
    obj: TextObject,
    inner: bool,
    count: usize,
) {
    let Some((start, end, kind)) = crate::vim::text_object_range(ed, obj, inner, count) else {
        return;
    };
    let (start, end) = grow_matching_visual_range(ed, obj, inner, start, end, kind);
    // NOTE: only the WORD objects stay blockwise and EXTEND the block
    // (handled above — the block keeps its rows and the cursor extends
    // its columns to the object end); TAG objects are selection no-ops,
    // and paragraph / sentence also stay blockwise, landing the cursor at
    // the object-extend position. Measured on neovim 0.12.4 from a
    // `<C-v>j` block:
    //
    //   - `iw` / `aw` / `iW` / `aW` / `ip` / `is` stay BLOCKWISE and just
    //     extend the cursor (so the block keeps its rows and takes the
    //     object's columns);
    //   - `it` leaves the block exactly as the block motion made it;
    //   - `i"` does nothing at all (the object is not found from a block
    //     at the measured position).
    //
    // Bracket objects on a block bigger than one cell take
    // `bracket_visual` before this; from a one-cell block they select
    // the object charwise like `v` does.
    //
    // Sentence objects on a block taller than one row extend it through
    // vim's own walk, before the fresh range above. Quotes already no-op in
    // hjkl too. The word objects additionally write `block_vcol` so
    // `block_bounds` sees the new column.
    if crate::vim_state::vim(ed).mode == FsmMode::VisualBlock {
        match obj {
            TextObject::Word { .. } => {
                // Word objects keep the selection blockwise: the block spans
                // anchor-column..object-end-column, matching nvim.
                // From a one-cell block vim selects the object afresh, so
                // the anchor moves to its start too.
                if crate::vim_state::vim(ed).block_anchor == ed.cursor() {
                    crate::vim_state::vim_mut(ed).block_anchor = start;
                }
                let (er, ec) = crate::vim::retreat_one(ed, end);
                ed.jump_cursor(er, ec);
                crate::vim_state::vim_mut(ed).block_vcol = ec;
                crate::vim_state::vim_mut(ed).block_to_eol = false;
            }
            TextObject::XmlTag => {
                // Tag objects are selection no-ops in blockwise visual
                // (nvim-measured): return without touching mode or cursor.
                // `end` was computed above but is deliberately unused — the
                // block keeps the post-motion geometry.
            }
            TextObject::Quote(_)
            | TextObject::Bracket(_)
            | TextObject::Paragraph
            | TextObject::Sentence => apply_range_selection(ed, start, end, kind),
        }
        return;
    }
    apply_range_selection(ed, start, end, kind);
}
