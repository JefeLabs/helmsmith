//! The part of the shell's state that view models read, without the
//! features' own models: the agent list, open tabs, selection, the
//! connection, the intents, the agent defaults, the limits status, the
//! daemon's machine and the path to it, and the daemon's overviews.
//! [`ShellModel`](crate::model::ShellModel) holds it and changes it.

use std::any::Any;
use std::cmp::Reverse;
use std::fmt;

use helmsmith_client::remote::PathInUse;
use helmsmith_protocol::agent::{Agent, AgentProgram, Repo};
use helmsmith_protocol::daemon::HostInfo;
use helmsmith_protocol::feedback::FeedbackSettings;
use helmsmith_protocol::hosts::RepoHost;
use helmsmith_protocol::ids::{AgentId, IntentId};
use helmsmith_protocol::intent::{AgentDefaults, Intent};
use helmsmith_protocol::limits::LimitsStatus;
use helmsmith_protocol::program::ProgramsStatus;
use helmsmith_protocol::secrets::SecretsOverview;
use helmsmith_protocol::sign_ins::SignInsOverview;

use super::connection::Connection;

/// The shell's state that view models read. Holds open agents only.
#[derive(Debug, Default)]
pub struct ShellCore {
    pub(crate) agents: Vec<Agent>,
    pub(crate) repos: Vec<Repo>,
    pub(crate) selected: Option<AgentId>,
    pub(crate) tabs: Vec<AgentId>,
    pub(crate) active_tab: Option<AgentId>,
    pub(crate) connection: Connection,
    pub(crate) last_seq: Option<u64>,
    pub(crate) intents: Vec<Intent>,
    /// An `IntentsLoaded` was applied.
    pub(crate) intents_loaded: bool,
    pub(crate) agent_defaults: Option<AgentDefaults>,
    pub(crate) feedback_settings: Option<FeedbackSettings>,
    pub(crate) limits: Option<LimitsStatus>,
    pub(crate) daemon_host: Option<HostInfo>,
    pub(crate) data_path: Option<PathInUse>,
    pub(crate) secrets: Option<SecretsOverview>,
    pub(crate) sign_ins: Option<SignInsOverview>,
    pub(crate) repo_hosts: Option<Vec<RepoHost>>,
    pub(crate) programs: Option<ProgramsStatus>,
}

impl ShellCore {
    /// Open agents, oldest first (ties broken by id).
    pub fn agents(&self) -> Vec<&Agent> {
        let mut agents: Vec<&Agent> = self.agents.iter().collect();
        agents.sort_by_key(|a| (a.created_at, a.id.0));
        agents
    }

    /// The open agent `id`, if the model has it.
    pub fn agent(&self, id: AgentId) -> Option<&Agent> {
        self.agents.iter().find(|a| a.id == id)
    }

    pub fn repos(&self) -> &[Repo] {
        &self.repos
    }

    pub fn selected(&self) -> Option<AgentId> {
        self.selected
    }

    pub fn tabs(&self) -> &[AgentId] {
        &self.tabs
    }

    pub fn active_tab(&self) -> Option<AgentId> {
        self.active_tab
    }

    pub fn connection(&self) -> Connection {
        self.connection
    }

    pub fn last_seq(&self) -> Option<u64> {
        self.last_seq
    }

    /// Every intent the model has, the most recently changed first (ties
    /// broken by id). Of two copies of an intent the model keeps the one
    /// with the later `updated_at`, whatever order they arrive in.
    pub fn intents(&self) -> Vec<&Intent> {
        let mut intents: Vec<&Intent> = self.intents.iter().collect();
        intents.sort_by_key(|i| (Reverse(i.updated_at), i.id.0));
        intents
    }

    /// The intent `id`, if the model has it.
    pub fn intent(&self, id: IntentId) -> Option<&Intent> {
        self.intents.iter().find(|i| i.id == id)
    }

    /// Whether the intent list was loaded (an `IntentsLoaded` was applied
    /// since the app started); before that an empty list means nothing.
    pub fn intents_loaded(&self) -> bool {
        self.intents_loaded
    }

    /// The agent defaults, once loaded.
    pub fn agent_defaults(&self) -> Option<&AgentDefaults> {
        self.agent_defaults.as_ref()
    }

    /// The program an intent with none of its own uses: the defaults', and
    /// while they are unknown the default program.
    pub fn default_program(&self) -> AgentProgram {
        self.agent_defaults()
            .map(|defaults| defaults.program)
            .unwrap_or_default()
    }

    /// The feedback settings, once loaded.
    pub fn feedback_settings(&self) -> Option<&FeedbackSettings> {
        self.feedback_settings.as_ref()
    }

    /// The daemon's limits status, once loaded; kept across a reconnect
    /// until the read at the next connect answers, and gone when that read
    /// fails ([`Action::LimitsUnknown`](crate::model::Action::LimitsUnknown)).
    pub fn limits(&self) -> Option<&LimitsStatus> {
        self.limits.as_ref()
    }

    /// The machine the daemon runs on, as the last connect's health said;
    /// kept across a reconnect.
    pub fn daemon_host(&self) -> Option<&HostInfo> {
        self.daemon_host.as_ref()
    }

    /// How the link reaches a daemon on another machine, as at the last
    /// connect; `None` for a daemon on this computer. Kept across a
    /// reconnect.
    pub fn data_path(&self) -> Option<&PathInUse> {
        self.data_path.as_ref()
    }

    /// The daemon's secrets overview, once loaded; kept across a reconnect
    /// until the read at the next connect answers, and gone when that read
    /// fails ([`Action::SecretsUnknown`](crate::model::Action::SecretsUnknown)).
    pub fn secrets(&self) -> Option<&SecretsOverview> {
        self.secrets.as_ref()
    }

    /// The daemon's sign-ins overview, once loaded; kept across a reconnect
    /// until the read at the next connect answers, and gone when that read
    /// fails ([`Action::SignInsUnknown`](crate::model::Action::SignInsUnknown)).
    pub fn sign_ins(&self) -> Option<&SignInsOverview> {
        self.sign_ins.as_ref()
    }

    /// Each repository's host, once read; gone when a read fails or is not answered in time
    /// ([`Action::RepoHostsUnknown`](crate::model::Action::RepoHostsUnknown)). A dropped
    /// connection keeps them until the next read.
    pub fn repo_hosts(&self) -> Option<&[RepoHost]> {
        self.repo_hosts.as_deref()
    }

    /// The daemon's programs status, once loaded; kept across a reconnect
    /// until the read at the next connect answers, and gone when that read
    /// fails ([`Action::ProgramsUnknown`](crate::model::Action::ProgramsUnknown)).
    pub fn programs(&self) -> Option<&ProgramsStatus> {
        self.programs.as_ref()
    }
}

/// A feature of the app, by the name it registers under (`"intents"`,
/// `"monitors"`): what the shell knows of a feature.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FeatureId(pub &'static str);

/// A feature's own action, as the shell carries it without knowing its type:
/// any value that can be sent to another thread, copied, compared and
/// printed.
pub trait FeatureMessage: Any + Send + fmt::Debug {
    /// A copy, boxed.
    fn clone_box(&self) -> Box<dyn FeatureMessage>;
    /// Whether `other` is a message of the same type and equal to this one.
    fn eq_box(&self, other: &dyn FeatureMessage) -> bool;
    /// The message, to be read as its own type.
    fn as_any(&self) -> &dyn Any;
    /// The message, to be taken as its own type.
    fn into_any(self: Box<Self>) -> Box<dyn Any + Send>;
}

impl<T: Any + Send + Clone + PartialEq + fmt::Debug> FeatureMessage for T {
    fn clone_box(&self) -> Box<dyn FeatureMessage> {
        Box::new(self.clone())
    }

    fn eq_box(&self, other: &dyn FeatureMessage) -> bool {
        other.as_any().downcast_ref::<T>() == Some(self)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn into_any(self: Box<Self>) -> Box<dyn Any + Send> {
        self
    }
}

/// One of a feature's own actions, carried by the shell to the feature
/// `feature` without the shell knowing its type.
pub struct FeatureAction {
    pub feature: FeatureId,
    pub action: Box<dyn FeatureMessage>,
}

impl FeatureAction {
    /// `action`, for the feature `feature`.
    pub fn new(feature: FeatureId, action: impl FeatureMessage) -> Self {
        Self {
            feature,
            action: Box::new(action),
        }
    }

    /// The action as its own type `T`; `None` when it is of another type.
    pub fn message<T: FeatureMessage>(&self) -> Option<&T> {
        (*self.action).as_any().downcast_ref::<T>()
    }

    /// Takes the action as its own type `T`; `None`, and the action gone,
    /// when it is of another type.
    pub fn into_message<T: FeatureMessage>(self) -> Option<T> {
        self.action
            .into_any()
            .downcast::<T>()
            .ok()
            .map(|action| *action)
    }
}

impl Clone for FeatureAction {
    fn clone(&self) -> Self {
        Self {
            feature: self.feature,
            action: (*self.action).clone_box(),
        }
    }
}

/// The same feature, and actions of the same type that are equal.
impl PartialEq for FeatureAction {
    fn eq(&self, other: &Self) -> bool {
        self.feature == other.feature && (*self.action).eq_box(&*other.action)
    }
}

/// Only the feature is printed: the action's type is the feature's own.
impl fmt::Debug for FeatureAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FeatureAction")
            .field("feature", &self.feature)
            .finish_non_exhaustive()
    }
}
