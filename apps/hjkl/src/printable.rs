//! Text from files, names and arguments, made safe to print on the terminal.

use hjkl_buffer::sanitize_control;

/// `text` as a name on one line: every control character, line breaks and tabs
/// included, is shown as a symbol.
pub fn name(text: &str) -> String {
    text.chars()
        .map(|ch| match ch {
            '\t' => '\u{2409}',
            _ => sanitize_control(ch),
        })
        .collect()
}

/// `text` as a message: as [`name`], but line breaks and tabs stay.
pub fn message(text: &str) -> String {
    text.chars()
        .map(|ch| match ch {
            '\n' => ch,
            _ => sanitize_control(ch),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_holds_no_control_character() {
        assert_eq!(
            name("a\u{1b}b\u{7}c\nd\te\u{9b}f"),
            "a\u{241b}b\u{2407}c\u{240a}d\u{2409}e\u{fffd}f"
        );
        assert_eq!(name("plain 世.txt"), "plain 世.txt");
    }

    #[test]
    fn a_message_keeps_only_its_line_breaks_and_tabs() {
        assert_eq!(
            message("a\u{1b}b\n\tc\u{7}d\r"),
            "a\u{241b}b\n\tc\u{2407}d\u{240d}"
        );
    }
}
