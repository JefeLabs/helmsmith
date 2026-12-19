//! The features' states a shell's services hold, made as its state is: the
//! typed fields of [`super::ShellServices`], which name them.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::{App, AppContext as _, Entity};
use helmsmith_theme::state::ThemeState;

use super::domains::{AppStateHolder, ConnectionState, SharedHooks};
use super::{
    ChatsState, HostsState, IntentsState, PluginsState, SecretsState, SignInsState,
    WorkspaceAgentsState,
};

/// The features' states a shell's services hold, made by
/// [`feature_states`]; the chats' one is made later, by [`chats_state`].
pub struct FeatureStates {
    pub agents: Entity<WorkspaceAgentsState>,
    pub intents: Entity<IntentsState>,
    pub plugins: Entity<PluginsState>,
    pub secrets: Entity<SecretsState>,
    pub sign_ins: Entity<SignInsState>,
    pub hosts: Entity<HostsState>,
}

/// Makes the features' states of a shell's state, in today's order: the
/// agents' (with the theme they draw tabs in, the app state they keep and
/// the shell's hooks), the intents', the plugins', the secrets', the
/// sign-ins' and the hosts'.
pub(crate) fn feature_states(
    theme_state: ThemeState,
    app_state: Rc<RefCell<AppStateHolder>>,
    hooks: &Rc<SharedHooks>,
    cx: &mut App,
) -> FeatureStates {
    let agents = cx.new(|_| WorkspaceAgentsState::new(theme_state, app_state, hooks.clone()));
    let intents = cx.new(|_| IntentsState::new());
    let plugins = cx.new(|_| PluginsState::new(hooks.clone()));
    let secrets = cx.new(|_| SecretsState::new());
    let sign_ins = cx.new(|_| SignInsState::new());
    let hosts = cx.new(|_| HostsState::new());
    FeatureStates {
        agents,
        intents,
        plugins,
        secrets,
        sign_ins,
        hosts,
    }
}

/// Makes the chats' state, which follows the connection and the agents.
pub(crate) fn chats_state(
    connection: &Entity<ConnectionState>,
    agents: &Entity<WorkspaceAgentsState>,
    cx: &mut App,
) -> Entity<ChatsState> {
    cx.new(|cx| ChatsState::new(connection, agents, cx))
}
