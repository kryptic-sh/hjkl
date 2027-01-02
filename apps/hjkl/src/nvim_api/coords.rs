//! Resolving the lines, rows and columns a client sends, and splicing rows there.

/// Resolve nvim-style [start, end) line indices. Unlike text rows, line
/// endpoints may equal `line_count`; negative indices use `line_count + index + 1`.
pub(super) fn resolve_line_range(
    line_count: usize,
    start: i64,
    end: i64,
    strict: bool,
) -> std::result::Result<(usize, usize), String> {
    let n = i64::try_from(line_count).unwrap_or(i64::MAX);
    let resolve = |index: i64| {
        if index < 0 {
            n.saturating_add(index).saturating_add(1)
        } else {
            index
        }
    };
    let s_resolved = resolve(start);
    let e_resolved = resolve(end);
    let s_oob = s_resolved < 0 || s_resolved > n;
    let e_oob = e_resolved < 0 || e_resolved > n;
    if strict && (s_oob || e_oob) {
        return Err("Index out of bounds".to_string());
    }

    let s = s_resolved.clamp(0, n) as usize;
    let e = e_resolved.clamp(0, n) as usize;
    if s > e {
        return Err(format!(
            "line range out of order: start={start} end={end} (resolved {s}..{e})"
        ));
    }
    Ok((s, e))
}

/// Resolve a text row. Text rows select concrete lines, so their valid range is
/// `[0, line_count - 1]` and their negative form is `line_count + row`.
pub(super) fn resolve_text_row(line_count: usize, row: i64) -> Option<usize> {
    let n = i64::try_from(line_count).unwrap_or(i64::MAX);
    let resolved = if row < 0 { n.saturating_add(row) } else { row };
    (0..n).contains(&resolved).then_some(resolved as usize)
}

/// Resolve a text byte column. Negative columns count from the line end, where
/// `-1` is EOL. Getters clamp; setters reject the `None` result.
pub(super) fn resolve_text_col(line_len: usize, col: i64, clamp: bool) -> Option<usize> {
    let len = i64::try_from(line_len).unwrap_or(i64::MAX);
    let resolved = if col < 0 {
        len.saturating_add(col).saturating_add(1)
    } else {
        col
    };
    if clamp {
        Some(resolved.clamp(0, len) as usize)
    } else {
        (0..=len).contains(&resolved).then_some(resolved as usize)
    }
}

/// Convert an nvim byte-col into a char-col for `line`.
///
/// Clamps to the line's byte length, then snaps DOWN to the nearest UTF-8
/// char boundary — a client-supplied col landing mid-character must not
/// panic the slice below (RPC input is untrusted).
pub(super) fn byte_col_to_char_col(line: &str, col: i64) -> usize {
    let mut byte_offset = (col as usize).min(line.len());
    while byte_offset > 0 && !line.is_char_boundary(byte_offset) {
        byte_offset -= 1;
    }
    line[..byte_offset].chars().count()
}

/// Splice rows `[s, e)` out of `rope` and replace them with `new_lines`,
/// preserving the exact bytes of every row outside the range (CRLF-safe).
///
/// The span is computed from ropey's native `line_to_byte(s)` /
/// `line_to_byte(e)` offsets — never from `rope_line_str` lengths — so a CRLF
/// row's trailing `\r` is not round-tripped through `rope_line_str` +
/// `join("\n")` and reparsed as a line break. New lines are joined with `\n`
/// (LF): hjkl tracks no fileformat, so LF separators for the inserted rows are
/// the accepted behaviour while the `\r\n` of untouched rows survives
/// byte-for-byte.
pub(super) fn splice_rows(rope: &ropey::Rope, s: usize, e: usize, new_lines: &[String]) -> String {
    let line_count = rope.len_lines();
    let joined = new_lines.join("\n");
    // The byte span `[line_to_byte(s), line_to_byte(e))` covers rows `s..e`
    // *and* their separators, so the junction separators must be re-added
    // explicitly (or not, for a pure delete).
    let start_byte = rope.line_to_byte(s);
    let end_byte = rope.line_to_byte(e);
    // `s == line_count` means the prefix is the whole buffer (whose final row
    // has no trailing separator), so inserting there needs a leading `\n`.
    // `e < line_count` means rows remain after the range, so the last new row
    // needs a trailing `\n` to separate it from row `e`.
    let need_leading = !joined.is_empty() && s == line_count;
    let need_trailing = !joined.is_empty() && e < line_count;
    let with = format!(
        "{}{}{}",
        if need_leading { "\n" } else { "" },
        joined,
        if need_trailing { "\n" } else { "" },
    );
    let full = rope.to_string();
    format!("{}{}{}", &full[..start_byte], with, &full[end_byte..])
}
