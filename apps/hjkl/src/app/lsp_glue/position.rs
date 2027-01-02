//! Columns in the server's position encoding.

use crate::app::App;

// ── Position-encoding conversion (audit R2, UTF-16 fix) ────────────────────
//
// hjkl's internal `Position`/`Pos` columns (cursor, diagnostics, goto
// targets, workspace-edit ranges — everything EXCEPT the incremental
// `didChange` path's `ContentEdit`/`TextChange`, which are byte-indexed and
// already gated on negotiated UTF-8, see `build_text_changes`) are **char
// indices**: the Nth Unicode scalar value on the line, not the Nth byte and
// not the Nth UTF-16 code unit. See `hjkl_buffer::Position`'s doc comment and
// `hjkl_engine::buffer_impl::pos_to_position`.
//
// The LSP wire format never speaks char indices: `character` is either a
// UTF-8 byte offset (encoding `"utf-8"`) or a UTF-16 code-unit offset
// (encoding `"utf-16"`, the spec default). For any line containing a
// character whose UTF-8/UTF-16 encoded length differs from 1 — i.e. anything
// outside ASCII — a raw cast between hjkl's char index and the wire
// `character` field is wrong. These two helpers are the only place that
// conversion happens; every LSP-JSON crossing that carries a `character`
// field must go through one of them with the server's negotiated
// [`hjkl_lsp::PositionEncoding`].

/// Convert an internal char-index column on `line` to the wire unit
/// (`character` field) expected by `encoding`.
///
/// `col_chars` past the line's char count is harmless: `Chars::take` simply
/// stops early, so the full line's wire length is returned (defensive
/// clamping — callers should never construct such a column, but a stale
/// cursor snapshot racing a concurrent edit is cheap insurance).
pub(super) fn col_to_wire(
    line: &str,
    col_chars: usize,
    encoding: hjkl_lsp::PositionEncoding,
) -> u32 {
    line.chars()
        .take(col_chars)
        .map(|c| match encoding {
            hjkl_lsp::PositionEncoding::Utf8 => c.len_utf8(),
            hjkl_lsp::PositionEncoding::Utf16 => c.len_utf16(),
        })
        .sum::<usize>() as u32
}

/// [`col_to_wire`] for row `row` of `rope`. A row past the last line has no
/// text to measure, so its column is sent as it is: a diagnostic on such a row
/// holds the server's own column (see `handle_publish_diagnostics`).
pub(super) fn row_col_to_wire(
    rope: &ropey::Rope,
    row: usize,
    col: usize,
    encoding: hjkl_lsp::PositionEncoding,
) -> u32 {
    if row < rope.len_lines() {
        col_to_wire(&hjkl_buffer::rope_line_str(rope, row), col, encoding)
    } else {
        col as u32
    }
}

/// Convert a wire `character` column on `line` (in `encoding`'s units) back
/// to hjkl's internal char index.
///
/// Sums each char's encoded width until the running total reaches
/// `wire_col`, returning that char's index. A `wire_col` that lands in the
/// middle of a multi-unit char (shouldn't happen for a spec-compliant
/// server, but nothing stops a buggy one) resolves to the START of that
/// char, matching how `floor_char_boundary` handles the same situation on
/// the byte side. A `wire_col` at or past the line's total encoded length
/// (server overshoot) clamps to the line's char count — one past the last
/// char, same "insert mode lives there" convention `Position` uses.
pub(super) fn wire_to_col(
    line: &str,
    wire_col: u32,
    encoding: hjkl_lsp::PositionEncoding,
) -> usize {
    let target = wire_col as usize;
    let mut consumed = 0usize;
    for (idx, c) in line.chars().enumerate() {
        if consumed == target {
            return idx;
        }
        let width = match encoding {
            hjkl_lsp::PositionEncoding::Utf8 => c.len_utf8(),
            hjkl_lsp::PositionEncoding::Utf16 => c.len_utf16(),
        };
        // `target` lands strictly inside this char (e.g. between the two
        // UTF-16 units of a surrogate pair) — floor to this char's start,
        // matching `floor_char_boundary`'s floor convention on the byte
        // side rather than overshooting into the next char.
        if consumed + width > target {
            return idx;
        }
        consumed += width;
    }
    line.chars().count()
}

/// Build an `hjkl_engine::Pos` from a wire-unit LSP `Position`, converting
/// `character` to hjkl's internal char index via [`wire_to_col`] using
/// `rope`'s CURRENT line text for `line`. Used at the workspace-edit /
/// formatting-edit application boundary — the single most dangerous crossing
/// in this fix, since an unconverted UTF-16 column fed straight into
/// [`hjkl_engine::BufferEdit::replace_range`] silently slices the wrong
/// bytes out of the buffer (audit R2's motivating corruption case).
///
/// Falls back to the raw wire value when `line` is out of range for `rope`:
/// `BufferEdit::replace_range` already rejects an out-of-bounds `Pos` as a
/// no-op (see `hjkl_buffer::Position`'s doc comment), so an unconvertible
/// column on an already-invalid row is harmless — and reading a
/// nonexistent line here would panic instead (`ropey::Rope::line` panics
/// out of range), which the pre-fix code never risked since it never
/// touched the rope to interpret a column.
pub(super) fn wire_position_to_pos(
    rope: &ropey::Rope,
    line: u32,
    character: u32,
    encoding: hjkl_lsp::PositionEncoding,
) -> hjkl_engine::Pos {
    let col = if (line as usize) < rope.len_lines() {
        let text = hjkl_buffer::rope_line_str(rope, line as usize);
        wire_to_col(&text, character, encoding) as u32
    } else {
        character
    };
    hjkl_engine::Pos { line, col }
}

impl App {
    /// The [`hjkl_lsp::PositionEncoding`] negotiated with the server attached
    /// to `slot_idx`'s language. Defaults to UTF-16 (the LSP spec's default)
    /// when no server is attached/initialized for this slot yet — the
    /// conservative choice, since UTF-16 conversion is correct (if
    /// unnecessary CPU) for a server that turns out to speak UTF-8, whereas
    /// treating an unknown server as UTF-8 could silently corrupt text on a
    /// server that actually wants UTF-16.
    pub(crate) fn position_encoding_for_slot(&self, slot_idx: usize) -> hjkl_lsp::PositionEncoding {
        self.lsp_server_info_for_slot(slot_idx)
            .map(|info| hjkl_lsp::PositionEncoding::from_capabilities(&info.capabilities))
            .unwrap_or_default()
    }

    /// [`Self::position_encoding_for_slot`] for the focused slot.
    pub(crate) fn active_position_encoding(&self) -> hjkl_lsp::PositionEncoding {
        self.position_encoding_for_slot(self.focused_slot_idx())
    }
}

#[cfg(test)]
mod position_encoding_tests {
    use super::{
        col_to_wire,
        row_col_to_wire,
        wire_to_col,
    };
    use hjkl_lsp::PositionEncoding;

    // ── col_to_wire (internal char index -> wire units) ────────────────────

    #[test]
    fn ascii_identity_both_encodings() {
        let line = "let x = 1;";
        for col in [0, 1, 5, line.len()] {
            assert_eq!(col_to_wire(line, col, PositionEncoding::Utf8), col as u32);
            assert_eq!(col_to_wire(line, col, PositionEncoding::Utf16), col as u32);
        }
    }

    #[test]
    fn two_byte_char_diverges_only_under_utf8() {
        // "héllo" — 'é' is 2 UTF-8 bytes, 1 UTF-16 code unit, 1 char.
        let line = "héllo";
        // char index 1 == just past 'h', before 'é'.
        assert_eq!(col_to_wire(line, 1, PositionEncoding::Utf8), 1);
        assert_eq!(col_to_wire(line, 1, PositionEncoding::Utf16), 1);
        // char index 2 == just past 'é'. UTF-8: h(1)+é(2)=3. UTF-16: 1+1=2.
        assert_eq!(col_to_wire(line, 2, PositionEncoding::Utf8), 3);
        assert_eq!(col_to_wire(line, 2, PositionEncoding::Utf16), 2);
        // char index 5 == end of line ("héllo" has 5 chars).
        assert_eq!(col_to_wire(line, 5, PositionEncoding::Utf8), 6);
        assert_eq!(col_to_wire(line, 5, PositionEncoding::Utf16), 5);
    }

    #[test]
    fn astral_emoji_diverges_under_both_encodings() {
        // "a🎉b" — U+1F389 is 4 UTF-8 bytes, 2 UTF-16 code units (surrogate
        // pair), 1 char.
        let line = "a🎉b";
        // char index 2 == just past the emoji, before 'b'.
        assert_eq!(col_to_wire(line, 2, PositionEncoding::Utf8), 5); // a(1)+emoji(4)
        assert_eq!(col_to_wire(line, 2, PositionEncoding::Utf16), 3); // a(1)+emoji(2)
        // char index 3 == end of line.
        assert_eq!(col_to_wire(line, 3, PositionEncoding::Utf8), 6);
        assert_eq!(col_to_wire(line, 3, PositionEncoding::Utf16), 4);
    }

    #[test]
    fn mixed_line_utf8_and_utf16() {
        // "héllo🎉x" — é (2 bytes/1 unit) then emoji (4 bytes/2 units).
        let line = "héllo🎉x";
        // char index 6 == just past the emoji ('h','é','l','l','o','🎉').
        let byte_len_before_emoji_char = "héllo".len(); // 6
        assert_eq!(
            col_to_wire(line, 6, PositionEncoding::Utf8) as usize,
            byte_len_before_emoji_char + 4
        );
        assert_eq!(col_to_wire(line, 6, PositionEncoding::Utf16), 5 + 2); // "héllo" is 5 units + emoji 2
    }

    #[test]
    fn col_to_wire_overshoot_clamps_to_full_line() {
        let line = "hé";
        assert_eq!(
            col_to_wire(line, 9999, PositionEncoding::Utf8),
            line.len() as u32
        );
        assert_eq!(
            col_to_wire(line, 9999, PositionEncoding::Utf16),
            line.chars().map(|c| c.len_utf16()).sum::<usize>() as u32
        );
    }

    // ── row_col_to_wire ─────────────────────────────────────────────────────

    #[test]
    fn a_row_equal_to_the_line_count_keeps_its_column() {
        let rope = ropey::Rope::from_str("ab\ncd");
        assert_eq!(
            row_col_to_wire(&rope, rope.len_lines(), 7, PositionEncoding::Utf16),
            7
        );
    }

    #[test]
    fn a_row_beyond_the_line_count_keeps_its_column() {
        let rope = ropey::Rope::from_str("ab\ncd");
        assert_eq!(row_col_to_wire(&rope, 10, 7, PositionEncoding::Utf16), 7);
    }

    #[test]
    fn a_row_in_the_buffer_converts_its_column() {
        let rope = ropey::Rope::from_str("ab\nhéllo");
        assert_eq!(row_col_to_wire(&rope, 1, 2, PositionEncoding::Utf8), 3);
        assert_eq!(row_col_to_wire(&rope, 1, 2, PositionEncoding::Utf16), 2);
    }

    // ── wire_to_col (wire units -> internal char index) ─────────────────────

    #[test]
    fn wire_to_col_ascii_identity() {
        let line = "let x = 1;";
        for wire in [0u32, 1, 5, line.len() as u32] {
            assert_eq!(
                wire_to_col(line, wire, PositionEncoding::Utf8),
                wire as usize
            );
            assert_eq!(
                wire_to_col(line, wire, PositionEncoding::Utf16),
                wire as usize
            );
        }
    }

    #[test]
    fn wire_to_col_two_byte_char() {
        let line = "héllo";
        // UTF-8 wire col 3 (past h(1)+é(2)) -> char index 2.
        assert_eq!(wire_to_col(line, 3, PositionEncoding::Utf8), 2);
        // UTF-16 wire col 2 (past h(1)+é(1)) -> char index 2.
        assert_eq!(wire_to_col(line, 2, PositionEncoding::Utf16), 2);
    }

    #[test]
    fn wire_to_col_astral_emoji() {
        let line = "a🎉b";
        // UTF-8 wire col 5 (a=1, emoji=4) -> char index 2 (just past emoji).
        assert_eq!(wire_to_col(line, 5, PositionEncoding::Utf8), 2);
        // UTF-16 wire col 3 (a=1, emoji=2) -> char index 2.
        assert_eq!(wire_to_col(line, 3, PositionEncoding::Utf16), 2);
    }

    #[test]
    fn wire_to_col_overshoot_clamps_to_line_end() {
        let line = "hé";
        assert_eq!(
            wire_to_col(line, 9999, PositionEncoding::Utf8),
            line.chars().count()
        );
        assert_eq!(
            wire_to_col(line, 9999, PositionEncoding::Utf16),
            line.chars().count()
        );
    }

    /// A wire column landing mid-char (e.g. a buggy server reporting the
    /// second UTF-16 unit of a surrogate pair) must resolve to the START of
    /// that char rather than panicking or skipping past it.
    #[test]
    fn wire_to_col_mid_char_snaps_to_char_start() {
        let line = "a🎉b";
        // UTF-16 wire col 2 lands between the emoji's two surrogate units
        // (a=1, first unit=2) — must resolve to the emoji's char index (1),
        // not skip to 'b' (index 2).
        assert_eq!(wire_to_col(line, 2, PositionEncoding::Utf16), 1);
    }

    // ── round-trip ───────────────────────────────────────────────────────────

    /// `wire_to_col(line, col_to_wire(line, c, enc), enc) == c` for every char
    /// boundary on a mixed line, both encodings.
    #[test]
    fn round_trip_every_char_boundary() {
        let line = "héllo🎉world_x";
        let n = line.chars().count();
        for enc in [PositionEncoding::Utf8, PositionEncoding::Utf16] {
            for c in 0..=n {
                let wire = col_to_wire(line, c, enc);
                assert_eq!(
                    wire_to_col(line, wire, enc),
                    c,
                    "round-trip failed at char {c} under {enc:?}"
                );
            }
        }
    }

    /// The motivating scenario from the fix: a diagnostic on line
    /// `s = "héllo"  # x` reported by a UTF-16 server at the wire column of
    /// `#` must convert to hjkl's char column of `#`, and converting back
    /// must reproduce the original wire column.
    #[test]
    fn round_trip_hash_comment_after_multibyte_string() {
        let line = r#"s = "héllo"  # x"#;
        let hash_char_idx = line.chars().position(|c| c == '#').unwrap();
        let wire_utf16 = col_to_wire(line, hash_char_idx, PositionEncoding::Utf16);
        // "héllo" contributes 1 UTF-16 unit for 'é' (same as char count), so
        // for this BMP-only example UTF-16 wire units equal the char index —
        // still exercises the full helper path end-to-end.
        assert_eq!(
            wire_to_col(line, wire_utf16, PositionEncoding::Utf16),
            hash_char_idx
        );
        assert_eq!(&line[..line.find('#').unwrap()], "s = \"héllo\"  ");

        // UTF-8 wire units DO diverge here (é is 2 bytes): converting with
        // UTF-8 must land on a different (larger) wire column than UTF-16,
        // proving the encoding parameter actually changes behavior.
        let wire_utf8 = col_to_wire(line, hash_char_idx, PositionEncoding::Utf8);
        assert!(wire_utf8 > wire_utf16);
        assert_eq!(
            wire_to_col(line, wire_utf8, PositionEncoding::Utf8),
            hash_char_idx
        );
    }
}
