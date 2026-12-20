//! The repositories feature's desktop part: Source repositories in
//! Settings, a pull request's form ([`views::pull_request_form`]), the
//! Record panel's clone ([`views::record_clone`]), the hosts' watch, the
//! hosts' state ([`shell_state::hosts`]) and their link ([`link::hosts`]).
//! It fills the shell (`helmsmith-desktop`).
//!
//! The shell's and the models' modules are named here as the moved files
//! name them (`crate::registry`, `crate::hosts_vm`, ...).

use helmsmith_desktop::{model, registry, theme_adapter, view_models};
use helmsmith_desktop_model::workspace_vm;
use helmsmith_plugins_desktop::plugins_elements;
use helmsmith_plugins_model::{
    action_runs, actions_vm, plugins_model, record_actions_vm, sheet_vm, tools_vm,
};
use helmsmith_repositories_model::{hosts_vm, pull_request_vm};

/// The feature's views, beside the shell's (`helmsmith_desktop::views`) and
/// the plugins' it opens or fills.
pub mod views {
    pub use helmsmith_desktop::views::*;
    pub use helmsmith_plugins_desktop::views::{record_pane, run_sheet};

    pub mod hosts_watch;
    pub mod pull_request_form;
    pub mod record_clone;

    /// Its Settings parts, beside the shell's.
    pub mod settings {
        pub use helmsmith_desktop::views::settings::*;

        pub mod repositories;
    }
}

/// The feature's state, beside the shell's (`helmsmith_desktop::shell_state`)
/// and the plugins' it reads.
pub mod shell_state {
    pub use helmsmith_desktop::shell_state::*;
    pub use helmsmith_plugins_desktop::shell_state::plugins;

    pub mod hosts;

    pub use hosts::{HostsEvent, HostsState};
}

/// The feature's commands over the link, beside the link itself
/// (`helmsmith_desktop::link`).
pub mod link {
    pub use helmsmith_desktop::link::*;

    pub mod hosts;

    pub use hosts::{HostCommands, HostCommandsOf};
}
