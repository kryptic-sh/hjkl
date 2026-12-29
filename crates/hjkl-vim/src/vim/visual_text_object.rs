//! Vim FSM: Visual-mode text-object extension (`i<ch>` / `a<ch>`).

use crate::vim::{
    RangeKind,
    TextObject,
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
    // Bracket objects on a charwise or block selection bigger than one
    // cell follow vim's `current_block` with Visual active: select the
    // block charwise, or do nothing when none encloses the selection.
    let bracket_anchor = match crate::vim_state::vim(ed).mode {
        FsmMode::Visual => Some(crate::vim_state::vim(ed).visual_anchor),
        FsmMode::VisualBlock => Some(crate::vim_state::vim(ed).block_anchor),
        _ => None,
    };
    if let TextObject::Bracket(open) = obj
        && let Some(anchor) = bracket_anchor
        && anchor != ed.cursor()
    {
        if let Some((start, (row, col))) =
            crate::vim::bracket_visual(ed, anchor, open, inner, count)
        {
            crate::vim_state::vim_mut(ed).mode = FsmMode::Visual;
            crate::vim_state::vim_mut(ed).current_mode = VimMode::Visual;
            crate::vim_state::vim_mut(ed).visual_anchor = start;
            ed.jump_cursor(row, col);
        }
        return;
    }
    // A one-cell `it` whose inner text is that very cell selects the
    // whole pair instead, charwise: vim's `current_tagblock` retries with
    // `do_include` when the inner range equals the selection.
    let one_cell = match crate::vim_state::vim(ed).mode {
        FsmMode::Visual | FsmMode::VisualLine => {
            crate::vim_state::vim(ed).visual_anchor == ed.cursor()
        }
        FsmMode::VisualBlock => crate::vim_state::vim(ed).block_anchor == ed.cursor(),
        _ => false,
    };
    if obj == TextObject::XmlTag && inner && count == 1 && one_cell {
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
            crate::vim_state::vim_mut(ed).mode = FsmMode::Visual;
            crate::vim_state::vim_mut(ed).current_mode = VimMode::Visual;
            crate::vim_state::vim_mut(ed).visual_anchor = start;
            ed.jump_cursor(start.0, start.1);
            return;
        }
        if inner_range == Some(((row, col), (row, col + 1)))
            && let Some((start, end)) = crate::vim::tag_text_object(ed, false)
        {
            crate::vim_state::vim_mut(ed).mode = FsmMode::Visual;
            crate::vim_state::vim_mut(ed).current_mode = VimMode::Visual;
            crate::vim_state::vim_mut(ed).visual_anchor = start;
            let (er, ec) = crate::vim::retreat_one(ed, end);
            ed.jump_cursor(er, ec);
            return;
        }
    }
    // Tag objects likewise follow vim's `current_tagblock`: the pair
    // around the selection, charwise, or nothing when none fits. A
    // one-cell selection takes this path only with a count; without one
    // it is `it` / `at` on the tag under the cursor.
    if obj == TextObject::XmlTag
        && let Some(anchor) = bracket_anchor
        && (anchor != ed.cursor() || count > 1)
    {
        if let Some((start, (row, col))) = crate::vim::tag_visual(ed, anchor, inner, count) {
            crate::vim_state::vim_mut(ed).mode = FsmMode::Visual;
            crate::vim_state::vim_mut(ed).current_mode = VimMode::Visual;
            crate::vim_state::vim_mut(ed).visual_anchor = start;
            ed.jump_cursor(row, col);
        }
        return;
    }
    // Sentences and words follow vim's `current_sent` / `current_word`
    // with Visual active: select the object charwise, or extend the
    // selection keeping anchor and mode (a word object makes a
    // Visual-line selection charwise, as vim's `current_word` does).
    let ported_anchor = match crate::vim_state::vim(ed).mode {
        FsmMode::Visual | FsmMode::VisualLine => Some(crate::vim_state::vim(ed).visual_anchor),
        _ => None,
    };
    // A one-row Visual block takes `current_sent`'s Visual path too: it
    // extends the block, or selects the sentence afresh as a charwise
    // selection, as vim's `current_sent` sets `VIsual_mode = 'v'`.
    let block_row_anchor = (crate::vim_state::vim(ed).mode == FsmMode::VisualBlock
        && crate::vim_state::vim(ed).block_anchor.0 == ed.cursor().0)
        .then(|| crate::vim_state::vim(ed).block_anchor);
    let ported = match obj {
        TextObject::Sentence => ported_anchor
            .or(block_row_anchor)
            .map(|anchor| crate::vim::sentence_visual(ed, anchor, inner, count)),
        TextObject::Word { big } => {
            ported_anchor.map(|anchor| crate::vim::word_visual(ed, anchor, inner, big, count))
        }
        _ => None,
    };
    if let Some(picked) = ported {
        match picked {
            Some(crate::vim::VisualTextObject::Extend((row, col))) => {
                if matches!(obj, TextObject::Word { .. })
                    && crate::vim_state::vim(ed).mode == FsmMode::VisualLine
                {
                    crate::vim_state::vim_mut(ed).mode = FsmMode::Visual;
                    crate::vim_state::vim_mut(ed).current_mode = VimMode::Visual;
                }
                ed.jump_cursor(row, col);
                if crate::vim_state::vim(ed).mode == FsmMode::VisualBlock {
                    crate::vim_state::vim_mut(ed).block_vcol = col;
                    crate::vim_state::vim_mut(ed).block_to_eol = false;
                }
            }
            Some(crate::vim::VisualTextObject::Select(start, (row, col))) => {
                crate::vim_state::vim_mut(ed).mode = FsmMode::Visual;
                crate::vim_state::vim_mut(ed).current_mode = VimMode::Visual;
                crate::vim_state::vim_mut(ed).visual_anchor = start;
                ed.jump_cursor(row, col);
            }
            None => {}
        }
        return;
    }
    // vim's `current_par` in Visual-line mode extends the selection
    // instead of selecting afresh when it is taller than one line, or
    // when the fresh object starts on the cursor's own line ("when doing
    // `Vipipip` nothing happens in a single white line, we get the same
    // area. So extend it instead."). A Visual block taller than one row
    // extends the same way, keeping its mode and anchor, with
    // `block_vcol` moved to the landing column so `block_bounds` sees the
    // new geometry.
    let paragraph_anchor = match crate::vim_state::vim(ed).mode {
        FsmMode::VisualLine => Some(crate::vim_state::vim(ed).visual_line_anchor),
        FsmMode::VisualBlock => Some(crate::vim_state::vim(ed).block_anchor.0),
        _ => None,
    };
    if obj == TextObject::Paragraph
        && let Some(anchor_row) = paragraph_anchor
    {
        let cur_row = ed.cursor().0;
        let block = crate::vim_state::vim(ed).mode == FsmMode::VisualBlock;
        let extend = cur_row != anchor_row
            || (!block
                && crate::vim::text_object_range(ed, obj, inner, count)
                    .is_some_and(|(start, _, _)| start.0 == cur_row));
        if extend {
            if let Some(row) =
                crate::vim::paragraph_extend_landing(ed, cur_row, anchor_row, inner, count)
            {
                ed.jump_cursor(row, 0);
                if block {
                    crate::vim_state::vim_mut(ed).block_vcol = 0;
                    crate::vim_state::vim_mut(ed).block_to_eol = false;
                }
            }
            return;
        }
    }
    // vim's `current_sent` extends a block taller than one row by the
    // same Visual walk as a charwise selection: mode and anchor stay, and
    // the cursor lands where the walk from the cursor ends, in either
    // direction. The block's logical column can sit right of the cursor
    // (a `j` / `k` onto a shorter row clamps only the cursor), so the
    // walk starts from that column.
    if obj == TextObject::Sentence
        && crate::vim_state::vim(ed).mode == FsmMode::VisualBlock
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
            Some(crate::vim::VisualTextObject::Extend((row, col))) => {
                ed.jump_cursor(row, col);
                crate::vim_state::vim_mut(ed).block_vcol = col;
                crate::vim_state::vim_mut(ed).block_to_eol = false;
            }
            _ => ed.jump_cursor(cur_row, cur_col),
        }
        return;
    }
    let range = crate::vim::text_object_range(ed, obj, inner, count);
    let Some((start, end, kind)) = range else {
        return;
    };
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
    // When growing, keep the EXISTING anchor (the first application's
    // start) — `start` above is the freshly computed single-object's
    // start, which is NOT where the accumulated selection began.
    //
    // The probe is `end` itself: `end` for an Exclusive object already
    // points ONE PAST the last selected char, i.e. exactly where the
    // next same-line unit begins (verified against real nvim: `viwiw`
    // on "foo bar baz" grows "foo" to "foo " — the following WHITESPACE
    // run on the SAME row, not a jump to the next line).
    let (start, end) = if already_matches {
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
            _ => (existing_start, end),
        }
    } else {
        (start, end)
    };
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
    // vim's own walk, before the fresh range above. Quotes already no-op in hjkl too. The word objects additionally
    // write `block_vcol` so `block_bounds` sees the new column.
    if crate::vim_state::vim(ed).mode == FsmMode::VisualBlock {
        // Word objects keep the selection blockwise: the block spans
        // anchor-column..object-end-column, matching nvim.
        if let TextObject::Word { .. } = obj {
            // From a one-cell block vim selects the object afresh, so
            // the anchor moves to its start too.
            if crate::vim_state::vim(ed).block_anchor == ed.cursor() {
                crate::vim_state::vim_mut(ed).block_anchor = start;
            }
            let (er, ec) = crate::vim::retreat_one(ed, end);
            ed.jump_cursor(er, ec);
            crate::vim_state::vim_mut(ed).block_vcol = ec;
            crate::vim_state::vim_mut(ed).block_to_eol = false;
            return;
        }
        // Tag objects are selection no-ops in blockwise visual
        // (nvim-measured): return without touching mode or cursor. `end`
        // was computed above but is deliberately unused — the block
        // keeps the post-motion geometry.
        if obj == TextObject::XmlTag {
            return;
        }
        match kind {
            RangeKind::Linewise => {
                crate::vim_state::vim_mut(ed).visual_anchor = start;
                crate::vim_state::vim_mut(ed).visual_line_anchor = start.0;
                crate::vim_state::vim_mut(ed).mode = FsmMode::VisualLine;
                crate::vim_state::vim_mut(ed).current_mode = VimMode::VisualLine;
                ed.jump_cursor(end.0, 0);
            }
            _ => {
                crate::vim_state::vim_mut(ed).mode = FsmMode::Visual;
                crate::vim_state::vim_mut(ed).current_mode = VimMode::Visual;
                crate::vim_state::vim_mut(ed).visual_anchor = (start.0, start.1);
                let (er, ec) = crate::vim::retreat_one(ed, end);
                ed.jump_cursor(er, ec);
            }
        }
        return;
    }
    match kind {
        RangeKind::Linewise => {
            crate::vim_state::vim_mut(ed).visual_anchor = start;
            crate::vim_state::vim_mut(ed).visual_line_anchor = start.0;
            crate::vim_state::vim_mut(ed).mode = FsmMode::VisualLine;
            crate::vim_state::vim_mut(ed).current_mode = VimMode::VisualLine;
            ed.jump_cursor(end.0, 0);
        }
        _ => {
            crate::vim_state::vim_mut(ed).mode = FsmMode::Visual;
            crate::vim_state::vim_mut(ed).current_mode = VimMode::Visual;
            crate::vim_state::vim_mut(ed).visual_anchor = (start.0, start.1);
            let (er, ec) = crate::vim::retreat_one(ed, end);
            ed.jump_cursor(er, ec);
        }
    }
}
