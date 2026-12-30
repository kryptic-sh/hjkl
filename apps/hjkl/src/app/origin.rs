//! Who asked for a command.
//!
//! Vim remembers only the commands the user typed: the `":` register and `@:`
//! replay follow the same rule (`:help cmdline`). A command run from startup
//! flags, an RPC call, a mapping replay, a macro replay or an internal caller
//! (a picker, the explorer, the menu, a key action) runs, but is not
//! remembered.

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
    /// A key mapping replaying its keys (`:map` or `:noremap`).
    Mapping,
    /// A key replayed from a register by `@a`/`@@`.
    Macro,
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
    /// A typed command may, and so may a mapping or a macro: their remaining
    /// keys are fed through the same key route as typed keys, so they answer
    /// the prompt it opened. `Script`, `Internal` and `Rpc` cannot answer a
    /// prompt, so a command that needs one refuses with an error and leaves
    /// the buffer unchanged.
    pub fn can_prompt(self) -> bool {
        matches!(self, Self::Typed | Self::Mapping | Self::Macro)
    }

    /// Whether this origin's keys can answer a key-driven prompt — the
    /// command line, the `!` filter or `/` `?` search.
    ///
    /// These prompts are opened by a key and answered by the keys that follow
    /// it. A key origin arrives as a stream of keys: typed keys, a mapping's
    /// rhs, a macro replay or RPC key input (`nvim_input("!!echo hi\r")` types
    /// into the filter and submits it, like typed keys do). `Script` (`-c`,
    /// `:cdo`) and `Internal` (a key action run directly) have no keys
    /// following them, so a prompt they opened could never be answered and is
    /// refused instead.
    ///
    /// This differs from [`Origin::can_prompt`], which also refuses `Rpc`: a
    /// command's own prompt (`:s///c`) needs an interactive session that an
    /// RPC call cannot resume, while an RPC key input carries its answers as
    /// the keys that follow.
    pub fn drives_key_prompts(self) -> bool {
        matches!(self, Self::Typed | Self::Mapping | Self::Macro | Self::Rpc)
    }
}
