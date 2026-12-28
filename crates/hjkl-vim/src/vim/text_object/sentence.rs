//! Sentence motions and text objects (`(`, `)`, `is`, `as`).

use super::super::vim_buf::{
    VimBuf,
    is_vim_white,
    walk_vim_buf,
    with_vim_buf,
};
use super::Pos;
use super::VisualTextObject;
use hjkl_engine::Editor;

/// `.` / `?` / `!` — vim sentence terminators (`:h sentence`).
fn is_sentence_terminator(c: char) -> bool {
    matches!(c, '.' | '?' | '!')
}

/// Closing characters vim allows between a terminator and the trailing
/// whitespace that completes a sentence boundary (`:h sentence`): "Any
/// number of closing ')', ']', '"' and ''' characters may appear after
/// the '.', '!' or '?' before the spaces, tabs or end of line."
fn is_sentence_closing(c: char) -> bool {
    matches!(c, ')' | ']' | '"' | '\'')
}

/// `[count])` under an operator: vim's `findsent` forward from the cursor,
/// then its `adjust_cursor` — a landing on the NUL past a line's last
/// character steps back onto that character and makes the motion inclusive,
/// which is how `d)` in a buffer's last sentence reaches its end. The flag
/// says whether that happened. `None` is vim's `FAIL`, a count the sentences
/// left cannot use up (`2d)` on the last character).
pub fn sentence_forward_for_operator<H: hjkl_engine::types::Host>(
    ed: &Editor<hjkl_buffer::View, H>,
    count: usize,
) -> Option<(Pos, bool)> {
    let found = with_vim_buf(ed, |buf, cursor| {
        let pos = buf.findsent(cursor, true, count.max(1))?;
        if pos.1 > 0 && pos.1 == buf.len(pos.0) {
            Some(((pos.0, pos.1 - 1), true))
        } else {
            Some((pos, false))
        }
    });
    // No characters at all: nothing to move over, and `)` stays put without
    // failing (`c)` on an empty buffer still enters Insert).
    found.unwrap_or_else(|| Some((ed.cursor(), false)))
}

/// `)` — vim's `findsent` forward, `count` sentences. `None` when a
/// repetition has nowhere left to go, which leaves the cursor put.
pub fn sentence_forward<H: hjkl_engine::types::Host>(
    ed: &Editor<hjkl_buffer::View, H>,
    count: usize,
) -> Option<Pos> {
    walk_vim_buf(ed, |buf, cursor| buf.findsent(cursor, true, count.max(1)))
}

/// `(` — vim's `findsent` backward, `count` sentences. `None` when a
/// repetition has nowhere left to go, which leaves the cursor put.
pub fn sentence_backward<H: hjkl_engine::types::Host>(
    ed: &Editor<hjkl_buffer::View, H>,
    count: usize,
) -> Option<Pos> {
    walk_vim_buf(ed, |buf, cursor| buf.findsent(cursor, false, count.max(1)))
}

/// `is` / `as` — sentence text object: a port of vim's `current_sent`
/// (`textobject.c`), outside the Visual-extend path. `as` takes the white
/// space after the sentence, or the white space before it when there is
/// none after. Returns `(start, end)` with `end` exclusive, as every text
/// object does. `None` only for a buffer without a single character.
///
/// The walk reads lines on demand (`VimBuf`), so it costs the distance it
/// covers, not the buffer's size.
pub fn sentence_text_object<H: hjkl_engine::types::Host>(
    ed: &Editor<hjkl_buffer::View, H>,
    inner: bool,
    count: usize,
) -> Option<((usize, usize), (usize, usize))> {
    with_vim_buf(ed, |buf, cursor| {
        buf.current_sent(cursor, inner, count.max(1))
    })
}

/// Visual-mode `is` / `as` with the selection anchored at `anchor`: vim's
/// `current_sent` with Visual active (see `VimBuf::current_sent_visual`).
pub fn sentence_visual<H: hjkl_engine::types::Host>(
    ed: &Editor<hjkl_buffer::View, H>,
    anchor: Pos,
    inner: bool,
    count: usize,
) -> Option<VisualTextObject> {
    with_vim_buf(ed, |buf, cursor| {
        buf.current_sent_visual(cursor, anchor, inner, count.max(1))
    })
}

/// The object `current_sent` found before the Visual / operator split: its
/// first and last cells, and where the blank skip from the cursor stopped.
struct SentenceFound {
    start: Pos,
    last: Pos,
    skipped: Pos,
}

/// vim's sentence punctuation: what `findsent` backs up over.
fn is_sentence_punct(c: char) -> bool {
    is_sentence_terminator(c) || is_sentence_closing(c)
}

/// vim's sentence code, over [`VimBuf`].
impl VimBuf<'_> {
    /// vim `startPS(lnum, NUL, false)`: an empty line or one starting with a
    /// form feed. The nroff `'paragraphs'` / `'sections'` macros (`.PP`, …)
    /// are not recognised.
    fn start_ps(&self, row: usize) -> bool {
        self.len(row) == 0 || self.gchar((row, 0)) == Some('\x0c')
    }

    /// vim `find_first_blank`: back over the blanks before `p`.
    fn find_first_blank(&self, p: &mut Pos) {
        while self.decl(p) != -1 {
            if !self.gchar(*p).is_some_and(is_vim_white) {
                self.incl(p);
                break;
            }
        }
    }

    /// Whether `p` sits in its line's leading white space.
    fn in_leading_white(&self, p: Pos) -> bool {
        (0..p.1).all(|col| self.gchar((p.0, col)).is_some_and(is_vim_white))
    }

    /// vim `findsent` with the default `'cpoptions'` (no `J`): `count`
    /// sentence starts forward or back from `pos`. `None` is vim's `FAIL`,
    /// a count that runs off the buffer.
    fn findsent(&self, mut pos: Pos, forward: bool, mut count: usize) -> Option<Pos> {
        let step = |p: &mut Pos| if forward { self.incl(p) } else { self.decl(p) };
        let mut noskip = false;
        while count > 0 {
            count -= 1;
            let prev_pos = pos;
            'found: {
                if self.gchar(pos).is_none() {
                    // On an empty line: skip up to a non-empty one.
                    while step(&mut pos) != -1 && self.gchar(pos).is_none() {}
                    if forward {
                        break 'found;
                    }
                } else if forward && pos.1 == 0 && self.start_ps(pos.0) {
                    if pos.0 + 1 == self.n_lines {
                        return None;
                    }
                    pos.0 += 1;
                    break 'found;
                } else if !forward {
                    self.decl(&mut pos);
                }

                // Back to the previous non-white, non-punctuation character.
                let mut found_dot = false;
                while let Some(c) = self.gchar(pos)
                    && (is_vim_white(c) || is_sentence_punct(c))
                {
                    let mut tpos = pos;
                    if self.decl(&mut tpos) == -1 || (self.len(tpos.0) == 0 && forward) {
                        break;
                    }
                    if found_dot {
                        break;
                    }
                    if is_sentence_terminator(c) {
                        found_dot = true;
                    }
                    if is_sentence_closing(c) && !self.gchar(tpos).is_some_and(is_sentence_punct) {
                        break;
                    }
                    self.decl(&mut pos);
                }

                // Find the end of the sentence.
                let start_row = pos.0;
                loop {
                    let c = self.gchar(pos);
                    if c.is_none() || (pos.1 == 0 && self.start_ps(pos.0)) {
                        if !forward && pos.0 != start_row {
                            pos.0 += 1;
                        }
                        break;
                    }
                    if c.is_some_and(is_sentence_terminator) {
                        let mut tpos = pos;
                        // `None`: ran off the buffer; `Some(None)`: a NUL.
                        let after = loop {
                            if self.inc(&mut tpos) == -1 {
                                break None;
                            }
                            let c = self.gchar(tpos);
                            if !c.is_some_and(is_sentence_closing) {
                                break Some(c);
                            }
                        };
                        if matches!(after, None | Some(None) | Some(Some(' ' | '\t'))) {
                            pos = tpos;
                            if self.gchar(pos).is_none() {
                                self.inc(&mut pos);
                            }
                            break;
                        }
                    }
                    if step(&mut pos) == -1 {
                        if count > 0 {
                            return None;
                        }
                        noskip = true;
                        break;
                    }
                }
            }
            // Skip white space.
            while !noskip && self.gchar(pos).is_some_and(is_vim_white) {
                if self.incl(&mut pos) == -1 {
                    break;
                }
            }
            if pos == prev_pos {
                // Did not move: advance one character and try again.
                if step(&mut pos) == -1 {
                    if count > 0 {
                        return None;
                    }
                    break;
                }
                count += 1;
            }
        }
        Some(pos)
    }

    /// vim `current_sent` for an operator: the `is` / `as` range from
    /// `cursor` as `(start, exclusive end)`.
    fn current_sent(&self, cursor: Pos, inner: bool, count: usize) -> (Pos, Pos) {
        let found = self.current_sent_found(cursor, inner, count);
        let (start, mut cur) = (found.start, found.last);
        // The exclusive end is one past `last`, onto the next line when it
        // ends one (vim includes that line break). When that lands at the
        // start of a line and the object did not begin in indentation, the
        // operator's column-zero rule backs the break out.
        self.incl(&mut cur);
        let end = if cur.1 == 0 && cur.0 > 0 && !self.in_leading_white(start) {
            (cur.0 - 1, self.len(cur.0 - 1))
        } else {
            cur
        };
        (start, end)
    }

    /// vim `current_sent` with Visual active, `anchor` being where the
    /// selection started. A selection bigger than one character is extended
    /// by sentences, and so is one whose object comes out a single cell
    /// (vim's "avoid getting stuck" jump into the extend path); otherwise the
    /// object is selected.
    fn current_sent_visual(
        &self,
        cursor: Pos,
        anchor: Pos,
        inner: bool,
        count: usize,
    ) -> VisualTextObject {
        if anchor != cursor {
            let next = self.findsent(cursor, true, 1).unwrap_or(cursor);
            let landing = self.current_sent_extend(cursor, cursor, next, anchor, inner, count);
            return VisualTextObject::Extend(landing);
        }
        let found = self.current_sent_found(cursor, inner, count);
        if found.start == found.last {
            let landing =
                self.current_sent_extend(cursor, found.skipped, found.last, anchor, inner, count);
            return VisualTextObject::Extend(landing);
        }
        VisualTextObject::Select(found.start, found.last)
    }

    /// The body of vim `current_sent` outside the extend path: the object's
    /// first and last cells, plus where the blank skip from `cursor` stopped
    /// (the extend path picks up from there).
    fn current_sent_found(&self, cursor: Pos, inner: bool, count: usize) -> SentenceFound {
        let mut start = cursor;
        let mut pos = cursor;
        let mut cur = self.findsent(cursor, true, 1).unwrap_or(cursor);
        // Cursor on white space just before the next sentence: the blank run
        // itself is the first unit.
        while self.gchar(pos).is_some_and(is_vim_white) {
            if self.incl(&mut pos) == -1 {
                break;
            }
        }
        let start_blank = pos == cur;
        if start_blank {
            self.find_first_blank(&mut start);
        } else {
            cur = self.findsent(cur, false, 1).unwrap_or(cur);
            start = cur;
        }
        let ncount = if !inner {
            count * 2
        } else {
            count - usize::from(start_blank)
        };
        if ncount > 0 {
            cur = self.findsent_forward(cur, ncount, true);
        } else {
            self.decl(&mut cur);
        }
        if !inner {
            // The blank in front is included: exclude the blanks at the end.
            // No trailing blanks: include the leading ones instead.
            if start_blank {
                self.find_first_blank(&mut cur);
                if self.gchar(cur).is_some_and(is_vim_white) {
                    self.decl(&mut cur);
                }
            } else if !self.gchar(cur).is_some_and(is_vim_white) {
                self.find_first_blank(&mut start);
            }
        }
        SentenceFound {
            start,
            last: cur,
            skipped: pos,
        }
    }

    /// vim `current_sent`'s Visual-extend path from `start_pos` (where the
    /// cursor was), with `pos` and `cur` as vim's walk left them: on a real
    /// extend, `start_pos` and the next sentence start; on the jump from a
    /// single-cell object, the blank skip's stop and that cell. Returns the
    /// new cursor; the anchor stays.
    fn current_sent_extend(
        &self,
        start_pos: Pos,
        mut pos: Pos,
        mut cur: Pos,
        anchor: Pos,
        inner: bool,
        count: usize,
    ) -> Pos {
        let count = if inner { count } else { count * 2 };
        let not_white = |p: Pos| !self.gchar(p).is_some_and(is_vim_white);
        if start_pos < anchor {
            // Cursor at the start of the selection: in the white space before
            // a sentence, in a sentence or just after one, or at its start.
            let mut at_start_sent = true;
            self.decl(&mut pos);
            while pos < cur {
                if not_white(pos) {
                    at_start_sent = false;
                    break;
                }
                self.incl(&mut pos);
            }
            if !at_start_sent {
                cur = self.findsent(cur, false, 1).unwrap_or(cur);
                if cur == start_pos {
                    at_start_sent = true;
                } else {
                    // Inside a sentence: go to its end (the next start).
                    cur = self.findsent(cur, true, 1).unwrap_or(cur);
                }
            }
            for _ in 0..count {
                if at_start_sent {
                    self.find_first_blank(&mut cur);
                }
                if !at_start_sent || (inner && not_white(cur)) {
                    cur = self.findsent(cur, false, 1).unwrap_or(cur);
                }
                at_start_sent = !at_start_sent;
            }
            cur
        } else {
            // Cursor at the end of the selection: just before a sentence,
            // just before or in the white space before one, or in one.
            self.incl(&mut pos);
            let mut at_start_sent = true;
            if pos != cur {
                at_start_sent = false;
                while pos < cur {
                    if not_white(pos) {
                        at_start_sent = true;
                        break;
                    }
                    self.incl(&mut pos);
                }
                cur = if at_start_sent {
                    self.findsent(cur, false, 1).unwrap_or(cur)
                } else {
                    start_pos
                };
            }
            self.findsent_forward(cur, count, at_start_sent)
        }
    }

    /// vim `findsent_forward`: `count / 2` sentences and `count / 2`
    /// separating white space runs, alternating.
    fn findsent_forward(&self, mut pos: Pos, count: usize, mut at_start_sent: bool) -> Pos {
        for left in (0..count).rev() {
            if let Some(p) = self.findsent(pos, true, 1) {
                pos = p;
            }
            if at_start_sent {
                self.find_first_blank(&mut pos);
            }
            if left == 0 || at_start_sent {
                self.decl(&mut pos);
            }
            at_start_sent = !at_start_sent;
        }
        pos
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::make_editor;
    use super::*;

    /// `is` / `as` on the second sentence of a two-sentence paragraph, with
    /// a blank line (paragraph break) after it. Pins the exact charwise
    /// ranges (nvim 0.12.5: `yas` yanks `" Second one."`).
    #[test]
    fn sentence_text_object_is_exact_range_mid_paragraph() {
        let mut ed = make_editor("First sentence. Second one.\n\nThird.");
        ed.set_cursor_quiet(0, 16); // start of "Second one."
        assert_eq!(
            sentence_text_object(&ed, true, 1),
            Some(((0, 16), (0, 27))),
            "is must span exactly \"Second one.\" (exclusive end after the '.')"
        );
        // `as` adds trailing white space, but there is none before the
        // paragraph break — so, as vim's `current_sent` does, it takes the
        // white space BEFORE the sentence instead.
        assert_eq!(
            sentence_text_object(&ed, false, 1),
            Some(((0, 15), (0, 27)))
        );
    }

    /// `is` on a terminator-less sentence with trailing whitespace: nvim ends
    /// the inner object at the last non-blank char, so the trailing spaces are
    /// excluded.
    #[test]
    fn sentence_text_object_is_trim_trailing_whitespace() {
        let mut ed = make_editor("abc def   ");
        ed.set_cursor_quiet(0, 0);
        // `is` → "abc def" (exclusive end at col 7).
        assert_eq!(sentence_text_object(&ed, true, 1), Some(((0, 0), (0, 7))));
        // `as` still includes the trailing whitespace.
        assert_eq!(sentence_text_object(&ed, false, 1), Some(((0, 0), (0, 10))));
    }

    /// Counted `is` walks body / same-line-separator units, so an even count
    /// ends after a separator (`2is` = sentence + following space).
    #[test]
    fn sentence_text_object_counted_inner_alternates_units() {
        let mut ed = make_editor("aaaa. bbbb. cccc.");
        ed.set_cursor_quiet(0, 0);
        assert_eq!(sentence_text_object(&ed, true, 1), Some(((0, 0), (0, 5))));
        assert_eq!(sentence_text_object(&ed, true, 2), Some(((0, 0), (0, 6))));
        assert_eq!(sentence_text_object(&ed, true, 3), Some(((0, 0), (0, 11))));
        assert_eq!(sentence_text_object(&ed, true, 4), Some(((0, 0), (0, 12))));
        // Over-run caps at the buffer end rather than a best-effort extension
        // or a failure.
        assert_eq!(sentence_text_object(&ed, true, 9), Some(((0, 0), (0, 17))));
    }

    /// Counted `as` bundles each body with its following separator, so
    /// `2as` = two (sentence + trailing space) units.
    #[test]
    fn sentence_text_object_counted_around_bundles_separator() {
        let mut ed = make_editor("aaaa. bbbb. cccc.");
        ed.set_cursor_quiet(0, 0);
        assert_eq!(sentence_text_object(&ed, false, 1), Some(((0, 0), (0, 6))));
        assert_eq!(sentence_text_object(&ed, false, 2), Some(((0, 0), (0, 12))));
        assert_eq!(sentence_text_object(&ed, false, 3), Some(((0, 0), (0, 17))));
    }

    /// A blank start (cursor on the separator whitespace) selects the blank
    /// run as its first unit, matching nvim (`1is` = the space, `2is` = space
    /// + next sentence).
    #[test]
    fn sentence_text_object_counted_blank_start() {
        let mut ed =
            make_editor("one two three. four five. six. seven eight nine.\n ten eleven twelve.");
        // Cursor on the space after "six.".
        ed.set_cursor_quiet(0, 30);
        assert_eq!(sentence_text_object(&ed, true, 1), Some(((0, 30), (0, 31))));
        assert_eq!(sentence_text_object(&ed, true, 2), Some(((0, 30), (0, 48))));
        assert_eq!(sentence_text_object(&ed, true, 3), Some(((0, 30), (1, 1))));
        assert_eq!(sentence_text_object(&ed, true, 4), Some(((0, 30), (1, 19))));
    }
}
