//! The flows feature's desktop part: the flows' state
//! ([`shell_state::flows`]), their link ([`link::flows`]) and the Flows view
//! ([`views::flow_panel`]). It fills the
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

/// The feature's views: the Flows view.
pub mod views {
    pub mod flow_files;
    pub mod flow_items;
    pub mod flow_panel;
    mod flow_panel_view;
    pub mod flow_picker;
}

pub use views::flow_files::{with_platform, FlowFileDialogs};

pub use views::flow_panel::{
    close_flow, flow_on_screen, init, open_flow, register as register_full_view, FlowPanel,
    SaveFlow, FLOWS_VIEW,
};

/// What the flows give the shell of runtime `runtime`, whose Workspace's
/// folder on this computer is `folder`: the files of its drafts and canvas
/// positions, in that folder.
pub fn shell_given(given: Given, folder: &Path, runtime: &RuntimeId) -> Given {
    given.with(FlowFiles::new(folder, runtime))
}
