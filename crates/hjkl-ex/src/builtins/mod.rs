//! Built-in ex-command handlers and registration table.

mod abbrev;
mod comment;
mod files;
mod history;
mod info;
mod lines;
mod needs;
mod normal;
mod quickfix;
mod read;
mod retab;
mod screen;
mod set;
mod shift;
mod sort;
mod substitute;
mod swap;
mod table;

#[expect(
    unused_imports,
    reason = "preserve original pub item on builtins::* surface"
)]
pub use lines::join_bang_handler;
pub use lines::{
    delete_handler,
    join_handler,
    yank_handler,
};
pub use needs::{
    Needs,
    SHELL_COMMANDS_DISABLED,
    needs_of,
    read_needs,
    shell_filter_needs,
};
pub use normal::normal_handler;
pub use read::read_handler_at_zero;
pub use shift::shift_handler;
pub use substitute::{
    repeat_substitute_handler,
    substitute_handler,
};
pub use table::register_builtins;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::effect::ExEffect;
    use hjkl_engine::{
        DefaultHost,
        Editor,
    };

    pub(super) fn dispatch(
        ed: &mut Editor<hjkl_buffer::View, DefaultHost>,
        input: &str,
    ) -> Option<ExEffect> {
        let mut reg = crate::registry::Registry::<DefaultHost>::new();
        register_builtins(&mut reg);
        crate::try_dispatch(&reg, ed, input)
    }
}
