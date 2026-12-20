//! The intents feature's desktop part: the Intents pane in the right dock
//! ([`views::intents`]), with what other features add to it
//! ([`views::intents::parts`]), the intents' state
//! ([`shell_state::intents`]) and their link ([`link::intents`]). It fills
//! the shell (`helmsmith-desktop`).
//!
//! The shell's and the models' modules are named here as the moved files
//! name them (`crate::registry`, `crate::intent_vm`, ...).

use helmsmith_agents_model::{agent_rows_vm, agent_tools_vm, working_copies_vm};
use helmsmith_desktop::{model, registry, shell, theme_adapter, view_models};
use helmsmith_desktop_model as desktop_model;
use helmsmith_desktop_model::workspace_vm;
use helmsmith_intents_model::intent_vm;
use helmsmith_limits_model::limits_vm;
use helmsmith_programs_model::programs_vm;
use helmsmith_secrets_model::secrets_vm;
use helmsmith_sign_ins_model::sign_ins_vm;

/// The feature's views, beside the shell's (`helmsmith_desktop::views`) and
/// the lower features' it draws.
pub mod views {
    pub use helmsmith_agents_desktop::views::agent_tools;
    pub use helmsmith_desktop::views::*;
    pub use helmsmith_programs_desktop::views::row_programs;

    pub mod intents;
}

/// The feature's state, beside the shell's (`helmsmith_desktop::shell_state`)
/// and the lower features' it reads.
pub mod shell_state {
    pub use helmsmith_agents_desktop::shell_state::agents;
    pub use helmsmith_desktop::shell_state::*;
    pub use helmsmith_sign_ins_desktop::shell_state::sign_ins;

    pub mod intents;

    pub use intents::IntentsState;
}

/// The feature's commands over the link, beside the link itself
/// (`helmsmith_desktop::link`).
pub mod link {
    pub use helmsmith_desktop::link::*;

    pub mod intents;

    pub use intents::{IntentAnswer, IntentCommands, IntentCommandsOf, IntentLinkCommands};
}
