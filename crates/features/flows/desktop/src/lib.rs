//! The flows feature's desktop part: the flows' state
//! ([`shell_state::flows`]) and their link ([`link::flows`]). It fills the
//! shell (`helmsmith-desktop`).

use std::path::Path;

use helmsmith_desktop::shell_state::Given;
use helmsmith_desktop_model::workspaces::RuntimeId;
use helmsmith_flows_model::keep::FlowFiles;

/// The feature's state, beside the shell's (`helmsmith_desktop::shell_state`).
pub mod shell_state {
    pub use helmsmith_desktop::shell_state::*;

    pub mod flows;

    pub use flows::FlowsState;
}

/// The feature's commands over the link, beside the link itself
/// (`helmsmith_desktop::link`).
pub mod link {
    pub use helmsmith_desktop::link::*;

    pub mod flows;

    pub use flows::{FlowAnswer, FlowCommands, FlowCommandsOf};
}

/// What the flows give the shell of runtime `runtime`, whose Workspace's
/// folder on this computer is `folder`: the files of its drafts and canvas
/// positions, in that folder.
pub fn shell_given(given: Given, folder: &Path, runtime: &RuntimeId) -> Given {
    given.with(FlowFiles::new(folder, runtime))
}
