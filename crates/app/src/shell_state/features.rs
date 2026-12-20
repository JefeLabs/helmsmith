//! The features' states a shell's services hold, as the features made them
//! ([`super::StateParts`]): the typed fields of [`super::ShellServices`],
//! which name them, until the services hold them only by key.

use gpui_kit::Entity;

use super::parts::FeatureParts;
use super::{
    ChatsState, HostsState, IntentsState, PluginsState, SecretsState, SignInsState,
    WorkspaceAgentsState,
};

/// The features' states a shell's services hold.
pub(crate) struct FeatureStates {
    pub(crate) agents: Entity<WorkspaceAgentsState>,
    pub(crate) intents: Entity<IntentsState>,
    pub(crate) plugins: Entity<PluginsState>,
    pub(crate) secrets: Entity<SecretsState>,
    pub(crate) sign_ins: Entity<SignInsState>,
    pub(crate) hosts: Entity<HostsState>,
    pub(crate) chats: Entity<ChatsState>,
}

impl FeatureStates {
    /// The states the features provided in `parts`. A shell's features
    /// provide each; one missing is the mistake [`FeatureParts::expect`]
    /// reports, and then the shell cannot be made.
    pub(crate) fn of(parts: &FeatureParts) -> Self {
        fn state<T: 'static>(parts: &FeatureParts) -> Entity<T> {
            parts.expect::<Entity<T>>().unwrap_or_else(|| {
                panic!(
                    "a shell was made with no {} state",
                    std::any::type_name::<T>()
                )
            })
        }
        Self {
            agents: state(parts),
            intents: state(parts),
            plugins: state(parts),
            secrets: state(parts),
            sign_ins: state(parts),
            hosts: state(parts),
            chats: state(parts),
        }
    }
}
