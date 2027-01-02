//! The key that completes a chord, and what it means in each place a chord
//! can take one.

use hjkl_engine::Input;

/// A key as a pending chord takes it. hjkl-vim does not depend on a terminal
/// library: hosts translate their native keys into [`Input`] and convert that
/// with [`From`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Key {
    Char(char),
    Esc,
    /// `<CR>`, with or without Ctrl.
    Enter,
    /// `<CR>` with Shift or Alt: `r` breaks the line on it, and no operator
    /// takes it.
    ModifiedEnter,
    Backspace,
    Tab,
    Left,
    Right,
    /// `<Up>`, with or without Ctrl.
    Up,
    /// `<Down>`, with or without Ctrl.
    Down,
    Home,
    End,
    /// An operator takes it as `<Home>`; `g` does not.
    ShiftHome,
    /// An operator takes it as `<End>`; `g` does not.
    ShiftEnd,
    ShiftLeft,
    ShiftRight,
    CtrlLeft,
    CtrlRight,
    CtrlHome,
    /// A character typed with Ctrl.
    Ctrl(char),
    /// A character typed with Alt.
    Alt(char),
    /// A key no chord takes, such as a function key.
    Other,
}

impl From<Input> for Key {
    fn from(input: Input) -> Self {
        use hjkl_engine::Key as Code;
        match (input.key, input.ctrl, input.alt, input.shift) {
            (Code::Char(c), false, false, _) => Self::Char(c),
            (Code::Char(c), true, false, _) => Self::Ctrl(c),
            (Code::Char(c), false, true, _) => Self::Alt(c),
            (Code::Esc, ..) => Self::Esc,
            (Code::Enter, _, false, false) => Self::Enter,
            (Code::Enter, false, ..) => Self::ModifiedEnter,
            (_, _, true, _) => Self::Other,
            (Code::Backspace, false, ..) => Self::Backspace,
            (Code::Tab, false, _, false) => Self::Tab,
            (Code::Left, false, _, false) => Self::Left,
            (Code::Left, false, _, true) => Self::ShiftLeft,
            (Code::Left, true, _, false) => Self::CtrlLeft,
            (Code::Right, false, _, false) => Self::Right,
            (Code::Right, false, _, true) => Self::ShiftRight,
            (Code::Right, true, _, false) => Self::CtrlRight,
            (Code::Up, _, _, false) => Self::Up,
            (Code::Down, _, _, false) => Self::Down,
            (Code::Home, false, _, false) => Self::Home,
            (Code::Home, false, _, true) => Self::ShiftHome,
            (Code::Home, true, _, false) => Self::CtrlHome,
            (Code::End, false, _, false) => Self::End,
            (Code::End, false, _, true) => Self::ShiftEnd,
            _ => Self::Other,
        }
    }
}

impl Key {
    /// The character where a chord names something with it: a mark, a
    /// register or a text object. Vim drops Alt there.
    pub(crate) fn name(self) -> Option<char> {
        match self {
            Self::Char(c) | Self::Alt(c) => Some(c),
            _ => None,
        }
    }

    /// The character `f`, `t` and their capitals look for. Ctrl with a letter
    /// of either case, `\`, `]`, `^`, `_` or `6` gives the control character,
    /// and with any other key that key. `<C-v>`, `<C-q>` and `<C-k>` would
    /// start a literal or a digraph, which is not supported, `<C-c>`
    /// interrupts, and `<C-[>` and `<C-@>` give nothing.
    pub(crate) fn literal(self) -> Option<char> {
        match self {
            Self::Tab => Some('\t'),
            Self::Ctrl(c) => match c.to_ascii_lowercase() {
                'c' | 'k' | 'q' | 'v' | '[' | '@' => None,
                c @ ('a'..='z' | '\\' | ']' | '^' | '_') => Some(char::from(c as u8 & 0x1f)),
                '6' => Some('\u{1e}'),
                c => Some(c),
            },
            _ => self.name(),
        }
    }

    /// What `r` writes, `\n` for a line break. `<C-e>` and `<C-y>` would copy
    /// from the next or previous line, which is not supported.
    pub(crate) fn replacement(self) -> Option<char> {
        match self {
            Self::Enter | Self::ModifiedEnter | Self::Ctrl('j' | 'J' | 'm' | 'M') => Some('\n'),
            Self::Ctrl('e' | 'E' | 'y' | 'Y') => None,
            _ => self.literal(),
        }
    }

    /// The motion an operator runs for a key other than a character, as the
    /// character that names the same motion. `\u{8}` is `<BS>`.
    pub(crate) fn motion(self) -> Option<char> {
        match self {
            Self::Left => Some('h'),
            Self::Right => Some('l'),
            Self::Up | Self::Ctrl('p') => Some('k'),
            Self::Down | Self::Ctrl('j' | 'n') => Some('j'),
            Self::Home | Self::ShiftHome => Some('0'),
            Self::End | Self::ShiftEnd => Some('$'),
            Self::Enter | Self::Ctrl('m') => Some('+'),
            // Neovim folds the case of `<C-h>` only: `d<C-S-j>` cancels.
            Self::Backspace | Self::Ctrl('h' | 'H') => Some('\u{8}'),
            Self::Ctrl(' ') => Some('W'),
            Self::ShiftLeft => Some('b'),
            Self::ShiftRight => Some('w'),
            Self::CtrlLeft => Some('B'),
            Self::CtrlRight => Some('W'),
            _ => None,
        }
    }

    /// The second key of an operator's `g` motion.
    pub(crate) fn op_g_command(self) -> Option<char> {
        match self {
            Self::Char(c) => Some(c),
            Self::Up => Some('k'),
            Self::Down => Some('j'),
            Self::Home => Some('0'),
            Self::End => Some('$'),
            _ => None,
        }
    }

    /// The second key of a `g` command. `\u{1}` and `\u{18}` are `g<C-a>` and
    /// `g<C-x>`.
    pub(crate) fn g_command(self) -> Option<char> {
        match self {
            Self::Ctrl('a' | 'A') => Some('\u{1}'),
            Self::Ctrl('x' | 'X') => Some('\u{18}'),
            _ => self.op_g_command(),
        }
    }

    /// The second key of a `z` command.
    pub(crate) fn z_command(self) -> Option<char> {
        match self {
            Self::Char(c) => Some(c),
            Self::Left => Some('h'),
            Self::Right => Some('l'),
            _ => None,
        }
    }
}
