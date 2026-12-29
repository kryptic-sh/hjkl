//! Rope line-boundary and row-length helpers.

// ── Rope line helpers (free functions over &ropey::Rope) ─────────────

/// Largest char-boundary byte index `<= byte_idx` (clamped to rope length).
///
/// Byte offsets that arrive from outside the rope — LSP positions clamped to
/// `len_bytes`, a stale tree-sitter node range — can land in the middle of a
/// multi-byte char (e.g. a 4-byte emoji whose last byte sits at `N-1` while
/// the clamp produced `N-3`). `ropey::Rope::byte_slice` panics on a
/// non-aligned index, so callers must floor first. Uses ropey's own
/// conversion, which is safe for any byte value `<= len_bytes`:
/// `byte_to_char` returns the index of the char *containing* a non-boundary
/// byte. For an already char-aligned, in-bounds index this is the identity.
pub fn floor_char_boundary(rope: &ropey::Rope, byte_idx: usize) -> usize {
    let byte_idx = byte_idx.min(rope.len_bytes());
    rope.char_to_byte(rope.byte_to_char(byte_idx))
}

/// Absolute byte index where row `row`'s content ends — the first byte of the
/// separator ropey split on, or `len_bytes()` for the final row.
///
/// ropey's default `unicode_lines` feature splits on `\r`, U+000B, U+000C,
/// U+0085 and U+2028 / U+2029 as well as `\n`, and those are 1–3 bytes wide.
/// `line_to_byte(row + 1)` points just past the separator, so stepping back a
/// hard-coded one byte lands *inside* a multi-byte one; flooring to the
/// enclosing char start snaps to the separator's first byte, which is exactly
/// the end of this row's content. `\r\n` is unaffected: `\n` begins a char, so
/// the floor is the identity and a CRLF row keeps its trailing `\r` — the same
/// rule [`crate::rope_row_range_str`]'s engine-side twin applies.
fn rope_line_content_end(rope: &ropey::Rope, row: usize) -> usize {
    if row + 1 >= rope.len_lines() {
        return rope.len_bytes();
    }
    let step_back = rope.line_to_byte(row + 1).saturating_sub(1);
    floor_char_boundary(rope, step_back)
}

/// Return logical line `row` as a `String`, stripping the line separator that
/// ropey includes for non-final lines.
pub fn rope_line_str(rope: &ropey::Rope, row: usize) -> String {
    // Preserves the previous contract: ropey panics for `row >= len_lines()`.
    let start = rope.line_to_byte(row);
    rope.byte_slice(start..rope_line_content_end(rope, row))
        .to_string()
}

/// Byte length of logical line `row` (excluding the line separator).
///
/// A `row` at or past `len_lines()` answers 0 rather than panicking: this is
/// `pub`, so the row can arrive from a caller holding a position that went
/// stale against a shrunken rope, and `ropey::Rope::line` panics on one.
pub fn rope_line_bytes(rope: &ropey::Rope, row: usize) -> usize {
    if row >= rope.len_lines() {
        return 0;
    }
    rope_line_content_end(rope, row).saturating_sub(rope.line_to_byte(row))
}

/// Char count of logical line `row` (excluding the line separator).
///
/// Out of range (`row >= len_lines()`) answers 0, for the same reason as
/// [`rope_line_bytes`]: a stale row from a `pub` caller must not panic ropey.
pub fn rope_line_char_count(rope: &ropey::Rope, row: usize) -> usize {
    if row >= rope.len_lines() {
        return 0;
    }
    let end = rope_line_content_end(rope, row);
    rope.byte_to_char(end)
        .saturating_sub(rope.byte_to_char(rope.line_to_byte(row)))
}

/// Char index from `(row, col)` where `col` is a char index within the line.
/// Both coordinates are clamped to the rope's bounds so a position that went
/// stale (e.g. another view shrank the shared `Buffer` between the caller's
/// clamp and this call) can never panic `line_to_char`.
pub fn pos_to_char_idx(rope: &ropey::Rope, row: usize, col: usize) -> usize {
    let row = row.min(rope.len_lines().saturating_sub(1));
    let line_start = rope.line_to_char(row);
    let line_char_count = rope_line_char_count(rope, row);
    line_start + col.min(line_char_count)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ropey's default `unicode_lines` feature splits on more than `\n`, and
    /// those separators are 1–3 bytes wide. A row helper that strips a literal
    /// `'\n'` — or subtracts a hard-coded one byte — leaves the separator in
    /// the row's content, so the row reads one or more chars longer than it is.
    /// Found by the `handle_key` fuzz target via the curswant invariant.
    #[test]
    fn line_helpers_strip_every_line_separator() {
        // `\r\n` is deliberately absent: ropey makes it one break, and the
        // established rule (`rope_row_range_str`) keeps the `\r` as content.
        for sep in ["\r", "\u{0b}", "\u{0c}", "\u{85}", "\u{2028}", "\u{2029}"] {
            let rope = ropey::Rope::from_str(&format!("ab{sep}cd{sep}ef"));
            assert_eq!(rope.len_lines(), 3, "separator {sep:?} must split rows");
            for row in 0..3 {
                let expect = ["ab", "cd", "ef"][row];
                assert_eq!(
                    rope_line_str(&rope, row),
                    expect,
                    "rope_line_str kept separator {sep:?} in row {row}"
                );
                assert_eq!(
                    rope_line_bytes(&rope, row),
                    expect.len(),
                    "rope_line_bytes counted separator {sep:?} in row {row}"
                );
                assert_eq!(
                    rope_line_char_count(&rope, row),
                    expect.chars().count(),
                    "rope_line_char_count counted separator {sep:?} in row {row}"
                );
            }
        }
    }

    /// The three helpers must agree with each other on every row: they are
    /// three views of one length, and the curswant invariant compares a column
    /// derived from one against a clamp derived from another.
    #[test]
    fn line_helpers_agree_with_each_other() {
        let rope = ropey::Rope::from_str("ab\r\ncd\re\u{2028}f\u{85}\u{0c}g\nh");
        for row in 0..rope.len_lines() {
            let s = rope_line_str(&rope, row);
            assert_eq!(
                rope_line_bytes(&rope, row),
                s.len(),
                "bytes differ on {row}"
            );
            assert_eq!(
                rope_line_char_count(&rope, row),
                s.chars().count(),
                "char count differs on row {row}"
            );
        }
    }

    /// The line-measuring helpers are `pub`, so a stale row can reach them from
    /// outside; ropey would panic on it. Multi-byte content keeps the two
    /// answers distinguishable — a byte count silently used as a char count is
    /// the bug the separate helpers exist to prevent.
    #[test]
    fn line_measures_answer_zero_past_the_last_row() {
        let rope = ropey::Rope::from_str("café\nx");
        assert_eq!(rope.len_lines(), 2);

        // Non-final line: the '\n' is excluded from both measures.
        assert_eq!(rope_line_bytes(&rope, 0), 5);
        assert_eq!(rope_line_char_count(&rope, 0), 4);

        // Last line, no trailing newline: nothing to subtract.
        assert_eq!(rope_line_bytes(&rope, 1), 1);
        assert_eq!(rope_line_char_count(&rope, 1), 1);

        // Out of range: 0, not a panic.
        assert_eq!(rope_line_bytes(&rope, 2), 0);
        assert_eq!(rope_line_char_count(&rope, 2), 0);
        assert_eq!(rope_line_bytes(&rope, usize::MAX), 0);
        assert_eq!(rope_line_char_count(&rope, usize::MAX), 0);
    }
}
