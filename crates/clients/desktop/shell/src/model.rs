//! GPUI-free shell state: the agent list, open tabs, selection, the
//! connection, the intents, the agent defaults, the limits status, the
//! daemon's machine and the path to it, and the daemon's secrets overview
//! (where each secret and each variable of the agent's environment points,
//! never a value), driven by [`Action`]s. A feature's own actions
//! ([`Action::Feature`]) and state are its own, never this model's.
//! Applying one returns the [`Effect`]s the view layer must carry out. Chat
//! content is not kept here; it belongs to the web tab.

use std::ops::Deref;

use helmsmith_protocol::agent::{Agent, Repo};
use helmsmith_protocol::agent_files::DocumentRef;
use helmsmith_protocol::daemon::HostInfo;
use helmsmith_protocol::event::Event;
use helmsmith_protocol::feedback::FeedbackSettings;
use helmsmith_protocol::hosts::RepoHost;
use helmsmith_protocol::ids::AgentId;
use helmsmith_protocol::intent::{AgentDefaults, Intent};
use helmsmith_protocol::limits::LimitsStatus;
use helmsmith_protocol::program::ProgramsStatus;
use helmsmith_protocol::queue::QueueGroups;
use helmsmith_protocol::secrets::SecretsOverview;
use helmsmith_protocol::sign_ins::SignInsOverview;
use helmsmith_protocol::skill_packs::SkillPacks;
use helmsmith_protocol::terminal::TerminalKind;
use helmsmith_runtime_ssh::PathInUse;

pub use crate::desktop_model::center_tabs::{CenterTab, DocumentId};
pub use crate::desktop_model::connection::Connection;
pub use crate::desktop_model::shell_model::{Effect, ShellCore};

use crate::desktop_model::shell_model::FeatureAction;

/// Something that happened: from the daemon, the link, or the user.
// Actions are short-lived values moved straight into `apply`; boxing the
// event would only complicate the public `Action::Event(Event)` shape.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Snapshot {
        agents: Vec<Agent>,
        repos: Vec<Repo>,
        latest_seq: u64,
    },
    Event(Event),
    /// An agent the daemon answered a choice of its model or thinking with
    /// (it has no seq). Only its `model` and `effort` are taken, into the
    /// agent of that id the model holds: the rest of the answer may be older
    /// than an `agent_updated` event that came first. One the model does not
    /// hold is not added.
    AgentAnswered(Agent),
    ConnectionChanged(Connection),
    SelectAgent(AgentId),
    /// Opens agent `id`'s chat, or shows it when it is open.
    OpenTab(AgentId),
    CloseTab(CenterTab),
    /// The view layer could not carry out an open: closes tab `id` again and
    /// puts the active tab and the selection back to what they were before it
    /// (`active`, `selected`), as far as they still exist.
    RevertOpen {
        id: CenterTab,
        active: Option<CenterTab>,
        selected: Option<AgentId>,
    },
    /// Opens `document` of agent `agent` in a tab of its own, or shows the tab when it is
    /// open; selects the agent.
    OpenDocument {
        agent: AgentId,
        document: DocumentRef,
    },
    /// The tabs opened (or showed) document tab `id` of `agent`: to the compatibility
    /// mirror only, from `TabsState::take_compat_actions`.
    DocumentOpened {
        agent: AgentId,
        id: DocumentId,
    },
    /// Opens agent `agent`'s terminal tab number `slot` running `kind`, or shows it when it
    /// is open (whatever it runs); selects the agent.
    OpenTerminal {
        agent: AgentId,
        slot: u8,
        kind: TerminalKind,
    },
    RepoAdded(Repo),
    /// A repository as a change answers it (its source control turned on or
    /// off): replaces the repository of that id. One the model does not have
    /// is not added.
    RepoUpdated(Repo),
    /// Every intent, as the link lists them at connect: replaces the list.
    IntentsLoaded(Vec<Intent>),
    /// An intent as a command's answer has it (an event carries it too).
    /// Kept unless the model has a later copy; see [`ShellCore::intents`].
    IntentUpserted(Intent),
    /// The agent defaults, as loaded at connect or as a change answers them.
    AgentDefaultsLoaded(AgentDefaults),
    /// The feedback settings, as loaded at connect or as a change answers them.
    FeedbackSettingsLoaded(FeedbackSettings),
    /// The daemon's limits status, as loaded at connect and read again 5
    /// seconds later and then every 15 seconds while connected: replaces the
    /// status, as a `limits_updated` event does.
    LimitsLoaded(LimitsStatus),
    /// The limits status could not be read at connect, and is sent in the
    /// place of `LimitsLoaded`: drops the status the model has, which may be
    /// from a daemon that has restarted since, so nothing is drawn from it
    /// until a read succeeds. A read that fails while connected sends
    /// nothing, and the last status stays.
    LimitsUnknown,
    /// The machine the daemon runs on, as its health says at each connect;
    /// `None` from a daemon built before it said so. Kept until replaced.
    DaemonHostLoaded(Option<HostInfo>),
    /// How the link reaches a daemon on another machine (pinned HTTPS, or an
    /// SSH port-forward and why), as at each connect; `None` for a daemon
    /// on this computer. Kept until replaced.
    DataPathChanged(Option<PathInUse>),
    /// The daemon's secrets overview, as the link reads it at connect, after
    /// each `secrets_updated` event and after each secrets command: replaces
    /// the overview.
    SecretsLoaded(SecretsOverview),
    /// The overview could not be read at connect, and this is sent in the
    /// place of `SecretsLoaded`: drops the overview, which may be from a
    /// daemon that has restarted since. A read that fails while connected
    /// sends nothing, and the last overview stays.
    SecretsUnknown,
    /// The daemon's sign-ins overview, as the link reads it at connect, after
    /// each `sign_ins_updated` event and after each sign-in command:
    /// replaces the overview.
    SignInsLoaded(SignInsOverview),
    /// The overview could not be read at connect, and this is sent in the
    /// place of `SignInsLoaded`: drops the overview, which may be from a
    /// daemon that has restarted since. A read that fails while connected
    /// sends nothing, and the last overview stays.
    SignInsUnknown,
    /// Each repository's host, as the hosts watch reads them: replaces the list.
    RepoHostsLoaded(Vec<RepoHost>),
    /// The hosts could not be read (a refusal, or no answer in time): drops the list, which
    /// may be out of date. A connection that drops sends nothing: the list stays until the
    /// next read.
    RepoHostsUnknown,
    /// The daemon's programs status, as the link reads it at connect, after
    /// each `programs_updated` event and as the answer of each command that
    /// answers with it (a check, a build, a program's Try again): replaces
    /// the status.
    ProgramsLoaded(ProgramsStatus),
    /// The status could not be read at connect, and this is sent in the
    /// place of `ProgramsLoaded`: drops the status, which may be from a
    /// daemon that has restarted since. A read that fails while connected
    /// sends nothing, and the last status stays.
    ProgramsUnknown,
    /// The runtime's skill packs, as the link reads them at connect and after
    /// each `skill_packs_updated` event: replaces the list. A kept refusal
    /// stays.
    SkillPacksLoaded(SkillPacks),
    /// The answer of a push of the list the daemon took: replaces the list
    /// and clears a kept refusal.
    SkillPacksPushed(SkillPacks),
    /// The list could not be read at connect: drops it.
    SkillPacksUnknown,
    /// The daemon has no skill packs (it is older): drops the list.
    SkillPacksOlder,
    /// The daemon refused the list pushed, with its sentence.
    SkillPacksRefused(String),
    /// The queue's groups and caps, as the link reads them at connect and after each
    /// `queue_groups_updated` event: replaces them.
    QueueGroupsLoaded(QueueGroups),
    /// They could not be read at connect: drops them.
    QueueGroupsUnknown,
    /// The daemon has no queue groups (it is older): none hold an intent.
    QueueGroupsOlder,
    /// One of a feature's own actions, which the shell hands to that feature
    /// by its id; the shell's model holds no feature's state.
    Feature(FeatureAction),
}

impl Action {
    /// A feature's own action, as the shell carries it.
    pub fn feature(action: impl Into<FeatureAction>) -> Self {
        Self::Feature(action.into())
    }

    /// The action's kind, its variant's name: all a log line may say of it.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Snapshot { .. } => "Snapshot",
            Self::Event(_) => "Event",
            Self::AgentAnswered(_) => "AgentAnswered",
            Self::ConnectionChanged(_) => "ConnectionChanged",
            Self::SelectAgent(_) => "SelectAgent",
            Self::OpenTab(_) => "OpenTab",
            Self::CloseTab(_) => "CloseTab",
            Self::RevertOpen { .. } => "RevertOpen",
            Self::OpenDocument { .. } => "OpenDocument",
            Self::DocumentOpened { .. } => "DocumentOpened",
            Self::OpenTerminal { .. } => "OpenTerminal",
            Self::RepoAdded(_) => "RepoAdded",
            Self::RepoUpdated(_) => "RepoUpdated",
            Self::IntentsLoaded(_) => "IntentsLoaded",
            Self::IntentUpserted(_) => "IntentUpserted",
            Self::AgentDefaultsLoaded(_) => "AgentDefaultsLoaded",
            Self::FeedbackSettingsLoaded(_) => "FeedbackSettingsLoaded",
            Self::LimitsLoaded(_) => "LimitsLoaded",
            Self::LimitsUnknown => "LimitsUnknown",
            Self::DaemonHostLoaded(_) => "DaemonHostLoaded",
            Self::DataPathChanged(_) => "DataPathChanged",
            Self::SecretsLoaded(_) => "SecretsLoaded",
            Self::SecretsUnknown => "SecretsUnknown",
            Self::SignInsLoaded(_) => "SignInsLoaded",
            Self::SignInsUnknown => "SignInsUnknown",
            Self::RepoHostsLoaded(_) => "RepoHostsLoaded",
            Self::RepoHostsUnknown => "RepoHostsUnknown",
            Self::ProgramsLoaded(_) => "ProgramsLoaded",
            Self::ProgramsUnknown => "ProgramsUnknown",
            Self::SkillPacksLoaded(_) => "SkillPacksLoaded",
            Self::SkillPacksPushed(_) => "SkillPacksPushed",
            Self::SkillPacksUnknown => "SkillPacksUnknown",
            Self::SkillPacksOlder => "SkillPacksOlder",
            Self::SkillPacksRefused(_) => "SkillPacksRefused",
            Self::QueueGroupsLoaded(_) => "QueueGroupsLoaded",
            Self::QueueGroupsUnknown => "QueueGroupsUnknown",
            Self::QueueGroupsOlder => "QueueGroupsOlder",
            Self::Feature(_) => "Feature",
        }
    }
}

/// The shell's state: the part view models read ([`ShellCore`], which it
/// derefs to), and the count of its changes. Holds open agents only.
#[derive(Debug, Default)]
pub struct ShellModel {
    core: ShellCore,
    /// Counts the changes to what the shell draws from the model.
    revision: u64,
}

impl Deref for ShellModel {
    type Target = ShellCore;

    fn deref(&self) -> &ShellCore {
        &self.core
    }
}

impl ShellModel {
    pub fn new() -> Self {
        Self::default()
    }

    /// Counts the changes to what the shell draws from the model: the agents,
    /// the repositories, the selection, the tabs, the connection, the intents,
    /// the agent defaults, the limits status, the daemon's host, the path and
    /// the overviews. An action that leaves it unchanged (a streamed chunk, a
    /// replayed event, an older copy of an intent, a limits status that
    /// differs only in its time, an overview read again unchanged, chat
    /// content the web tab shows, a feature's own action) needs no redraw.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn apply(&mut self, action: Action) -> Vec<Effect> {
        let mut effects = Vec::new();
        let changed = match action {
            Action::Snapshot {
                agents,
                repos,
                latest_seq,
            } => self
                .core
                .apply_snapshot(agents, repos, latest_seq, &mut effects),
            Action::Event(event) => self.core.apply_event(event, &mut effects),
            Action::AgentAnswered(answered) => self.core.take_answer(answered),
            Action::ConnectionChanged(connection) => self.core.change_connection(connection),
            Action::SelectAgent(id) => self.core.select(id),
            Action::OpenTab(id) => self.core.open_tab(id, &mut effects),
            Action::CloseTab(id) => self.core.close_tab(id, &mut effects),
            Action::RevertOpen {
                id,
                active,
                selected,
            } => {
                self.core.revert_open(id, active, selected, &mut effects);
                true
            }
            // The tabs mint the document's number, and tell it as `DocumentOpened`.
            Action::OpenDocument { .. } => false,
            Action::DocumentOpened { agent, id } => {
                self.core.open_document(agent, id, &mut effects)
            }
            Action::OpenTerminal { agent, slot, .. } => {
                self.core.open_terminal(agent, slot, &mut effects)
            }
            Action::RepoAdded(repo) => self.core.upsert_repo(repo),
            Action::RepoUpdated(repo) => self.core.update_repo(repo),
            Action::IntentsLoaded(intents) => self.core.load_intents(intents),
            Action::IntentUpserted(intent) => self.core.upsert_intent(intent),
            Action::AgentDefaultsLoaded(defaults) => self.core.load_agent_defaults(defaults),
            Action::FeedbackSettingsLoaded(settings) => self.core.load_feedback_settings(settings),
            Action::LimitsLoaded(status) => self.core.replace_limits(status),
            Action::LimitsUnknown => self.core.forget_limits(),
            Action::DaemonHostLoaded(host) => self.core.load_daemon_host(host),
            Action::DataPathChanged(path) => self.core.change_data_path(path),
            Action::SecretsLoaded(overview) => self.core.load_secrets(overview),
            Action::SecretsUnknown => self.core.forget_secrets(),
            Action::SignInsLoaded(overview) => self.core.load_sign_ins(overview),
            Action::SignInsUnknown => self.core.forget_sign_ins(),
            Action::RepoHostsLoaded(hosts) => self.core.load_repo_hosts(hosts),
            Action::RepoHostsUnknown => self.core.forget_repo_hosts(),
            Action::ProgramsLoaded(status) => self.core.load_programs(status),
            Action::ProgramsUnknown => self.core.forget_programs(),
            Action::SkillPacksLoaded(packs) => self.core.load_skill_packs(packs),
            Action::SkillPacksPushed(packs) => self.core.take_pushed_skill_packs(packs),
            Action::SkillPacksUnknown => self.core.forget_skill_packs(),
            Action::SkillPacksOlder => self.core.skill_packs_are_older(),
            Action::SkillPacksRefused(sentence) => self.core.refuse_skill_packs(&sentence),
            Action::QueueGroupsLoaded(groups) => self.core.load_queue_groups(groups),
            Action::QueueGroupsUnknown => self.core.forget_queue_groups(),
            Action::QueueGroupsOlder => self.core.queue_groups_are_older(),
            // A feature's own actions go to its own state, by the shell's
            // routes: nothing of it is held here.
            Action::Feature(_) => false,
        };
        if changed {
            self.revision += 1;
        }
        effects
    }
}
