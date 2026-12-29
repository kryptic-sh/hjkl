//! Per-row highlight span bucketing and row-start indexing.

use std::ops::Range;
use std::sync::Arc;

use hjkl_bonsai::CommentMarkerPass;
use hjkl_bonsai::HEX_BG_KEY;
use hjkl_bonsai::HEX_COLOR_CAPTURE;
use hjkl_bonsai::HEX_FG_KEY;
use hjkl_bonsai::HexColorPass;
use hjkl_bonsai::Highlighter;
use hjkl_bonsai::MetaValue;
use hjkl_bonsai::RAINBOW_BRACKET_CAPTURE;
use hjkl_bonsai::RAINBOW_DEPTH_KEY;
use hjkl_bonsai::Theme;
use hjkl_bonsai::rainbow_spans_rope;
use hjkl_lang::LanguageDirectory;
use hjkl_theme::Color;
use hjkl_theme::StyleSpec;

// ---------------------------------------------------------------------------
// Rainbow palette
// ---------------------------------------------------------------------------

/// 7-colour rainbow palette for bracket depth coloring (dark-bg readable).
/// Depth 0 → index 0, depth N → RAINBOW_PALETTE[N % RAINBOW_PALETTE.len()].
const RAINBOW_PALETTE: [Color; 7] = [
    Color::rgb(255, 100, 100), // red
    Color::rgb(255, 175, 80),  // orange
    Color::rgb(255, 230, 80),  // yellow
    Color::rgb(100, 220, 100), // green
    Color::rgb(80, 210, 220),  // cyan
    Color::rgb(100, 140, 255), // blue
    Color::rgb(190, 120, 255), // violet
];

/// Byte offset of the start of each of the rope's `row_count` rows.
///
/// Scans newlines chunk-by-chunk so the document is never materialised as
/// one contiguous byte slice; the memchr scan is measurably faster than a
/// per-byte loop. But the rows are the rope's lines, and ropey also breaks
/// on lone `\r`, VT, FF, NEL, LS and PS. When the `\n` scan disagrees with
/// `row_count`, one of those is present, and the row starts come from
/// ropey's own line iterator instead — so the span table built from them
/// always has a row per buffer row.
pub fn row_starts(rope: &ropey::Rope, row_count: usize) -> Vec<usize> {
    let mut rs: Vec<usize> = Vec::with_capacity(row_count + 1);
    rs.push(0);
    let mut chunk_pos = 0usize;
    for chunk in rope.chunks() {
        for nl in memchr::memchr_iter(b'\n', chunk.as_bytes()) {
            rs.push(chunk_pos + nl + 1);
        }
        chunk_pos += chunk.len();
    }
    if rs.len() == row_count {
        return rs;
    }
    let len = rope.len_bytes();
    if rs.len() + 1 == row_count && len > 0 && rope.byte(len - 1) == b'\r' {
        // Every CRLF file: load strips only the final `\n`, so its last line
        // ending is a lone `\r`, and the one row the scan missed is the empty
        // row after it. Kept off the slower line iterator because this runs
        // on every edit of such a file.
        rs.push(len);
        return rs;
    }
    rs.clear();
    let mut start = 0usize;
    for line in rope.lines() {
        rs.push(start);
        start += line.len_bytes();
    }
    rs
}

// ---------------------------------------------------------------------------
// Helper: walk a row range against the retained tree
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
pub fn walk_rows(
    highlighter: &mut Highlighter,
    rope: &ropey::Rope,
    row_starts: &[usize],
    row_count: usize,
    seg_start: usize,
    seg_end: usize,
    theme: &dyn Theme,
    directory: &Arc<LanguageDirectory>,
    colorizer: bool,
    rainbow_brackets: bool,
) -> Vec<Vec<(usize, usize, StyleSpec)>> {
    let rope_len = rope.len_bytes();
    let byte_start = row_starts.get(seg_start).copied().unwrap_or(rope_len);
    let byte_end = row_starts
        .get(seg_end)
        .copied()
        .unwrap_or(rope_len)
        .min(rope_len)
        .max(byte_start);

    let mut flat_spans =
        highlighter.highlight_range_with_injections_rope(rope, byte_start..byte_end, |name| {
            directory.by_name(name)
        });

    let marker_pass = CommentMarkerPass::new();
    marker_pass.apply_rope(&mut flat_spans, rope);
    if colorizer {
        let hex_color_pass = HexColorPass::new();
        hex_color_pass.apply_range_rope(&mut flat_spans, rope, byte_start..byte_end);
    }
    if rainbow_brackets
        && let (Some(tree), Some(grammar)) = (highlighter.tree(), highlighter.grammar())
    {
        let rb_spans = rainbow_spans_rope(tree, grammar, rope, byte_start..byte_end);
        flat_spans.extend(rb_spans);
    }

    // Bucket spans into ONLY the viewport row range. The prior version
    // called `build_by_row(..., row_count, ...)` and sliced the result,
    // which allocated `row_count` empty inner Vecs (8.58 M on a huge
    // file) just to throw away all but ~50 of them — that single line
    // was ~24 % of per-keystroke CPU during a paste burst.
    let _ = row_count; // kept in signature for the public build_by_row tests
    build_by_row_range(&flat_spans, rope_len, row_starts, seg_start..seg_end, theme)
}

/// Viewport-bounded variant of [`build_by_row`]. Allocates exactly
/// `row_range.len()` inner Vecs instead of one per document row. Spans
/// whose byte range falls entirely outside `row_range` are skipped; spans
/// that overlap have their per-row slices recorded with positions local
/// to the viewport (so row `row_range.start` lands at index 0).
fn build_by_row_range(
    flat_spans: &[hjkl_bonsai::HighlightSpan],
    source_len: usize,
    row_starts: &[usize],
    row_range: Range<usize>,
    theme: &dyn Theme,
) -> Vec<Vec<(usize, usize, StyleSpec)>> {
    let seg_start = row_range.start;
    let seg_end = row_range.end.min(row_starts.len());
    if seg_end <= seg_start {
        return Vec::new();
    }
    let mut by_row: Vec<Vec<(usize, usize, StyleSpec)>> = vec![Vec::new(); seg_end - seg_start];

    for span in flat_spans {
        let hex_style: Option<StyleSpec> = if span.capture() == HEX_COLOR_CAPTURE {
            let bg = match span.metadata().and_then(|m| m.get(HEX_BG_KEY)) {
                Some(MetaValue::Str(s)) => hjkl_theme::Color::from_hex_str(s).ok(),
                _ => None,
            };
            let fg = match span.metadata().and_then(|m| m.get(HEX_FG_KEY)) {
                Some(MetaValue::Str(s)) => hjkl_theme::Color::from_hex_str(s).ok(),
                _ => None,
            };
            bg.map(|bg| StyleSpec {
                fg,
                bg: Some(bg),
                modifiers: hjkl_theme::Modifiers::default(),
            })
        } else if span.capture() == RAINBOW_BRACKET_CAPTURE {
            let depth = match span.metadata().and_then(|m| m.get(RAINBOW_DEPTH_KEY)) {
                Some(MetaValue::Int(d)) => *d as usize,
                _ => 0,
            };
            let fg = RAINBOW_PALETTE[depth % RAINBOW_PALETTE.len()];
            Some(StyleSpec {
                fg: Some(fg),
                bg: None,
                modifiers: hjkl_theme::Modifiers::default(),
            })
        } else {
            None
        };

        let style: StyleSpec = if let Some(s) = hex_style {
            s
        } else {
            match theme.style(span.capture()) {
                Some(s) => *s,
                None => continue,
            }
        };

        let span_start = span.byte_range.start;
        let span_end = span.byte_range.end;

        let start_row = row_starts
            .partition_point(|&rs| rs <= span_start)
            .saturating_sub(1);

        let mut row = start_row.max(seg_start);
        while row < seg_end {
            let row_byte_start = row_starts[row];
            let row_byte_end = row_starts
                .get(row + 1)
                .map_or(source_len, |&s| s.saturating_sub(1));

            if row_byte_start >= span_end {
                break;
            }

            let local_start = span_start.saturating_sub(row_byte_start);
            let local_end = row_local_end(span_start, span_end, row_byte_start, row_byte_end);

            if local_end > local_start {
                by_row[row - seg_start].push((local_start, local_end, style));
            }

            row += 1;
        }
    }

    by_row
}

/// Row-local end offset for a span clipped to one row.
///
/// A MULTI-ROW span that covers this row's end — markdown's fenced code
/// block, a multi-line string — records one byte PAST the row's content (the
/// newline slot) instead of stopping at the last character. That is how the
/// renderer tells a block from a span that merely happens to reach
/// end-of-line, and it paints the block's bg across the whole row. An empty
/// row inside such a span gets `0..1`; without it the row produces no span
/// at all and shows as an untinted gap mid-block.
///
/// A span confined to ONE row keeps its exact end even when it reaches
/// end-of-line, so a hex-colour swatch or TODO marker never bleeds its bg
/// across the row.
fn row_local_end(
    span_start: usize,
    span_end: usize,
    row_byte_start: usize,
    row_byte_end: usize,
) -> usize {
    let multi_row = span_start < row_byte_start || span_end > row_byte_end;
    if multi_row && span_end >= row_byte_end {
        row_byte_end - row_byte_start + 1
    } else {
        span_end.min(row_byte_end) - row_byte_start
    }
}

// ---------------------------------------------------------------------------
// Helper: build per-row span table (renderer-agnostic StyleSpec output)
// ---------------------------------------------------------------------------

/// Resolve flat highlight spans into a per-row span table sized to `row_count`.
pub fn build_by_row(
    flat_spans: &[hjkl_bonsai::HighlightSpan],
    bytes: &[u8],
    row_starts: &[usize],
    row_count: usize,
    theme: &dyn Theme,
) -> Vec<Vec<(usize, usize, StyleSpec)>> {
    let mut by_row: Vec<Vec<(usize, usize, StyleSpec)>> = vec![Vec::new(); row_count];

    for span in flat_spans {
        let hex_style: Option<StyleSpec> = if span.capture() == HEX_COLOR_CAPTURE {
            let bg = match span.metadata().and_then(|m| m.get(HEX_BG_KEY)) {
                Some(MetaValue::Str(s)) => hjkl_theme::Color::from_hex_str(s).ok(),
                _ => None,
            };
            let fg = match span.metadata().and_then(|m| m.get(HEX_FG_KEY)) {
                Some(MetaValue::Str(s)) => hjkl_theme::Color::from_hex_str(s).ok(),
                _ => None,
            };
            bg.map(|bg| StyleSpec {
                fg,
                bg: Some(bg),
                modifiers: hjkl_theme::Modifiers::default(),
            })
        } else if span.capture() == RAINBOW_BRACKET_CAPTURE {
            let depth = match span.metadata().and_then(|m| m.get(RAINBOW_DEPTH_KEY)) {
                Some(MetaValue::Int(d)) => *d as usize,
                _ => 0,
            };
            let fg = RAINBOW_PALETTE[depth % RAINBOW_PALETTE.len()];
            Some(StyleSpec {
                fg: Some(fg),
                bg: None,
                modifiers: hjkl_theme::Modifiers::default(),
            })
        } else {
            None
        };

        let style: StyleSpec = if let Some(s) = hex_style {
            s
        } else {
            match theme.style(span.capture()) {
                Some(s) => *s,
                None => continue,
            }
        };
        let style = &style;

        let span_start = span.byte_range.start;
        let span_end = span.byte_range.end;

        let start_row = row_starts
            .partition_point(|&rs| rs <= span_start)
            .saturating_sub(1);

        let mut row = start_row;
        while row < row_count {
            // `row_count` is caller-supplied and may exceed `row_starts.len()`;
            // stop rather than index out of bounds.
            let Some(&row_byte_start) = row_starts.get(row) else {
                break;
            };
            let row_byte_end = row_starts
                .get(row + 1)
                .map_or(bytes.len(), |&s| s.saturating_sub(1));

            if row_byte_start >= span_end {
                break;
            }

            let local_start = span_start.saturating_sub(row_byte_start);
            let local_end = row_local_end(span_start, span_end, row_byte_start, row_byte_end);

            if local_end > local_start {
                by_row[row].push((local_start, local_end, *style));
            }

            row += 1;
        }
    }

    by_row
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use hjkl_bonsai::DotFallbackTheme;

    use super::*;

    // --- row_starts ---

    #[test]
    fn row_starts_match_the_ropes_own_line_starts() {
        for src in [
            "",
            "a",
            "a\nb\n",
            "a\r\nb\r\n",
            // A CRLF file as loaded: the final `\n` stripped, its `\r` kept.
            "a\r\nb\r",
            "\r",
            "a\rb\u{b}c\u{c}d\u{85}e\u{2028}f\u{2029}g\r\nh\n",
            "only\u{2028}",
        ] {
            let rope = ropey::Rope::from_str(src);
            let rows = rope.len_lines();
            let want: Vec<usize> = (0..rows).map(|r| rope.line_to_byte(r)).collect();
            assert_eq!(row_starts(&rope, rows), want, "{src:?}");
        }
    }

    // --- build_by_row ---

    #[test]
    fn build_by_row_empty_spans_gives_empty_rows() {
        let by_row = build_by_row(
            &[],
            b"hello\nworld\n",
            &[0, 6, 12],
            2,
            &DotFallbackTheme::dark(),
        );
        assert_eq!(by_row.len(), 2);
        assert!(by_row[0].is_empty());
        assert!(by_row[1].is_empty());
    }

    #[test]
    fn build_by_row_marks_every_full_row_of_a_multi_row_span() {
        // A multi-row span (markdown's fenced code block, a multi-line
        // string) records one byte PAST the content of every row it covers
        // to the end — including the row it ENDS on, so a code block renders
        // as a rectangle rather than a ragged shape with a short last line.
        //
        //   row 0 "aaa"  bytes 0..3   covered to eol      → 0..4
        //   row 1 ""     byte  4      blank, covered      → 0..1
        //   row 2 "bb"   bytes 5..7   ends AT this eol    → 0..3
        //   row 3 "cc"   bytes 8..10  past the span       → none
        let bytes = b"aaa\n\nbb\ncc\n";
        let span = hjkl_bonsai::HighlightSpan {
            byte_range: 0..7,
            capture: Arc::from("string"),
            metadata: None,
        };
        let by_row = build_by_row(
            &[span],
            bytes,
            &[0, 4, 5, 8, 11],
            4,
            &DotFallbackTheme::dark(),
        );
        assert_eq!(by_row[0].len(), 1);
        assert_eq!((by_row[0][0].0, by_row[0][0].1), (0, 4));
        assert_eq!(
            by_row[1].len(),
            1,
            "a blank row inside the span must still get one, or it renders as an untinted gap"
        );
        assert_eq!((by_row[1][0].0, by_row[1][0].1), (0, 1));
        assert_eq!(by_row[2].len(), 1);
        assert_eq!(
            (by_row[2][0].0, by_row[2][0].1),
            (0, 3),
            "the last row of the span reaches its eol, so it is marked too"
        );
        assert!(by_row[3].is_empty());
    }

    #[test]
    fn build_by_row_multi_row_span_ending_mid_row_stops_there() {
        // A multi-row span that ends BEFORE the last row's eol marks only the
        // rows it covers to the end — the final partial row keeps its exact
        // offset, so no bg spills past the text it actually covers.
        //
        //   row 0 "aaa" bytes 0..3  covered to eol → 0..4
        //   row 1 "bbb" bytes 4..7  ends at byte 6 → 0..2
        let bytes = b"aaa\nbbb\n";
        let span = hjkl_bonsai::HighlightSpan {
            byte_range: 0..6,
            capture: Arc::from("string"),
            metadata: None,
        };
        let by_row = build_by_row(&[span], bytes, &[0, 4, 8], 2, &DotFallbackTheme::dark());
        assert_eq!((by_row[0][0].0, by_row[0][0].1), (0, 4));
        assert_eq!((by_row[1][0].0, by_row[1][0].1), (0, 2));
    }

    #[test]
    fn build_by_row_single_row_span_ends_at_its_content() {
        // The counterpart: a span confined to one row is never marked, even
        // when it reaches end-of-line — a hex-colour swatch or TODO marker
        // must not bleed its bg across the rest of the row.
        let bytes = b"aaa\nbbb\n";
        let span = hjkl_bonsai::HighlightSpan {
            byte_range: 0..3,
            capture: Arc::from("string"),
            metadata: None,
        };
        let by_row = build_by_row(&[span], bytes, &[0, 4, 8], 2, &DotFallbackTheme::dark());
        assert_eq!(by_row[0].len(), 1);
        assert_eq!((by_row[0][0].0, by_row[0][0].1), (0, 3));
        assert!(by_row[1].is_empty());
    }

    #[test]
    fn build_by_row_hex_color_uses_metadata_colors() {
        let bytes = b"--accent: #bb9af7;";
        let mut metadata = std::collections::HashMap::new();
        metadata.insert(
            HEX_BG_KEY.to_string(),
            MetaValue::Str("#bb9af7".to_string()),
        );
        metadata.insert(
            HEX_FG_KEY.to_string(),
            MetaValue::Str("#ffffff".to_string()),
        );
        let span = hjkl_bonsai::HighlightSpan {
            byte_range: 10..17,
            capture: Arc::from(HEX_COLOR_CAPTURE),
            metadata: Some(Box::new(metadata)),
        };
        let by_row = build_by_row(&[span], bytes, &[0], 1, &DotFallbackTheme::dark());
        assert_eq!(by_row.len(), 1);
        assert_eq!(by_row[0].len(), 1);
        let (_, _, style) = by_row[0][0];
        let bg = style.bg.expect("hex color must set background");
        assert_eq!((bg.r, bg.g, bg.b), (0xbb, 0x9a, 0xf7));
        let fg = style.fg.expect("hex color must set foreground");
        assert_eq!((fg.r, fg.g, fg.b), (0xff, 0xff, 0xff));
    }

    #[test]
    fn build_by_row_row_count_beyond_row_starts_no_panic() {
        // `row_count` is caller-supplied; when it exceeds `row_starts.len()`
        // the walk must stop instead of indexing out of bounds.
        let bytes = b"foo";
        let mut metadata = std::collections::HashMap::new();
        metadata.insert(
            HEX_BG_KEY.to_string(),
            MetaValue::Str("#112233".to_string()),
        );
        let span = hjkl_bonsai::HighlightSpan {
            byte_range: 0..3,
            capture: Arc::from(HEX_COLOR_CAPTURE),
            metadata: Some(Box::new(metadata)),
        };
        let by_row = build_by_row(&[span], bytes, &[0], 3, &DotFallbackTheme::dark());
        assert_eq!(by_row.len(), 3);
        assert_eq!(by_row[0].len(), 1);
        assert!(by_row[1].is_empty());
        assert!(by_row[2].is_empty());
    }

    #[test]
    fn build_by_row_hex_color_without_metadata_skips() {
        let span = hjkl_bonsai::HighlightSpan {
            byte_range: 0..3,
            capture: Arc::from(HEX_COLOR_CAPTURE),
            metadata: None,
        };
        let by_row = build_by_row(&[span], b"foo", &[0], 1, &DotFallbackTheme::dark());
        assert_eq!(by_row.len(), 1);
        assert!(by_row[0].is_empty());
    }
}
