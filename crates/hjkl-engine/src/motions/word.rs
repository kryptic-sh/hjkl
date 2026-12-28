//! Word and WORD cursor motions.

use hjkl_buffer::{
    KeywordSpec,
    Position,
};

use crate::types::{
    Cursor,
    FoldProvider,
    Query,
};

use super::{
    closed_fold_at,
    content_row_count,
    line_chars,
    read_cursor,
    read_line,
    write_cursor,
};

/// The fold jump vim's `fwd_word()` and `end_word()` run at the top of
/// every count iteration: a cursor inside a closed fold first moves to
/// the fold's LAST row and `coladvance(MAXCOL)`, so the word scan
/// starts from that row's last character. `d2w` / `de` on a closed
/// fold consume the fold and then keep walking, instead of stopping at
/// the fold's own end.
fn fold_jump_fwd<B: Query + ?Sized>(
    buf: &B,
    cache: &mut LineCache,
    folds: &dyn FoldProvider,
    from: Position,
) -> Option<Position> {
    let rows = content_row_count(buf);
    let (_, last) = closed_fold_at(folds, rows, from.row)?;
    let jumped = Position::new(last, cache.char_count(buf, last).saturating_sub(1));
    (jumped != from).then_some(jumped)
}

/// Mirror of [`fold_jump_fwd`] for vim's `bck_word()`: a cursor inside
/// a closed fold moves to the fold's FIRST row, column 0, before the
/// backward scan runs.
fn fold_jump_back<B: Query + ?Sized>(
    buf: &B,
    folds: &dyn FoldProvider,
    from: Position,
) -> Option<Position> {
    let rows = content_row_count(buf);
    let (first, _) = closed_fold_at(folds, rows, from.row)?;
    let jumped = Position::new(first, 0);
    (jumped != from).then_some(jumped)
}

/// `w` / `W` — start of next word. `big = true` treats every
/// non-whitespace run as one word (vim's WORD). `iskeyword` is
/// the live spec from `Editor::settings.iskeyword`; it's caller-
/// supplied since 0.0.28 (was a buffer field before).
///
/// `folds` drives vim's per-iteration closed-fold jump (see
/// [`fold_jump_fwd`]); pass a [`crate::types::NoopFoldProvider`] to
/// walk the buffer as if nothing were folded.
pub fn move_word_fwd<B: Cursor + Query>(
    buf: &mut B,
    folds: &dyn FoldProvider,
    big: bool,
    count: usize,
    iskeyword: &str,
) {
    let spec = KeywordSpec::parse(iskeyword);
    let mut cache = LineCache::default();
    for _ in 0..count.max(1) {
        let mut from = read_cursor(buf);
        if let Some(jumped) = fold_jump_fwd(buf, &mut cache, folds, from) {
            from = jumped;
            write_cursor(buf, from);
        }
        if let Some(next) = next_word_start(buf, &mut cache, from, big, &spec) {
            write_cursor(buf, next);
        } else {
            break;
        }
    }
}

/// `b` / `B` — start of previous word. See [`move_word_fwd`] for
/// `folds`; the backward jump lands on the fold's first row instead.
pub fn move_word_back<B: Cursor + Query>(
    buf: &mut B,
    folds: &dyn FoldProvider,
    big: bool,
    count: usize,
    iskeyword: &str,
) {
    let spec = KeywordSpec::parse(iskeyword);
    let mut cache = LineCache::default();
    for _ in 0..count.max(1) {
        let mut from = read_cursor(buf);
        if let Some(jumped) = fold_jump_back(buf, folds, from) {
            from = jumped;
            write_cursor(buf, from);
        }
        if let Some(prev) = prev_word_start(buf, &mut cache, from, big, &spec) {
            write_cursor(buf, prev);
        } else {
            break;
        }
    }
}

/// `e` / `E` — end of current/next word. See [`move_word_fwd`] for
/// `folds`.
///
/// `stop` is vim's `end_word(…, stop, …)` flag, set only by `cw` /
/// `cW`: with it, a FIRST iteration that starts on the last character
/// of a word does not move at all (`:h cw` — "cw" on the end of a word
/// changes only that character). Later iterations always walk, exactly
/// as vim clears `stop` at the end of its loop body.
pub fn move_word_end<B: Cursor + Query>(
    buf: &mut B,
    folds: &dyn FoldProvider,
    big: bool,
    count: usize,
    mut stop: bool,
    iskeyword: &str,
) {
    let spec = KeywordSpec::parse(iskeyword);
    let mut cache = LineCache::default();
    for _ in 0..count.max(1) {
        let mut from = read_cursor(buf);
        if let Some(jumped) = fold_jump_fwd(buf, &mut cache, folds, from) {
            from = jumped;
            write_cursor(buf, from);
        }
        let hold = stop && at_word_end(buf, &mut cache, from, big, &spec);
        stop = false;
        if hold {
            continue;
        }
        if let Some(end) = next_word_end(buf, &mut cache, from, big, &spec) {
            write_cursor(buf, end);
        } else {
            break;
        }
    }
}

/// Vim's `cw` stop test: `pos` holds a non-blank and the cell vim's
/// `inc_cursor()` would step onto holds a different class.
///
/// `inc_cursor()` lands on the row's VIRTUAL end-of-line cell before it
/// wraps, and `cls()` reads that cell as whitespace — so a word that
/// ends at end-of-line always satisfies the test.
fn at_word_end<B: Query + ?Sized>(
    buf: &B,
    cache: &mut LineCache,
    pos: Position,
    big: bool,
    iskeyword: &KeywordSpec,
) -> bool {
    let here = cls(buf, cache, pos, big, iskeyword);
    if here == CharKind::Space {
        return false;
    }
    let next = if pos.col + 1 < cache.char_count(buf, pos.row) {
        cls(
            buf,
            cache,
            Position::new(pos.row, pos.col + 1),
            big,
            iskeyword,
        )
    } else {
        CharKind::Space
    };
    next != here
}

/// `ge` / `gE` — end of previous word. Walks backward until
/// the cursor sits on the last char of a word (the next char
/// is a different kind, or end-of-line).
pub fn move_word_end_back<B: Cursor + Query>(
    buf: &mut B,
    big: bool,
    count: usize,
    iskeyword: &str,
) {
    let spec = KeywordSpec::parse(iskeyword);
    let mut cache = LineCache::default();
    for _ in 0..count.max(1) {
        let from = read_cursor(buf);
        match prev_word_end(buf, &mut cache, from, big, &spec) {
            Some(p) => write_cursor(buf, p),
            None => break,
        }
    }
}

/// True if `c` qualifies as a word character under `spec`.
fn is_word(c: char, spec: &KeywordSpec) -> bool {
    spec.matches(c)
}

/// Classify a char into vim's three "word kinds" so transitions
/// between them can drive `w` / `b` / `e`. `Big = true` collapses
/// `Word` and `Punct` into one bucket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CharKind {
    Word,
    Punct,
    Space,
}

fn char_kind(c: char, big: bool, iskeyword: &KeywordSpec) -> CharKind {
    if c.is_whitespace() {
        CharKind::Space
    } else if big || is_word(c, iskeyword) {
        // `Big` collapses Word + Punct into a single non-space bucket
        // so `W` / `B` / `E` skip across punctuation runs.
        CharKind::Word
    } else {
        CharKind::Punct
    }
}

/// Single-entry per-row line cache for word-motion scans.
///
/// Word scans (`w`/`b`/`e`/`ge`) step one character at a time and mostly
/// stay within a row before crossing to the next, so a single `(row,
/// Vec<char>)` slot collapses what used to be one whole-line clone *per
/// character examined* down to one clone *per row*. The row's chars are
/// materialized once (`read_line` + `collect()`), then both accessors are
/// O(1): `char_count` is the `Vec` length and `char_at` is a direct index
/// — the old `chars().nth(col)` re-decoded the line from its start on
/// EVERY step, making a `w` across a long line O(line²) in char decodes.
/// Every accessor mirrors [`read_line`] exactly — an out-of-bounds row
/// yields an empty `Vec`, so lookups are byte-for-byte identical to the
/// old `read_line_opt(..)?.chars()…` path (`chars().nth(col)` on an empty
/// string is `None`, matching the old early-return on an OOB row). The
/// cache holds an owned copy independent of `buf`, so it stays valid
/// across the cursor writes between counted iterations (word motions
/// never mutate text).
#[derive(Default)]
struct LineCache {
    row: usize,
    chars: Vec<char>,
    loaded: bool,
}

impl LineCache {
    /// Borrow row `row`'s chars, refreshing the slot when the scan
    /// crosses to a different row. Mirrors [`read_line`].
    #[inline]
    fn chars<B: Query + ?Sized>(&mut self, buf: &B, row: usize) -> &[char] {
        if !self.loaded || self.row != row {
            self.chars = read_line(buf, row).chars().collect();
            self.row = row;
            self.loaded = true;
        }
        &self.chars
    }

    /// Char count of row `row` — mirrors `line_chars(&read_line(buf, row))`.
    #[inline]
    fn char_count<B: Query + ?Sized>(&mut self, buf: &B, row: usize) -> usize {
        self.chars(buf, row).len()
    }

    /// Char at `pos`, or `None` past end-of-line / out-of-bounds row.
    /// Byte-for-byte identical to the pre-cache free `char_at`.
    #[inline]
    fn char_at<B: Query + ?Sized>(&mut self, buf: &B, pos: Position) -> Option<char> {
        self.chars(buf, pos.row).get(pos.col).copied()
    }
}

/// Step one position forward, wrapping into the next row.
///
/// The wrap is bounded by [`content_row_count`], never raw
/// [`read_row_count`](super::read_row_count): stepping past the last char of a trailing-`\n`
/// buffer must return `None` instead of landing on ropey's phantom
/// trailing empty row (which every other vertical motion already
/// excludes). A *real* empty last line (`"foo\n\n"`) stays reachable —
/// [`content_row_count`] only skips the single phantom row.
fn step_forward<B: Query + ?Sized>(
    buf: &B,
    cache: &mut LineCache,
    pos: Position,
) -> Option<Position> {
    let len = cache.char_count(buf, pos.row);
    if pos.col + 1 < len {
        return Some(Position::new(pos.row, pos.col + 1));
    }
    if pos.row + 1 < content_row_count(buf) {
        return Some(Position::new(pos.row + 1, 0));
    }
    None
}

/// Vim's `dec()` — step one position back, wrapping onto the previous row's
/// VIRTUAL end-of-line cell (column `len`, one past the last character), not
/// onto its last character.
///
/// That cell is what makes a backward word walk stop at a line boundary:
/// `cls()` reads the line's NUL terminator there and answers "whitespace", so
/// a same-class run cannot continue from one row onto the row above. Stepping
/// straight to `len - 1` instead lands on a real character, and `b` on
/// `"abc def\nghi jkl"` from `(1, 1)` walked all the way back to `(0, 4)`
/// where vim stays on `(1, 0)`.
///
/// On an empty previous row the cell is `(row - 1, 0)`, which is also the
/// position vim's "an empty line is a word" rule stops on.
fn dec<B: Query + ?Sized>(buf: &B, cache: &mut LineCache, pos: Position) -> Option<Position> {
    if pos.col > 0 {
        return Some(Position::new(pos.row, pos.col - 1));
    }
    if pos.row == 0 {
        return None;
    }
    let prev_row = pos.row - 1;
    Some(Position::new(prev_row, cache.char_count(buf, prev_row)))
}

/// Vim's `inc()` — the inverse of [`dec`]. Inside a row it advances by one,
/// which can land ON the virtual end-of-line cell; from that cell it wraps to
/// column 0 of the next row. The wrap is bounded by [`content_row_count`]
/// (see [`step_forward`]) so it can never step onto the phantom trailing row.
fn inc<B: Query + ?Sized>(buf: &B, cache: &mut LineCache, pos: Position) -> Option<Position> {
    if pos.col < cache.char_count(buf, pos.row) {
        return Some(Position::new(pos.row, pos.col + 1));
    }
    if pos.row + 1 < content_row_count(buf) {
        return Some(Position::new(pos.row + 1, 0));
    }
    None
}

/// Vim's `cls()` — the character class at `pos`, where the virtual
/// end-of-line cell (and any out-of-line position) reads as whitespace.
fn cls<B: Query + ?Sized>(
    buf: &B,
    cache: &mut LineCache,
    pos: Position,
    big: bool,
    iskeyword: &KeywordSpec,
) -> CharKind {
    cache
        .char_at(buf, pos)
        .map_or(CharKind::Space, |c| char_kind(c, big, iskeyword))
}

/// Vim's `LINEEMPTY(lnum)` — the row holds no characters at all.
fn line_empty<B: Query + ?Sized>(buf: &B, cache: &mut LineCache, row: usize) -> bool {
    cache.char_count(buf, row) == 0
}

fn next_word_start<B: Query + ?Sized>(
    buf: &B,
    cache: &mut LineCache,
    from: Position,
    big: bool,
    iskeyword: &KeywordSpec,
) -> Option<Position> {
    let start_kind = cache
        .char_at(buf, from)
        .map(|c| char_kind(c, big, iskeyword));
    let mut cur = from;
    // Skip the rest of the current word kind. Vim treats line
    // breaks as whitespace separators for `w`, so a row crossing
    // implicitly ends the current word — break and let the
    // skip-space pass handle anything beyond.
    if let Some(kind) = start_kind {
        while cache
            .char_at(buf, cur)
            .map(|c| char_kind(c, big, iskeyword))
            == Some(kind)
        {
            let prev_row = cur.row;
            match step_forward(buf, cache, cur) {
                Some(next) => {
                    cur = next;
                    if next.row != prev_row {
                        break;
                    }
                }
                None => return Some(end_of_buffer(buf)),
            }
        }
    } else {
        // `from` sits on an empty line. Vim counts an empty line as a word
        // (`:help word`), so `w` steps off it. For `W` (big word), empty
        // lines are not WORDs — skip through consecutive empty lines to
        // find the next non-empty line.
        {
            let next = step_forward(buf, cache, cur)?;
            cur = next;
        }
        if big {
            while cache.char_at(buf, cur).is_none() {
                let next = step_forward(buf, cache, cur)?;
                cur = next;
            }
        }
    }
    // Skip whitespace runs (within row + across rows) to land on
    // the next non-space char.
    while cache
        .char_at(buf, cur)
        .map(|c| char_kind(c, big, iskeyword))
        == Some(CharKind::Space)
    {
        match step_forward(buf, cache, cur) {
            Some(next) => cur = next,
            None => return Some(end_of_buffer(buf)),
        }
    }
    Some(cur)
}

/// One past the last char of the last CONTENT row — vim's "end of buffer"
/// for operator-context word motions, so `yw` at end-of-line yanks up to and
/// including the last char. Must use [`content_row_count`], not raw
/// [`read_row_count`](super::read_row_count): for a trailing-`\n` buffer the raw count's last row is
/// ropey's phantom empty row, and `yw` would anchor one past nothing instead
/// of one past the last real char.
fn end_of_buffer<B: Query + ?Sized>(buf: &B) -> Position {
    let last_row = content_row_count(buf).saturating_sub(1);
    let last_line = read_line(buf, last_row);
    Position::new(last_row, line_chars(&last_line))
}

fn prev_word_start<B: Query + ?Sized>(
    buf: &B,
    cache: &mut LineCache,
    from: Position,
    big: bool,
    iskeyword: &KeywordSpec,
) -> Option<Position> {
    // Vim's `bck_word(count = 1, bigword, stop = false)`. `b` and `B` always
    // pass `stop = false`, so the `sclass` early-out in vim's version can
    // never fire and is not reproduced here.
    let mut cur = dec(buf, cache, from)?; // vim: `dec_cursor() == -1` -> FAIL

    // Skip whitespace before the word, stopping on an empty line — an empty
    // line is a word (and a WORD) for the backward motions. Running out of
    // buffer inside that whitespace is vim's `dec_cursor() == -1 -> return
    // OK`: the motion succeeds where it stands.
    let mut on_empty_line = false;
    while cls(buf, cache, cur, big, iskeyword) == CharKind::Space {
        if cur.col == 0 && line_empty(buf, cache, cur.row) {
            on_empty_line = true;
            break;
        }
        match dec(buf, cache, cur) {
            Some(prev) => cur = prev,
            None => return Some(cur),
        }
    }
    if on_empty_line {
        return Some(cur);
    }

    // vim's `skip_chars(cls(), BACKWARD)` — walk back off the front of this
    // word, then `inc_cursor()` to undo the overshoot. Hitting the start of
    // the buffer mid-run is again a success where it stands, with no `inc`.
    let target = cls(buf, cache, cur, big, iskeyword);
    while cls(buf, cache, cur, big, iskeyword) == target {
        match dec(buf, cache, cur) {
            Some(prev) => cur = prev,
            None => return Some(cur),
        }
    }
    Some(inc(buf, cache, cur).unwrap_or(cur))
}

/// `ge` / `gE` — walk back to the end of the previous word. The
/// stopping rule mirrors `next_word_end`'s definition of "end":
/// non-whitespace position whose next char is a different kind
/// (or end-of-line / end-of-buffer).
fn prev_word_end<B: Query + ?Sized>(
    buf: &B,
    cache: &mut LineCache,
    from: Position,
    big: bool,
    iskeyword: &KeywordSpec,
) -> Option<Position> {
    // Vim's `bckend_word(count = 1, bigword, eol = false)`. `ge` and `gE`
    // both pass `eol = false`, so the "stop at end-of-line" arm of vim's
    // version can never fire and is not reproduced here.
    let sclass = cls(buf, cache, from, big, iskeyword);
    let mut cur = dec(buf, cache, from)?; // vim: `dec_cursor() == -1` -> FAIL

    // Move back off the start of the word the cursor was inside.
    if sclass != CharKind::Space {
        while cls(buf, cache, cur, big, iskeyword) == sclass {
            match dec(buf, cache, cur) {
                Some(prev) => cur = prev,
                None => return Some(cur),
            }
        }
    }

    // Move back to the end of the previous word, stopping on an empty line.
    while cls(buf, cache, cur, big, iskeyword) == CharKind::Space {
        if cur.col == 0 && line_empty(buf, cache, cur.row) {
            break;
        }
        match dec(buf, cache, cur) {
            Some(prev) => cur = prev,
            None => return Some(cur),
        }
    }
    Some(cur)
}

fn next_word_end<B: Query + ?Sized>(
    buf: &B,
    cache: &mut LineCache,
    from: Position,
    big: bool,
    iskeyword: &KeywordSpec,
) -> Option<Position> {
    // Vim's `end_word(count = 1, bigword, stop = false, empty = false)` —
    // `e` and `E` map to `end_word`, not `fwd_word`. The cursor advances at
    // least one cell, then walks forward until the *next* char is a different
    // kind (or eof). Two line-break details follow from vim's cursor never
    // leaving a real cell: `inc_cursor()` past a line's last char lands on the
    // virtual NUL cell, which `cls()` reports as whitespace, so a same-class
    // run always ends at end-of-line; and the NUL cell / empty lines read as
    // whitespace too, so the skip below crosses them (`empty = false` means
    // `e` does NOT stop on an empty line, unlike `w`).
    let mut cur = step_forward(buf, cache, from)?;
    while cache
        .char_at(buf, cur)
        .map(|c| char_kind(c, big, iskeyword))
        .is_none_or(|k| k == CharKind::Space)
    {
        match step_forward(buf, cache, cur) {
            // End of buffer mid-skip: vim's `inc_cursor() == -1` FAIL leaves
            // the cursor where it stands — possibly on a trailing empty line
            // (`"foo\n\n"` from the end of `foo` lands on the empty line,
            // which vim then clamps to column 0).
            None => return Some(cur),
            Some(next) => cur = next,
        }
    }
    let kind = cache
        .char_at(buf, cur)
        .map(|c| char_kind(c, big, iskeyword))?;
    loop {
        let Some(next) = step_forward(buf, cache, cur) else {
            return Some(cur);
        };
        // `step_forward` jumps straight onto the next row, but vim's
        // `inc_cursor()` lands on that row's virtual NUL cell first, where
        // `cls()` answers whitespace — so the run ends at end-of-line even
        // when the next line starts with the same kind. This is what stops
        // `e` mid-word at a line's last char instead of folding the next
        // line's word into the run.
        if next.row != cur.row {
            return Some(cur);
        }
        if cache
            .char_at(buf, next)
            .map(|c| char_kind(c, big, iskeyword))
            == Some(kind)
        {
            cur = next;
        } else {
            return Some(cur);
        }
    }
}

#[cfg(test)]
mod tests {
    use hjkl_buffer::{
        Position,
        View,
    };

    use super::super::tests::{
        ISK,
        at,
        folds,
    };
    use super::super::{
        move_down,
        move_line_end,
    };
    use super::*;

    #[test]
    fn move_word_fwd_skips_whitespace_runs() {
        let mut b = View::from_str("foo bar  baz");
        move_word_fwd(&mut b, &crate::types::NoopFoldProvider, false, 1, ISK);
        assert_eq!(at(&b), Position::new(0, 4));
        move_word_fwd(&mut b, &crate::types::NoopFoldProvider, false, 1, ISK);
        assert_eq!(at(&b), Position::new(0, 9));
    }

    #[test]
    fn move_word_fwd_separates_word_from_punct_in_small_w() {
        let mut b = View::from_str("foo.bar");
        move_word_fwd(&mut b, &crate::types::NoopFoldProvider, false, 1, ISK);
        assert_eq!(at(&b), Position::new(0, 3));
        move_word_fwd(&mut b, &crate::types::NoopFoldProvider, false, 1, ISK);
        assert_eq!(at(&b), Position::new(0, 4));
    }

    #[test]
    fn move_word_fwd_off_empty_line() {
        // vim: `w` on an empty line counts the empty line as a word and steps
        // to the first word of the next non-empty line.
        let mut b = View::from_str("foo\n\nbar");
        let mut sticky = None;
        {
            let f = folds(&b);
            move_down(&mut b, &f, 1, &mut sticky, 4);
        }
        assert_eq!(at(&b), Position::new(1, 0));
        move_word_fwd(&mut b, &crate::types::NoopFoldProvider, false, 1, ISK);
        assert_eq!(at(&b), Position::new(2, 0));
    }

    #[test]
    fn move_word_fwd_empty_line_stops_on_next_empty_line() {
        // Each empty line is its own word, so `w` from one blank line lands on
        // the next blank line, not skipping to the following text.
        let mut b = View::from_str("foo\n\n\nbar");
        let mut sticky = None;
        {
            let f = folds(&b);
            move_down(&mut b, &f, 1, &mut sticky, 4);
        }
        assert_eq!(at(&b), Position::new(1, 0));
        move_word_fwd(&mut b, &crate::types::NoopFoldProvider, false, 1, ISK);
        assert_eq!(at(&b), Position::new(2, 0));
    }

    #[test]
    fn move_word_fwd_big_collapses_word_and_punct() {
        let mut b = View::from_str("foo.bar baz");
        move_word_fwd(&mut b, &crate::types::NoopFoldProvider, true, 1, ISK);
        assert_eq!(at(&b), Position::new(0, 8));
    }

    /// `w` / `W` from the last word of a trailing-`\n` buffer must land one
    /// past the last char of the LAST REAL row — the same endpoint the
    /// non-terminated buffer produces — never on ropey's phantom trailing
    /// empty row. The vim layer's normal-mode clamp (`WordFwd` arm in
    /// `hjkl-vim/src/vim/motion/apply.rs`) pulls that one-past-end endpoint back
    /// to the last char, so the observable cursor stays put on nvim; the
    /// operator-context `yw` still yanks through the last char.
    #[test]
    fn move_word_fwd_at_eof_newline_terminated_stays_off_phantom_row() {
        // Rows: ["abc def", ""] — the trailing `\n` synthesizes the phantom
        // empty row. From the last char, `w` must not step onto it.
        let mut b = View::from_str("abc def\n");
        b.set_cursor(Position::new(0, 6));
        move_word_fwd(&mut b, &crate::types::NoopFoldProvider, false, 1, ISK);
        assert_eq!(at(&b), Position::new(0, 7));

        // Big-word `W` shares the same walk.
        let mut b = View::from_str("abc def\n");
        b.set_cursor(Position::new(0, 6));
        move_word_fwd(&mut b, &crate::types::NoopFoldProvider, true, 1, ISK);
        assert_eq!(at(&b), Position::new(0, 7));

        // Non-newline-terminated buffer behaves as before: same landing.
        let mut b = View::from_str("abc def");
        b.set_cursor(Position::new(0, 6));
        move_word_fwd(&mut b, &crate::types::NoopFoldProvider, false, 1, ISK);
        assert_eq!(at(&b), Position::new(0, 7));

        // A REAL empty last line ("foo\n\n" -> rows ["foo", "", ""]) stays
        // reachable: `w` off "foo" steps onto it, since only the single
        // phantom row is excluded by `content_row_count`.
        let mut b = View::from_str("foo\n\n");
        b.set_cursor(Position::new(0, 2));
        move_word_fwd(&mut b, &crate::types::NoopFoldProvider, false, 1, ISK);
        assert_eq!(at(&b), Position::new(1, 0));
    }

    /// `w` across a very long line. The old `LineCache::char_at` ran
    /// `chars().nth(col)`, re-decoding the line from its start on every
    /// step — a 2000-char walk was O(line²) char decodes. The per-row
    /// `Vec<char>` cache indexes in O(1); this pins the landing position
    /// (the word start past the whitespace at the far end) so the
    /// refactor cannot drift the walk.
    #[test]
    fn move_word_fwd_across_long_line_lands_correctly() {
        let mut line = "word ".repeat(400); // 2000 chars
        line.push_str("target");
        let mut b = View::from_str(&line);
        // 400 `w` steps: one per "word", landing on "target"'s start.
        move_word_fwd(&mut b, &crate::types::NoopFoldProvider, false, 400, ISK);
        assert_eq!(at(&b), Position::new(0, 2000));
    }

    /// `e` / `E` from the last word of a trailing-`\n` buffer stays on the
    /// last char — no next word end exists. `e` never returned the phantom
    /// row (its walk gives up when `char_at` reads `None` there); this pins
    /// the behavior against a future `step_forward` change.
    #[test]
    fn move_word_end_at_eof_newline_terminated_stays_on_last_char() {
        let mut b = View::from_str("abc def\n");
        b.set_cursor(Position::new(0, 6));
        move_word_end(
            &mut b,
            &crate::types::NoopFoldProvider,
            false,
            1,
            false,
            ISK,
        );
        assert_eq!(at(&b), Position::new(0, 6));

        // Non-newline-terminated buffer behaves as before.
        let mut b = View::from_str("abc def");
        b.set_cursor(Position::new(0, 6));
        move_word_end(
            &mut b,
            &crate::types::NoopFoldProvider,
            false,
            1,
            false,
            ISK,
        );
        assert_eq!(at(&b), Position::new(0, 6));
    }

    #[test]
    fn move_word_back_lands_on_word_start() {
        let mut b = View::from_str("foo bar baz");
        move_line_end(&mut b);
        assert_eq!(at(&b), Position::new(0, 10));
        move_word_back(&mut b, &crate::types::NoopFoldProvider, false, 1, ISK);
        assert_eq!(at(&b), Position::new(0, 8));
        move_word_back(&mut b, &crate::types::NoopFoldProvider, false, 2, ISK);
        assert_eq!(at(&b), Position::new(0, 0));
    }

    #[test]
    fn move_word_end_lands_on_last_char() {
        let mut b = View::from_str("foo bar");
        move_word_end(
            &mut b,
            &crate::types::NoopFoldProvider,
            false,
            1,
            false,
            ISK,
        );
        assert_eq!(at(&b), Position::new(0, 2));
        move_word_end(
            &mut b,
            &crate::types::NoopFoldProvider,
            false,
            1,
            false,
            ISK,
        );
        assert_eq!(at(&b), Position::new(0, 6));
    }

    /// `e` from mid-word stops at the end of the CURRENT word even when that
    /// word ends at end-of-line: vim's `inc_cursor()` past the last char lands
    /// on the virtual NUL cell (class whitespace), ending the same-class run
    /// there. `step_forward` jumps straight onto the next row, so without the
    /// boundary check the run folded the next line's word in and `e` from
    /// `bar` in `"foo bar\nbaz"` landed on `baz`'s end.
    #[test]
    fn move_word_end_mid_word_at_line_end_stays_on_line() {
        let mut b = View::from_str("foo bar\nbaz\n");
        b.set_cursor(Position::new(0, 4));
        move_word_end(
            &mut b,
            &crate::types::NoopFoldProvider,
            false,
            1,
            false,
            ISK,
        );
        assert_eq!(at(&b), Position::new(0, 6));

        // `E` (big word) shares `end_word`, so it gets the same boundary.
        let mut b = View::from_str("foo bar\nbaz\n");
        b.set_cursor(Position::new(0, 4));
        move_word_end(&mut b, &crate::types::NoopFoldProvider, true, 1, false, ISK);
        assert_eq!(at(&b), Position::new(0, 6));
    }

    /// `e` from the END of a word at end-of-line DOES cross to the next line's
    /// next word end — the boundary only stops a run the cursor is inside.
    #[test]
    fn move_word_end_from_word_end_crosses_line() {
        let mut b = View::from_str("foo bar\nbaz qux\n");
        b.set_cursor(Position::new(0, 6));
        move_word_end(
            &mut b,
            &crate::types::NoopFoldProvider,
            false,
            1,
            false,
            ISK,
        );
        assert_eq!(at(&b), Position::new(1, 2));
    }

    /// `e` crosses empty lines (vim's `end_word` passes `empty = false`; only
    /// `w` treats an empty line as a word). The whitespace skip must treat a
    /// row with no characters — `char_at` reads `None` there — as whitespace
    /// and keep stepping, instead of giving up and leaving the cursor put.
    #[test]
    fn move_word_end_crosses_empty_lines() {
        let mut b = View::from_str("foo\n\nbar\n");
        b.set_cursor(Position::new(0, 2));
        move_word_end(
            &mut b,
            &crate::types::NoopFoldProvider,
            false,
            1,
            false,
            ISK,
        );
        assert_eq!(at(&b), Position::new(2, 2));

        // Consecutive empty lines, counted motion.
        let mut b = View::from_str("foo\n\n\nbar\n");
        b.set_cursor(Position::new(0, 2));
        move_word_end(
            &mut b,
            &crate::types::NoopFoldProvider,
            false,
            2,
            false,
            ISK,
        );
        assert_eq!(at(&b), Position::new(3, 2));
    }

    /// `e` from the end of the last word of a buffer that ends in empty
    /// lines lands on the FIRST empty line (vim's cursor ends where the
    /// `inc_cursor()` FAIL fired, then clamps to column 0) — it must not
    /// bail back to the starting word.
    #[test]
    fn move_word_end_crosses_empty_lines_to_eof() {
        let mut b = View::from_str("foo\n\n");
        b.set_cursor(Position::new(0, 2));
        move_word_end(
            &mut b,
            &crate::types::NoopFoldProvider,
            false,
            1,
            false,
            ISK,
        );
        assert_eq!(at(&b), Position::new(1, 0));

        let mut b = View::from_str("foo\n\n\n");
        b.set_cursor(Position::new(0, 2));
        move_word_end(
            &mut b,
            &crate::types::NoopFoldProvider,
            false,
            1,
            false,
            ISK,
        );
        assert_eq!(at(&b), Position::new(2, 0));
    }

    /// `e` skipping trailing spaces at a line end crosses the break to the
    /// next word's end; from a space before a line-ending word it lands on
    /// that word's end on the same line.
    #[test]
    fn move_word_end_trailing_whitespace_wraps_like_vim() {
        let mut b = View::from_str("foo   \nbar\n");
        b.set_cursor(Position::new(0, 2));
        move_word_end(
            &mut b,
            &crate::types::NoopFoldProvider,
            false,
            1,
            false,
            ISK,
        );
        assert_eq!(at(&b), Position::new(1, 2));

        let mut b = View::from_str("foo  bar\nbaz\n");
        b.set_cursor(Position::new(0, 3));
        move_word_end(
            &mut b,
            &crate::types::NoopFoldProvider,
            false,
            1,
            false,
            ISK,
        );
        assert_eq!(at(&b), Position::new(0, 7));
    }

    /// `e` from a space run that runs off the end of the LAST line lands on
    /// the line's last space, not back at the starting column.
    #[test]
    fn move_word_end_trailing_whitespace_at_eof_lands_on_last_char() {
        let mut b = View::from_str("foo\nbar   ");
        b.set_cursor(Position::new(1, 3));
        move_word_end(
            &mut b,
            &crate::types::NoopFoldProvider,
            false,
            1,
            false,
            ISK,
        );
        assert_eq!(at(&b), Position::new(1, 5));
    }

    /// Counted `e`/`E` across several line endings compound one `end_word`
    /// per press — `3e` from `foo` over `"foo bar baz\nqux quux\n"` lands on
    /// `qux`'s end, and `eeee` from mid-`foo` runs end-by-end without folding
    /// lines together.
    #[test]
    fn move_word_end_counts_wrap_line_endings() {
        let mut b = View::from_str("foo bar baz\nqux quux\n");
        move_word_end(
            &mut b,
            &crate::types::NoopFoldProvider,
            false,
            3,
            false,
            ISK,
        );
        assert_eq!(at(&b), Position::new(0, 10));

        let mut b = View::from_str("foo bar baz\nqux quux\n");
        b.set_cursor(Position::new(0, 1));
        move_word_end(
            &mut b,
            &crate::types::NoopFoldProvider,
            false,
            4,
            false,
            ISK,
        );
        assert_eq!(at(&b), Position::new(1, 2));
    }

    #[test]
    fn move_word_end_back_lands_on_prev_word_end() {
        let mut b = View::from_str("foo bar baz");
        b.set_cursor(Position::new(0, 9));
        move_word_end_back(&mut b, false, 1, ISK);
        assert_eq!(at(&b), Position::new(0, 6));
        move_word_end_back(&mut b, false, 1, ISK);
        assert_eq!(at(&b), Position::new(0, 2));
    }

    /// vim's `dec()` steps from column 0 onto the previous row's VIRTUAL
    /// end-of-line cell, whose class is whitespace — that is what ends a
    /// same-class run at the line boundary. Stepping to the last character
    /// instead let the run continue onto the row above, so `b` from inside
    /// the first word of row 1 walked back into row 0. Every expectation
    /// measured on neovim 0.12.4.
    #[test]
    fn move_word_back_stops_at_the_line_boundary() {
        // Inside "ghi": the word start is on this row, so `b` stays here.
        let mut b = View::from_str("abc def\nghi jkl");
        b.set_cursor(Position::new(1, 1));
        move_word_back(&mut b, &crate::types::NoopFoldProvider, false, 1, ISK);
        assert_eq!(at(&b), Position::new(1, 0));

        // Same for `B` over a punctuation-heavy WORD.
        let mut b = View::from_str("'self.x'\n(foo) a, {xy}  ");
        b.set_cursor(Position::new(1, 1));
        move_word_back(&mut b, &crate::types::NoopFoldProvider, true, 1, ISK);
        assert_eq!(at(&b), Position::new(1, 0));

        // From column 0 there IS no word start left on the row, so the
        // motion crosses — onto the previous word's start, not into it.
        let mut b = View::from_str("abc def\nghi jkl");
        b.set_cursor(Position::new(1, 0));
        move_word_back(&mut b, &crate::types::NoopFoldProvider, false, 1, ISK);
        assert_eq!(at(&b), Position::new(0, 4));
    }

    /// An empty line is a word (and a WORD) for the backward motions: the
    /// whitespace skip stops on it instead of running through to the
    /// paragraph above.
    #[test]
    fn move_word_back_stops_on_an_empty_line() {
        let mut b = View::from_str("abc\n\ndef");
        b.set_cursor(Position::new(2, 1));
        move_word_back(&mut b, &crate::types::NoopFoldProvider, false, 1, ISK);
        assert_eq!(at(&b), Position::new(2, 0));
        move_word_back(&mut b, &crate::types::NoopFoldProvider, false, 1, ISK);
        assert_eq!(at(&b), Position::new(1, 0));
    }

    /// `ge` inside the first word of the buffer has no previous word end to
    /// find. vim walks off the front and succeeds at the buffer start; the
    /// old walk returned without moving at all.
    #[test]
    fn move_word_end_back_inside_first_word_lands_at_buffer_start() {
        let mut b = View::from_str("abc def\nghi jkl");
        b.set_cursor(Position::new(0, 2));
        move_word_end_back(&mut b, false, 1, ISK);
        assert_eq!(at(&b), Position::new(0, 0));

        let mut b = View::from_str("'self.x'\n(foo) a, {xy}  ");
        b.set_cursor(Position::new(0, 4));
        move_word_end_back(&mut b, true, 1, ISK);
        assert_eq!(at(&b), Position::new(0, 0));
    }

    #[test]
    fn move_word_end_back_big_skips_punct() {
        let mut b = View::from_str("foo-bar qux");
        b.set_cursor(Position::new(0, 10));
        move_word_end_back(&mut b, true, 1, ISK);
        assert_eq!(at(&b), Position::new(0, 6));
    }

    #[test]
    fn move_word_end_back_crosses_lines() {
        let mut b = View::from_str("abc\ndef");
        b.set_cursor(Position::new(1, 2));
        move_word_end_back(&mut b, false, 1, ISK);
        assert_eq!(at(&b), Position::new(0, 2));
    }
}
