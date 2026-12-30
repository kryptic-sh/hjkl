//! Who asked for a command.
//!
//! Vim remembers only the commands the user typed: the `":` register and `@:`
//! replay follow the same rule (`:help cmdline`). A command run from startup
//! flags, an RPC call, a mapping replay or an internal caller (a picker, the
//! explorer, the menu, a key action) runs, but is not remembered.

/// Who asked for a command; decides what is remembered and whether a prompt
/// can be shown.
#[derive(Debug, Clone, Copy)]
pub enum Origin {
    /// Typed on the `:` line (or in the command-line window).
    Typed,
    /// Startup flags (`-c`, `+cmd`, `-o`/`-O`/`-p`, `-q`) and the inner
    /// command of `:cdo`/`:cfdo`.
    Script,
    /// A key action, menu, picker, explorer or `@:` replay running the action
    /// directly.
    Internal,
    /// A key mapping replayed its keys through the recursive replay path.
    Mapping,
    /// An `nvim_*` RPC method.
    Rpc,
}

impl Origin {
    /// Whether a command run with this origin is remembered: it updates
    /// `last_ex_command` (the `@:` target), the `":` register and the ex
    /// history ring.
    pub fn records_history(self) -> bool {
        matches!(self, Self::Typed)
    }

    /// Whether a command run with this origin may open a prompt.
    ///
    /// Only a typed command can: a prompt its origin cannot answer would
    /// hang the session, so a command that needs one refuses with an error
    /// and leaves the buffer unchanged. `Mapping` cannot prompt until
    /// mappings take the typed-key route.
    pub fn can_prompt(self) -> bool {
        matches!(self, Self::Typed)
    }
}
