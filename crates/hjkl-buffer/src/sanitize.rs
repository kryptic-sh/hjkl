//! Characters made safe to put on a terminal.

/// `ch`, or a printable, single-width glyph in place of a C0/C1 control
/// character or DEL, which a terminal would act on. A tab passes through: the
/// caller expands it, or uses [`sanitize_cell`].
///
/// C0 controls map to the Unicode "Control Pictures" block (U+2400..=U+241F),
/// DEL to U+2421 (␡). Both are width-1 — matching the `ch.width().unwrap_or(1)`
/// the width calculation already assigns to control chars — so no column or
/// cursor math shifts. C1 controls (0x80..=0x9F) have no picture glyph and fall
/// back to the replacement character.
pub fn sanitize_control(ch: char) -> char {
    match ch {
        '\t' => ch,
        '\0'..='\u{1f}' => char::from_u32(0x2400 + ch as u32).unwrap_or('\u{fffd}'),
        '\u{7f}' => '\u{2421}',
        '\u{80}'..='\u{9f}' => '\u{fffd}',
        _ => ch,
    }
}

/// `ch` as it may be written into a single terminal cell: as
/// [`sanitize_control`], with a tab shown as a space.
pub fn sanitize_cell(ch: char) -> char {
    match ch {
        '\t' => ' ',
        _ => sanitize_control(ch),
    }
}
