//! The features' states a shell's services hold by key, beside the shell's
//! own state (`helmsmith_desktop::shell_state`), named here as before.

pub use helmsmith_desktop::shell_state::*;

pub use helmsmith_agents_desktop::shell_state::{agents, chats};
pub use helmsmith_flows_desktop::shell_state::flows;
pub use helmsmith_intents_desktop::shell_state::intents;
pub use helmsmith_monitors_desktop::shell_state::monitors;
pub use helmsmith_operations_desktop::shell_state::operations;
pub use helmsmith_plugins_desktop::shell_state::plugins;
pub use helmsmith_repositories_desktop::shell_state::hosts;
pub use helmsmith_routines_desktop::shell_state::routines;
pub use helmsmith_secrets_desktop::shell_state::secrets;
pub use helmsmith_sign_ins_desktop::shell_state::sign_ins;
pub use helmsmith_skill_packs_desktop::shell_state::skill_packs;

pub use agents::{WorkspaceAgentsEvent, WorkspaceAgentsState};
pub use chats::{ChatNotice, ChatsEvent, ChatsState};
pub use flows::FlowsState;
pub use hosts::{HostsEvent, HostsState};
pub use intents::IntentsState;
pub use plugins::{PluginsEvent, PluginsState};
pub use routines::RoutinesState;
pub use secrets::SecretsState;
pub use sign_ins::SignInsState;
