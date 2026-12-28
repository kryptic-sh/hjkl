//! Vim-shaped cursor motions, computed over the SPEC trait surface.
//!
//! Patch C (0.0.30) relocated the 24 motion helpers from `hjkl-buffer`
//! into the engine; bodies were concrete over `&mut hjkl_buffer::View`
//! at the time. **0.0.40 (Patch C-δ.5)** lifts every motion fn — and
//! the ten internal helpers — to a `B: Cursor + Query` bound, with
//! fold-aware vertical / screen-vertical motions taking a separate
//! `&dyn FoldProvider` parameter so callers thread their own fold
//! storage through. `Editor` itself remains concrete over
//! `hjkl_buffer::View` until the 0.1.0 freeze patch.
//!
//! Cast plumbing: motion bodies still walk vim's `Position { row, col
//! : usize }` shape internally — converting to/from the engine's
//! grapheme-indexed [`Pos { line: u32, col: u32 }`](crate::types::Pos)
//! at the trait boundary keeps the body diff small and lets the
//! grapheme story land later without re-touching every motion. The
//! cast is a const-time `as`-coercion at the read-cursor / write-cursor
//! / read-line sites.
//!
//! Vertical motions (`move_up` / `move_down` / `move_screen_up` /
//! `move_screen_down`) take a caller-owned `sticky_col` (vim's
//! `curswant`) so bouncing through a shorter row doesn't drag the
//! cursor back to col 0. Word motions (`move_word_*`) take an
//! `iskeyword` spec so the host can change it without re-publishing
//! it onto the buffer. Both have lived as `Editor` fields since 0.0.28.

mod brackets;
mod horizontal;
mod paragraph;
mod vertical;
mod viewport;
mod word;

pub use brackets::{
    match_bracket,
    matching_bracket_pos,
};
pub use horizontal::{
    find_char_on_line,
    move_backspace_back,
    move_first_non_blank,
    move_goto_column,
    move_last_non_blank,
    move_left,
    move_line_end,
    move_line_start,
    move_right_in_line,
    move_right_to_end,
    move_space_fwd,
};
pub use paragraph::{
    move_paragraph_next,
    move_paragraph_prev,
    move_section_backward,
    move_section_end_backward,
    move_section_end_forward,
    move_section_forward,
};
pub use vertical::{
    move_bottom,
    move_down,
    move_first_non_blank_line,
    move_first_non_blank_next_line,
    move_first_non_blank_prev_line,
    move_screen_down,
    move_screen_up,
    move_top,
    move_up,
};
pub use viewport::{
    move_viewport_bottom,
    move_viewport_middle,
    move_viewport_top,
};
pub use word::{
    move_word_back,
    move_word_end,
    move_word_end_back,
    move_word_fwd,
};

use hjkl_buffer::Position;

use crate::types::{
    Cursor,
    FoldProvider,
    Pos,
    Query,
};

// ── Pos ⇄ Position cast helpers ─────────────────────────────────────

/// Read the cursor as a `Position` (the row/col `usize` shape every
/// motion body uses internally). One inline cast at the trait boundary.
#[inline]
pub(super) fn read_cursor<B: Cursor + ?Sized>(buf: &B) -> Position {
    let p = Cursor::cursor(buf);
    Position::new(p.line as usize, p.col as usize)
}

/// Write a `Position` cursor back through the trait surface.
#[inline]
pub(super) fn write_cursor<B: Cursor + ?Sized>(buf: &mut B, pos: Position) {
    Cursor::set_cursor(
        buf,
        Pos {
            line: pos.row as u32,
            col: pos.col as u32,
        },
    );
}

/// Read line `row`, returning `None` if out of bounds. Mirrors the
/// pre-0.0.40 `View::line(row) -> Option<&str>` shape every motion
/// body uses. Bounded by `line_count`, which can stop short of the
/// rows `Query::line` itself would still answer.
#[inline]
pub(super) fn read_line_opt<B: Query + ?Sized>(buf: &B, row: usize) -> Option<String> {
    let n = Query::line_count(buf) as usize;
    if row >= n {
        return None;
    }
    Query::line(buf, row as u32)
}

/// Read line `row` as an owned `String`, returning an empty `String` for
/// out-of-bounds rows. All motion helpers that used `read_line(…).unwrap_or("")`
/// now call this directly.
pub(super) fn read_line<B: Query + ?Sized>(buf: &B, row: usize) -> String {
    read_line_opt(buf, row).unwrap_or_default()
}

/// Number of lines (mirrors pre-0.0.40 `View::row_count() -> usize`).
#[inline]
pub(super) fn read_row_count<B: Query + ?Sized>(buf: &B) -> usize {
    Query::line_count(buf) as usize
}

/// Row count clamped to skip vim's single phantom trailing empty row.
///
/// `ropey`'s `len_lines()` always synthesizes one extra empty final "line"
/// when the buffer text ends in `\n` (vim treats that `\n` as a line
/// *terminator*, not a separator). `G` (`move_bottom`) already accounted for
/// this; every other vertical/viewport motion that clamps against the
/// buffer's row count (`j`/`k`/`H`/`M`/`L`/wrapped-line stepping) must use
/// this instead of raw [`read_row_count`] so they all agree with `G` on
/// where the buffer "ends". A buffer whose *real* last line happens to be
/// empty (e.g. `"foo\n\n"`) is untouched — only a single trailing phantom
/// row is ever skipped, and single-row buffers (`""`, `"\n"`) are left
/// alone entirely (their one row is real, not phantom).
///
/// The emptiness test reads the row's byte length instead of cloning the row
/// into a `String` — `Query::line_bytes(row) == 0` iff `line(row).is_empty()`
/// for every backend (the canonical `View` override reads the rope slice's
/// length under one lock with no allocation), and this runs on every `j`/`k`.
///
/// Also the shared helper for hjkl-ex's `range.rs` and `global.rs` — those
/// consumers must call this rather than re-inline the logic.
pub fn content_row_count<B: Query + ?Sized>(buf: &B) -> usize {
    let raw_count = read_row_count(buf);
    let raw_last = raw_count.saturating_sub(1);
    // `raw_last < raw_count` here, so the row is always in bounds.
    if raw_last > 0 && buf.line_bytes(raw_last) == 0 {
        raw_last
    } else {
        raw_count
    }
}

// ── Generic helpers ─────────────────────────────────────────────────

/// Returns the char count of `line` — the column you'd see when the
/// cursor is parked one past the end.
pub(super) fn line_chars(line: &str) -> usize {
    line.chars().count()
}

/// Last valid column for normal-mode motions (`hjkl`, etc.).
/// Empty rows clamp at 0; otherwise it's `chars - 1`.
pub(super) fn last_col(line: &str) -> usize {
    line_chars(line).saturating_sub(1)
}

/// Vim's `hasFolding()` — the row range `(first, last)` of the CLOSED
/// fold covering `row`, or `None` when `row` is not inside one.
///
/// Derived from the visible-row surface rather than a fold list: a
/// closed fold keeps its first row visible and hides every row after
/// it, so the fold's first row is the last visible row at or before
/// `row`, and its last row is the one just before the next visible
/// row. Nested closed folds fall out for free — every row they hide is
/// hidden here too. A fold covering a single row hides nothing and so
/// answers `None`, which is also what vim does: `'foldminlines'`
/// defaults to 1, and a one-line fold is never displayed closed.
pub(super) fn closed_fold_at(
    folds: &dyn FoldProvider,
    row_count: usize,
    row: usize,
) -> Option<(usize, usize)> {
    let first = if folds.is_row_hidden(row) {
        folds.prev_visible_row(row)?
    } else {
        row
    };
    if !folds.is_row_hidden(first + 1) {
        return None;
    }
    let last = match folds.next_visible_row(first, row_count) {
        Some(next) => next.saturating_sub(1),
        None => row_count.saturating_sub(1),
    };
    Some((first, last))
}

#[cfg(test)]
mod tests {
    use hjkl_buffer::{
        Position,
        View,
    };

    use crate::buffer_impl::SnapshotFoldProvider;
    use crate::types::Pos;

    /// Default `iskeyword` spec used by tests — matches vim's default
    /// (`@,48-57,_,192-255`) and the engine's `Settings::default()`.
    pub(super) const ISK: &str = "@,48-57,_,192-255";

    pub(super) fn at(b: &View) -> Position {
        b.cursor()
    }

    /// Build a [`SnapshotFoldProvider`] from the supplied buffer.
    /// Tests build this once per assertion since the fold list is
    /// tiny — production call sites in `vim.rs` mirror this shape.
    /// Snapshot decouples from the buffer's lifetime so the caller
    /// can re-borrow `&mut buf` for the motion fn.
    pub(super) fn folds(b: &View) -> SnapshotFoldProvider {
        SnapshotFoldProvider::from_buffer(b)
    }

    #[test]
    fn motions_module_compiles_against_concrete_buffer() {
        // Compile-time assertion that the engine motions module is
        // physically reachable via the concrete `hjkl_buffer::View`.
        // 0.0.40 (Patch C-δ.5) lifted the bound to `B: Cursor + Query`;
        // the canonical concrete `View` still drives motions.
        let mut b = View::from_str("hello");
        super::move_right_in_line(&mut b, 1);
        assert_eq!(b.cursor(), Position::new(0, 1));
    }

    /// Mock-buffer compile-test: a non-canonical `Cursor + Query` impl
    /// drives motions correctly. Verifies the lift is on the trait
    /// surface — not pinned to `hjkl_buffer::View` — by exercising
    /// every public motion that doesn't need fold or viewport state.
    #[test]
    fn motions_drive_non_canonical_cursor_query_impl() {
        use std::borrow::Cow;

        struct MockBuf {
            lines: Vec<String>,
            cursor: Pos,
        }

        impl crate::types::Cursor for MockBuf {
            fn cursor(&self) -> Pos {
                self.cursor
            }

            fn set_cursor(&mut self, pos: Pos) {
                self.cursor = pos;
            }

            fn byte_offset(&self, _pos: Pos) -> usize {
                0
            }

            fn pos_at_byte(&self, _byte: usize) -> Pos {
                Pos::ORIGIN
            }
        }

        impl crate::types::Query for MockBuf {
            fn line_count(&self) -> u32 {
                self.lines.len() as u32
            }

            fn line(&self, idx: u32) -> Option<String> {
                self.lines.get(idx as usize).cloned()
            }

            fn len_bytes(&self) -> usize {
                self.lines
                    .iter()
                    .map(|l| l.len() + 1)
                    .sum::<usize>()
                    .saturating_sub(1)
            }

            fn slice(&self, _range: core::ops::Range<Pos>) -> Cow<'_, str> {
                Cow::Borrowed("")
            }
        }

        let mut m = MockBuf {
            lines: vec!["foo bar".into(), "baz qux".into()],
            cursor: Pos::ORIGIN,
        };

        // h/l/0/$
        super::move_right_in_line(&mut m, 2);
        assert_eq!(m.cursor, Pos::new(0, 2));
        super::move_left(&mut m, 1);
        assert_eq!(m.cursor, Pos::new(0, 1));
        super::move_line_end(&mut m);
        assert_eq!(m.cursor, Pos::new(0, 6));
        super::move_line_start(&mut m);
        assert_eq!(m.cursor, Pos::new(0, 0));

        // Word motion via the non-canonical buffer.
        super::move_word_fwd(&mut m, &crate::types::NoopFoldProvider, false, 1, ISK);
        assert_eq!(m.cursor, Pos::new(0, 4));

        // gg / G via the non-canonical buffer.
        super::move_bottom(&mut m, 0);
        assert_eq!(m.cursor.line, 1);
        super::move_top(&mut m);
        assert_eq!(m.cursor, Pos::new(0, 0));
    }
}
