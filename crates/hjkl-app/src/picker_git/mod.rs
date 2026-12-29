//! Git picker sources and commit preview rendering.

mod branches;
mod commit;
mod log;
mod remotes;
mod stash;
mod status;
mod style;
mod tags;

pub use branches::GitBranchPicker;
pub use commit::render_commit;
pub use log::{
    GitFileHistoryPicker,
    GitLogPicker,
};
pub use remotes::GitRemotesPicker;
pub use stash::GitStashPicker;
pub use status::GitStatusPicker;
pub use tags::GitTagsPicker;

const SENTINEL_LABEL: &str = "  not a git repo";
