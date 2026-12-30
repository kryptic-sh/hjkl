//! Who asked for a command.
//!
//! Vim remembers only the commands the user typed: the `":` register and `@:`
//! replay follow the same rule (`:help cmdline`). A command run from startup
//! flags, an RPC call or an internal caller (a picker, the explorer, the menu,
//! a key action) runs, but is not remembered.

/// Who asked for an ex command; decides what is remembered.
#[derive(Debug, Clone, Copy)]
pub enum Origin {
    /// Typed on the `:` line (or in the command-line window).
    Typed,
}

impl Origin {
    /// Whether a command run with this origin is remembered: it updates
    /// `last_ex_command` (the `@:` target), the `":` register and the ex
    /// history ring.
    pub fn records_history(self) -> bool {
        matches!(self, Self::Typed)
    }
}
