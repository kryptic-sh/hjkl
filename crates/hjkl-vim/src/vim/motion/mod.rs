//! Vim FSM: motion.
//!
//! Split out of the monolithic `vim.rs` (#267 follow-up).

mod apply;
mod execute;
mod find_bracket;
mod parse;
mod screen;
mod search;

pub use apply::*;
pub use execute::*;
pub use find_bracket::*;
pub use parse::*;
pub use screen::*;
pub use search::*;
