//! Row-range to byte-range and UTF-16 offset conversion for partial formatting.

// ── Range types ───────────────────────────────────────────────────────────────

/// Row range for partial-file formatting (inclusive on both ends).
///
/// Row indices are 0-based and refer to the buffer's line numbering. Both
/// fields are public so callers can construct values directly without a
/// constructor. The range is semantically closed: `start_row..=end_row`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RangeSpec {
    pub start_row: usize,
    pub end_row: usize,
}

/// Convert a row range (0-based, inclusive) to byte offsets into `source`.
///
/// Returns `(start_byte, end_byte)` where:
/// - `start_byte` is the byte offset of the first byte of `start_row`.
/// - `end_byte` is the byte offset just past the last byte of `end_row`
///   (i.e. the position after `end_row`'s trailing `\n`, or `source.len()`
///   when the row is the last and has no trailing newline).
///
/// Rows beyond the last line are clamped to `source.len()`.
pub fn row_range_to_byte_range(source: &str, range: RangeSpec) -> (usize, usize) {
    let mut start_byte = 0usize;
    let mut end_byte = source.len();
    let mut row = 0usize;
    let mut byte_pos = 0usize;
    let bytes = source.as_bytes();

    while byte_pos <= bytes.len() {
        // Find the end of the current row (exclusive — position after '\n').
        let row_end = bytes[byte_pos..]
            .iter()
            .position(|&b| b == b'\n')
            .map_or(bytes.len(), |nl| byte_pos + nl + 1);

        if row == range.start_row {
            start_byte = byte_pos;
        }
        if row == range.end_row {
            end_byte = row_end;
            break;
        }

        row += 1;
        byte_pos = row_end;
        if byte_pos >= bytes.len() {
            break;
        }
    }

    (start_byte, end_byte)
}

/// Convert a byte offset into `source` to a UTF-16 code-unit count of the
/// prefix — the offset units prettier (a JS tool) expects for
/// `--range-start`/`--range-end`. `byte` is snapped down to a char boundary
/// defensively.
pub fn byte_to_utf16(source: &str, byte: usize) -> usize {
    let mut b = byte.min(source.len());
    while b > 0 && !source.is_char_boundary(b) {
        b -= 1;
    }
    source[..b].encode_utf16().count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write as _;

    // ── row_range_to_byte_range unit tests ────────────────────────────────

    #[test]
    fn prettier_range_flag_emission_byte_offsets() {
        // Source: 12 lines; verify byte offsets for rows 5..=10.
        let mut source = String::new();
        for i in 0..12 {
            let _ = writeln!(source, "line{i}");
        }

        let range = RangeSpec {
            start_row: 5,
            end_row: 10,
        };
        let (start_byte, end_byte) = row_range_to_byte_range(&source, range);

        // Each "lineN\n" is 6 bytes for N 0..=9 (5 chars + \n).
        // But "line10\n" is 7 bytes. Rows 0..=4 are "line0\n".."line4\n" = 5*6=30 bytes.
        let expected_start: usize = (0..5).map(|i: usize| format!("line{i}\n").len()).sum();
        let expected_end: usize = (0..=10).map(|i: usize| format!("line{i}\n").len()).sum();

        assert_eq!(
            start_byte, expected_start,
            "start_byte must be the offset of row 5"
        );
        assert_eq!(
            end_byte, expected_end,
            "end_byte must be just past the trailing \\n of row 10"
        );
    }

    #[test]
    fn row_range_to_byte_range_single_row() {
        // "abc\ndef\nghi\n" — rows 0="abc\n", 1="def\n", 2="ghi\n"
        let source = "abc\ndef\nghi\n";
        let (s, e) = row_range_to_byte_range(
            source,
            RangeSpec {
                start_row: 1,
                end_row: 1,
            },
        );
        // Row 1 starts at byte 4, ends at byte 8 (past '\n' of "def\n").
        assert_eq!(s, 4);
        assert_eq!(e, 8);
    }

    #[test]
    fn row_range_to_byte_range_whole_file() {
        let source = "abc\ndef\n";
        let (s, e) = row_range_to_byte_range(
            source,
            RangeSpec {
                start_row: 0,
                end_row: 1,
            },
        );
        assert_eq!(s, 0);
        assert_eq!(e, source.len());
    }

    #[test]
    fn row_range_to_byte_range_no_trailing_newline() {
        let source = "abc\ndef";
        let (s, e) = row_range_to_byte_range(
            source,
            RangeSpec {
                start_row: 1,
                end_row: 1,
            },
        );
        // Row 1 starts at byte 4, ends at source.len() (no trailing newline).
        assert_eq!(s, 4);
        assert_eq!(e, source.len());
    }
}
