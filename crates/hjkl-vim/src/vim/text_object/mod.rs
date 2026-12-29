//! Vim FSM: text object.
//!
//! Split out of the monolithic `vim.rs` (#267 follow-up).

mod bracket;
mod ops;
mod paragraph;
mod quote;
mod sentence;
mod tag;

pub use bracket::*;
pub use ops::*;
pub use paragraph::*;
pub use quote::*;
pub use sentence::*;
pub use tag::*;

use super::word_object::word_text_object;
use hjkl_engine::Editor;
use hjkl_engine::buf_helpers::buf_line;
use hjkl_vim_types::{
    RangeKind,
    TextObject,
};

/// Cursor position as `(row, col)`.
pub type Pos = (usize, usize);

/// Map a text-object key to its [`TextObject`]: `w`/`W` words, `"`/`'`/`` ` ``
/// quotes, `(`/`)`/`b`, `[`/`]`, `{`/`}`/`B`, `<`/`>`, `p` paragraph,
/// `t` XML tag, `s` sentence. `None` for keys with no text object.
///
/// Single source for the mapping — three callers previously carried
/// byte-identical copies (visual extend, operator-pending, sneak), which
/// drifted in fallback style. Each caller keeps its own `None` handling.
pub fn text_object_from_char(ch: char) -> Option<TextObject> {
    Some(match ch {
        'w' => TextObject::Word { big: false },
        'W' => TextObject::Word { big: true },
        '"' | '\'' | '`' => TextObject::Quote(ch),
        '(' | ')' | 'b' => TextObject::Bracket('('),
        '[' | ']' => TextObject::Bracket('['),
        '{' | '}' | 'B' => TextObject::Bracket('{'),
        '<' | '>' => TextObject::Bracket('<'),
        'p' => TextObject::Paragraph,
        't' => TextObject::XmlTag,
        's' => TextObject::Sentence,
        _ => return None,
    })
}
/// Returns `(start, end, kind)` where `end` is *exclusive* (one past the
/// last character to act on). `kind` is `Linewise` for line-oriented text
/// objects like paragraphs and `Exclusive` otherwise.
pub fn text_object_range<H: hjkl_engine::types::Host>(
    ed: &Editor<hjkl_buffer::View, H>,
    obj: TextObject,
    inner: bool,
    count: usize,
) -> Option<(Pos, Pos, RangeKind)> {
    match obj {
        TextObject::Word { big } => {
            word_text_object(ed, inner, big, count).map(|(s, e)| (s, e, RangeKind::Exclusive))
        }
        TextObject::Quote(q) => {
            quote_text_object(ed, q, inner, count).map(|(s, e)| (s, e, RangeKind::Exclusive))
        }
        TextObject::Bracket(open) => bracket_text_object(ed, open, inner, count),
        TextObject::Paragraph => {
            paragraph_text_object(ed, inner, count).map(|(s, e)| (s, e, RangeKind::Linewise))
        }
        // A count walks outward as Visual mode's does (vim's
        // `current_tagblock`), whose inclusive end is made exclusive here.
        TextObject::XmlTag if count > 1 => {
            tag_visual(ed, ed.cursor(), inner, count).map(|(s, (row, col))| {
                let len = buf_line(ed.buffer(), row).map_or(0, |l| l.chars().count());
                let end = if col < len {
                    (row, col + 1)
                } else {
                    (row + 1, 0)
                };
                (s, end, RangeKind::Exclusive)
            })
        }
        TextObject::XmlTag => tag_text_object(ed, inner).map(|(s, e)| (s, e, RangeKind::Exclusive)),
        TextObject::Sentence => {
            sentence_text_object(ed, inner, count).map(|(s, e)| (s, e, RangeKind::Exclusive))
        }
    }
}

/// What a Visual-mode text object ported from vim (`is` / `as`, `iw` / `aw`)
/// does to the selection.
#[derive(Debug, PartialEq, Eq)]
pub enum VisualTextObject {
    /// Select the object afresh, charwise: anchor and cursor, inclusive.
    Select(Pos, Pos),
    /// Extend the selection: the cursor lands here, the anchor and the
    /// Visual mode stay.
    Extend(Pos),
}

pub fn is_wordchar(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

#[cfg(test)]
mod tests {
    use hjkl_buffer::View;
    use hjkl_engine::{
        DefaultHost,
        Editor,
        Options,
    };

    pub(super) fn make_editor(content: &str) -> Editor<View, DefaultHost> {
        let buf = View::from_str(content);
        let host = DefaultHost::new();
        crate::vim::vim_editor(buf, host, Options::default())
    }
}
