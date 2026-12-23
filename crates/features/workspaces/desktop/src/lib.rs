//! The Workspaces feature's desktop part: the start page, the list of
//! Workspaces the window's root draws over the shell, with its form, its
//! checks and installs, and a runtime's card and its sign-ins
//! ([`views::workspaces`]). It fills the shell (`helmsmith-desktop`).
//!
//! The shell's and the models' modules are named here as the moved files
//! name them (`crate::app_root`, `crate::workspace_vm`, ...).

use helmsmith_desktop::{app_root, engine, model, registry, shell, theme_adapter, view_models};
use helmsmith_desktop_model::{check_vm, data_folder, install_vm, workspace_vm, workspaces};
use helmsmith_isolation_model::isolation_vm;
use helmsmith_limits_model::limits_vm;
use helmsmith_secrets_model::secrets_vm;
use helmsmith_sign_ins_model::sign_ins_vm;

// Named by a doc link only (the runtime card's data folder).
#[cfg(doc)]
use helmsmith_desktop_model as desktop_model;

/// The feature's views, beside the shell's (`helmsmith_desktop::views`) and
/// the lower features' it draws.
pub mod views {
    pub use helmsmith_desktop::views::*;
    pub use helmsmith_sign_ins_desktop::views::sign_ins;

    pub mod workspaces;
}

/// The shell's state (`helmsmith_desktop::shell_state`) and the lower
/// features' the moved files read.
pub mod shell_state {
    pub use helmsmith_agents_desktop::shell_state::agents;
    pub use helmsmith_desktop::shell_state::*;
    pub use helmsmith_intents_desktop::shell_state::intents;
    pub use helmsmith_sign_ins_desktop::shell_state::sign_ins;
    pub use helmsmith_skill_packs_desktop::shell_state::skill_packs;

    pub use agents::WorkspaceAgentsState;
    pub use intents::IntentsState;
    pub use sign_ins::SignInsState;
}
