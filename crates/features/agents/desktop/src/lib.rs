//! The agents feature's desktop part: the agents pane ([`views::agents`]),
//! an agent's chat and its tab's panel, the bar above it, the agent's tools
//! in the right dock, Agent defaults in Settings, the agents' and the
//! chats' states ([`shell_state::agents`], [`shell_state::chats`]) and
//! their links ([`link::agents`], [`link::chat`], [`link::agent_tools`]).
//! It fills the shell (`helmsmith-desktop`).
//!
//! The shell's and the models' modules are named here as the moved files
//! name them (`crate::registry`, `crate::chat_vm`, ...).

use helmsmith_agents_model::{
    agent_card_vm, agent_rows_vm, agent_tools_vm, chat_vm, cli_vm, document_vm, working_copies_vm,
};
use helmsmith_desktop::{app_state, model, registry, shell, theme_adapter, view_models};
use helmsmith_desktop_model::{workspace_vm, workspaces};
use helmsmith_isolation_model::record_vm;
use helmsmith_limits_model::limits_vm;
use helmsmith_plugins_model::tools_vm;
use helmsmith_programs_model::programs_vm;
use helmsmith_repositories_model::{deliver_vm, pull_request_vm};
use helmsmith_sign_ins_model::sign_ins_vm;

// Named by a doc link only (the agents' state's `default_program`).
#[cfg(doc)]
use helmsmith_desktop_model as desktop_model;

pub mod cli_owners;

/// The feature's views, beside the shell's (`helmsmith_desktop::views`) and
/// the lower features' it draws or opens.
pub mod views {
    pub use helmsmith_desktop::views::*;
    pub use helmsmith_isolation_desktop::views::record_sheet;
    pub use helmsmith_programs_desktop::views::row_programs;
    pub use helmsmith_repositories_desktop::views::pull_request_form;

    pub mod agent_bar;
    pub mod agent_tools;
    pub mod agents;
    pub mod chat;
    pub mod chat_panel;
    pub mod document_panel;

    /// Its Settings parts, beside the shell's and the groups Agent defaults
    /// draws.
    pub mod settings {
        pub use helmsmith_desktop::views::settings::*;
        pub use helmsmith_isolation_desktop::views::settings::{isolation, sandbox};
        pub use helmsmith_limits_desktop::views::settings::limits;
        pub use helmsmith_programs_desktop::views::settings::agent_programs;

        pub mod agent_defaults;
    }
}

/// The feature's states, beside the shell's (`helmsmith_desktop::shell_state`)
/// and the lower features' they read.
pub mod shell_state {
    pub use helmsmith_desktop::shell_state::*;
    pub use helmsmith_plugins_desktop::shell_state::plugins;
    pub use helmsmith_repositories_desktop::shell_state::hosts;

    pub mod agents;
    pub mod chats;

    pub use agents::{WorkspaceAgentsEvent, WorkspaceAgentsState};
    pub use chats::{ChatNotice, ChatsEvent, ChatsState};
    pub use plugins::PluginsState;
}

/// The feature's commands over the link, beside the link itself
/// (`helmsmith_desktop::link`) and the lower features' the moved files send.
pub mod link {
    pub use helmsmith_desktop::link::*;
    pub use helmsmith_isolation_desktop::link::sandboxes;
    pub use helmsmith_repositories_desktop::link::hosts;

    pub mod agent_tools;
    pub mod agents;
    pub mod chat;

    pub use agent_tools::{AgentToolCommands, AgentToolCommandsOf};
    pub use agents::{AgentCommands, AgentCommandsOf, AgentLinkCommands};
    pub use chat::{ChatCommands, ChatCommandsOf, ReplyChunks};
    pub use hosts::{HostCommands, HostCommandsOf};
}
