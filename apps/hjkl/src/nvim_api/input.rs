//! Key notation and mode codes as nvim spells them.

use hjkl_buffer::View;
use hjkl_engine::VimMode;
use hjkl_vim::VimEditorExt;

use crate::host::TuiHost;

// ── nvim_get_mode helper ───────────────────────────────────────────────────────

pub(super) fn mode_code(editor: &hjkl_engine::Editor<View, TuiHost>) -> &'static str {
    match editor.vim_mode() {
        VimMode::Normal => "n",
        VimMode::Insert => "i",
        VimMode::Visual => "v",
        VimMode::VisualLine => "V",
        VimMode::VisualBlock => "\x16",
    }
}

// ── termcode translation ──────────────────────────────────────────────────────

/// Translate common vim key-notation tags to their control-byte equivalents.
///
/// Covered subset (case-insensitive tag names):
///   <CR> / <Enter> / <Return> → \r (0x0D)
///   <Esc>                     → \x1B
///   <Tab>                     → \t  (0x09)
///   <BS>                      → \x08
///   <Space>                   → ' ' (0x20)
///   <Nul>                     → \x00
///   <lt>                      → '<'
///   <Bar>                     → '|'
///   <Bslash>                  → '\'
///   <C-x> (any letter x)      → x & 0x1F  (ctrl byte)
///
/// Unrecognised `<...>` tags are left unchanged in the output.
/// This covers the common subset used by plugin configs; it does NOT implement
/// the full nvim termcode table (function keys, mouse, <M-x>, <A-x>, etc.).
pub(super) fn replace_termcodes(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let mut chars = src.chars();
    while let Some(ch) = chars.next() {
        if ch != '<' {
            out.push(ch);
            continue;
        }
        // Collect tag contents up to the matching '>'.
        let mut tag = String::new();
        let mut closed = false;
        for next in chars.by_ref() {
            if next == '>' {
                closed = true;
                break;
            }
            tag.push(next);
        }
        if !closed {
            // No closing '>' — emit literally and stop.
            out.push('<');
            out.push_str(&tag);
            break;
        }
        let lower = tag.to_ascii_lowercase();
        match lower.as_str() {
            "cr" | "enter" | "return" => out.push('\r'),
            "esc" => out.push('\x1B'),
            "tab" => out.push('\t'),
            "bs" => out.push('\x08'),
            "space" => out.push(' '),
            "nul" => out.push('\x00'),
            "lt" => out.push('<'),
            "bar" => out.push('|'),
            "bslash" => out.push('\\'),
            _ if lower.starts_with("c-") && lower.len() == 3 => {
                // <C-x> for a single ASCII letter → ctrl byte (x & 0x1F).
                let letter = lower.as_bytes()[2];
                if letter.is_ascii_alphabetic() || letter.is_ascii_digit() {
                    out.push((letter & 0x1F) as char);
                } else {
                    // Non-letter <C-x>: leave as-is.
                    out.push('<');
                    out.push_str(&tag);
                    out.push('>');
                }
            }
            _ => {
                // Unrecognised tag — leave as-is.
                out.push('<');
                out.push_str(&tag);
                out.push('>');
            }
        }
    }
    out
}
