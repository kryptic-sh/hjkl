//! The keys of a `-s <SCRIPTIN>` file.

use ttyr::event::{
    KeyCode,
    KeyEvent,
    KeyModifiers,
};

/// Decode ONE character from a `-s <scriptin>` file into the ttyr
/// [`KeyEvent`] a live terminal would have produced for that keystroke.
/// Mirrors `vim -s` / `nvim -s`: the scriptin file is a raw byte stream of
/// what the user would have typed, not a structured script format.
///
/// - `\x1b` (Esc) → `KeyCode::Esc`
/// - `\r` / `\n` → `KeyCode::Enter`
/// - `\t` → `KeyCode::Tab`
/// - `\x08` (BS) / `\x7f` (DEL) → `KeyCode::Backspace`
/// - other C0 control chars `\x01..=\x1a` → `Ctrl-<letter>` (e.g. `\x17` is
///   Ctrl-w, matching the ASCII convention `ctrl+letter == letter - 0x60`)
/// - everything else → the plain `KeyCode::Char`, no modifiers
///
/// KNOWN LIMITATION: this decodes one **character** at a time, not one
/// terminal **key event**. A real terminal coalesces multi-byte escape
/// sequences (arrow keys as `ESC [ A`, function keys, etc.) into a single
/// composite `KeyEvent`; fed through this decoder byte-by-byte they instead
/// become a lone `Esc` followed by unrelated printable-char keys, which does
/// NOT reproduce the original keystroke. Scriptin files built from plain
/// typing — motions, inserts, `:` ex commands — essentially never contain
/// these sequences, so this is a non-issue in practice.
pub fn scriptin_char_to_key(c: char) -> KeyEvent {
    match c {
        '\x1b' => KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        '\r' | '\n' => KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
        '\t' => KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE),
        '\x08' | '\x7f' => KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE),
        // Other C0 control chars: \x01 = Ctrl-a … \x1a = Ctrl-z. The arms
        // above already intercept \x08 (BS), \x09 (Tab), \x0d (CR) before
        // this range is reached.
        c2 @ '\x01'..='\x1a' => {
            let letter = (b'a' + (c2 as u8 - 1)) as char;
            KeyEvent::new(KeyCode::Char(letter), KeyModifiers::CONTROL)
        }
        c2 => KeyEvent::new(KeyCode::Char(c2), KeyModifiers::NONE),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `scriptin_char_to_key` — pure per-character decoder used by `-s`
    /// replay. Covers every special-cased control character plus the
    /// plain-printable-char fallback.
    #[test]
    fn scriptin_char_to_key_decodes_special_and_plain_chars() {
        assert_eq!(
            scriptin_char_to_key('a'),
            KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE)
        );
        assert_eq!(
            scriptin_char_to_key('\x1b'),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)
        );
        assert_eq!(
            scriptin_char_to_key('\r'),
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)
        );
        assert_eq!(
            scriptin_char_to_key('\n'),
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)
        );
        assert_eq!(
            scriptin_char_to_key('\t'),
            KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)
        );
        assert_eq!(
            scriptin_char_to_key('\x08'),
            KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE)
        );
        assert_eq!(
            scriptin_char_to_key('\x7f'),
            KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE)
        );
        assert_eq!(
            scriptin_char_to_key('\x17'),
            KeyEvent::new(KeyCode::Char('w'), KeyModifiers::CONTROL)
        );
    }
}
