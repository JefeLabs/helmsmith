//! GPUI-free shell state: the agent list, open tabs, selection, the
//! connection, the intents, the agent defaults, the limits status, the
//! daemon's machine and the path to it, and the daemon's secrets overview
//! (where each secret and each variable of the agent's environment points,
//! never a value), driven by [`Action`]s. A feature's own actions
//! ([`Action::Feature`]) and state are its own, never this model's.
//! Applying one returns the [`Effect`]s the view layer must carry out. Chat
//! content is not kept here; it belongs to the web tab.

use std::ops::Deref;

use helmsmith_client::remote::PathInUse;
use helmsmith_protocol::agent::{Agent, Repo};
use helmsmith_protocol::daemon::HostInfo;
use helmsmith_protocol::event::{Event, EventKind};
use helmsmith_protocol::feedback::FeedbackSettings;
use helmsmith_protocol::hosts::RepoHost;
use helmsmith_protocol::ids::AgentId;
use helmsmith_protocol::intent::{AgentDefaults, Intent};
use helmsmith_protocol::limits::LimitsStatus;
use helmsmith_protocol::program::ProgramsStatus;
use helmsmith_protocol::secrets::SecretsOverview;
use helmsmith_protocol::sign_ins::SignInsOverview;

pub use crate::desktop_model::connection::Connection;
pub use crate::desktop_model::shell_model::ShellCore;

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
    OpenTab(AgentId),
    CloseTab(AgentId),
    /// The view layer could not carry out `OpenTab(id)`: closes `id`'s tab
    /// again and puts the active tab and the selection back to what they were
    /// before it (`active`, `selected`), as far as they still exist.
    RevertOpen {
        id: AgentId,
        active: Option<AgentId>,
        selected: Option<AgentId>,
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
    /// One of a feature's own actions, which the shell hands to that feature
    /// by its id; the shell's model holds no feature's state.
    Feature(FeatureAction),
}

impl Action {
    /// A feature's own action, as the shell carries it.
    pub fn feature(action: impl Into<FeatureAction>) -> Self {
        Self::Feature(action.into())
    }
}

/// Work for the view layer after an action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    OpenCenterTab(AgentId),
    CloseCenterTab(AgentId),
    FocusCenterTab(AgentId),
    UpdateTabAccent(AgentId),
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
            } => {
                self.core.agents = agents
                    .into_iter()
                    .filter(|a| a.closed_at.is_none())
                    .collect();
                self.core.repos = repos;
                self.core.last_seq = Some(latest_seq);
                self.drop_missing_tabs(&mut effects);
                self.fix_selection();
                true
            }
            Action::Event(event) => self.apply_event(event, &mut effects),
            Action::AgentAnswered(answered) => self.take_answer(answered),
            Action::ConnectionChanged(connection) => {
                std::mem::replace(&mut self.core.connection, connection) != connection
            }
            Action::SelectAgent(id) => {
                let changed = self.has_agent(id) && self.core.selected != Some(id);
                if changed {
                    self.core.selected = Some(id);
                }
                changed
            }
            Action::OpenTab(id) => {
                if self.has_agent(id) {
                    self.core.selected = Some(id);
                    if self.core.tabs.contains(&id) {
                        effects.push(Effect::FocusCenterTab(id));
                    } else {
                        self.core.tabs.push(id);
                        effects.push(Effect::OpenCenterTab(id));
                    }
                    self.core.active_tab = Some(id);
                }
                self.has_agent(id)
            }
            Action::CloseTab(id) => self.close_tab(id, &mut effects),
            Action::RevertOpen {
                id,
                active,
                selected,
            } => {
                self.revert_open(id, active, selected, &mut effects);
                true
            }
            Action::RepoAdded(repo) => {
                match self.core.repos.iter_mut().find(|r| r.id == repo.id) {
                    Some(existing) => *existing = repo,
                    None => self.core.repos.push(repo),
                }
                true
            }
            Action::RepoUpdated(repo) => match self.core.repos.iter_mut().find(|r| r.id == repo.id)
            {
                Some(existing) if *existing != repo => {
                    *existing = repo;
                    true
                }
                _ => false,
            },
            Action::IntentsLoaded(intents) => {
                let changed = !self.core.intents_loaded || self.core.intents != intents;
                self.core.intents = intents;
                self.core.intents_loaded = true;
                changed
            }
            Action::IntentUpserted(intent) => self.upsert_intent(intent),
            Action::AgentDefaultsLoaded(defaults) => {
                let changed = self.core.agent_defaults.as_ref() != Some(&defaults);
                self.core.agent_defaults = Some(defaults);
                changed
            }
            Action::FeedbackSettingsLoaded(settings) => {
                let changed = self.core.feedback_settings.as_ref() != Some(&settings);
                self.core.feedback_settings = Some(settings);
                changed
            }
            Action::LimitsLoaded(status) => self.replace_limits(status),
            Action::LimitsUnknown => self.core.limits.take().is_some(),
            Action::DaemonHostLoaded(host) => {
                std::mem::replace(&mut self.core.daemon_host, host) != self.core.daemon_host
            }
            Action::DataPathChanged(path) => {
                std::mem::replace(&mut self.core.data_path, path) != self.core.data_path
            }
            Action::SecretsLoaded(overview) => {
                let changed = self.core.secrets.as_ref() != Some(&overview);
                self.core.secrets = Some(overview);
                changed
            }
            Action::SecretsUnknown => self.core.secrets.take().is_some(),
            Action::SignInsLoaded(overview) => {
                let changed = self.core.sign_ins.as_ref() != Some(&overview);
                self.core.sign_ins = Some(overview);
                changed
            }
            Action::SignInsUnknown => self.core.sign_ins.take().is_some(),
            Action::RepoHostsLoaded(hosts) => {
                let changed = self.core.repo_hosts.as_deref() != Some(hosts.as_slice());
                self.core.repo_hosts = Some(hosts);
                changed
            }
            Action::RepoHostsUnknown => self.core.repo_hosts.take().is_some(),
            Action::ProgramsLoaded(status) => {
                let changed = self.core.programs.as_ref() != Some(&status);
                self.core.programs = Some(status);
                changed
            }
            Action::ProgramsUnknown => self.core.programs.take().is_some(),
            // A feature's own actions go to its own state, by the shell's
            // routes: nothing of it is held here.
            Action::Feature(_) => false,
        };
        if changed {
            self.revision += 1;
        }
        effects
    }

    /// Takes the model and thinking of an agent the daemon answered a choice
    /// with into the agent of that id held; whether they changed.
    fn take_answer(&mut self, answered: Agent) -> bool {
        match self.core.agents.iter_mut().find(|a| a.id == answered.id) {
            Some(held) if held.model != answered.model || held.effort != answered.effort => {
                held.model = answered.model;
                held.effort = answered.effort;
                true
            }
            _ => false,
        }
    }

    /// Applies one daemon event; returns whether anything the shell draws
    /// changed.
    fn apply_event(&mut self, event: Event, effects: &mut Vec<Effect>) -> bool {
        if self.core.last_seq.is_some_and(|last| event.seq <= last) {
            return false;
        }
        self.core.last_seq = Some(event.seq);
        match event.kind {
            EventKind::AgentCreated(agent) | EventKind::AgentUpdated(agent) => {
                if agent.closed_at.is_some() {
                    return self.remove_agent(agent.id, effects);
                }
                let id = agent.id;
                match self.core.agents.iter_mut().find(|a| a.id == id) {
                    Some(existing) if *existing == agent => false,
                    Some(existing) => {
                        let recolored = existing.color != agent.color;
                        *existing = agent;
                        if recolored && self.core.tabs.contains(&id) {
                            effects.push(Effect::UpdateTabAccent(id));
                        }
                        true
                    }
                    None => {
                        self.core.agents.push(agent);
                        true
                    }
                }
            }
            EventKind::AgentClosed { agent_id } => self.remove_agent(agent_id, effects),
            EventKind::IntentCreated(intent) | EventKind::IntentUpdated(intent) => {
                self.upsert_intent(intent)
            }
            EventKind::LimitsUpdated(status) => self.replace_limits(status),
            // Chat content belongs to the chats domain, which takes it from the agents domain.
            EventKind::MessageAppended(_)
            | EventKind::MessageUpdated(_)
            | EventKind::TurnDelta { .. }
            | EventKind::SecretsUpdated {} => false,
            // The link reads the sign-in overview again on `sign_ins_updated`
            // and the programs status on `programs_updated`.
            EventKind::ProgramsUpdated {} | EventKind::SignInsUpdated {} => false,
            // The plugins', the runs', the monitors' and the operations'
            // events are their features' own.
            EventKind::PluginUpdated(_)
            | EventKind::ResourceSynced { .. }
            | EventKind::ActionRunUpdated(_)
            | EventKind::PromptOperationsUpdated {}
            | EventKind::OperationCallUpdated(_)
            | EventKind::AlertRaised(_)
            | EventKind::AlertRecovered(_)
            | EventKind::MonitorUpdated(_) => false,
            // The flows' events are the Flows pane's own.
            EventKind::FlowsChanged {} | EventKind::FlowRunUpdated { .. } => false,
        }
    }

    /// Stores `status` in place of the one the model has; returns whether
    /// it says something else. Its time (`at`) does not count: the daemon
    /// stamps every read with it, so a status read again every 15 seconds
    /// would otherwise always be a change.
    fn replace_limits(&mut self, status: LimitsStatus) -> bool {
        let changed = self.core.limits.as_ref().is_none_or(|old| {
            // Every member is named: one added later must be decided here.
            let LimitsStatus {
                at: _,
                machine,
                usage,
                plan,
                holds,
                plan_notes,
            } = old;
            *machine != status.machine
                || *usage != status.usage
                || *plan != status.plan
                || *holds != status.holds
                || *plan_notes != status.plan_notes
        });
        self.core.limits = Some(status);
        changed
    }

    /// Stores `intent`, or replaces the stored copy unless that one changed
    /// later (a command's answer can land after the event of a later change,
    /// and events replay after a reconnect). Returns whether the stored copy
    /// changed: an identical copy changes nothing.
    fn upsert_intent(&mut self, intent: Intent) -> bool {
        match self.core.intents.iter_mut().find(|i| i.id == intent.id) {
            Some(stored) if stored.updated_at > intent.updated_at || *stored == intent => false,
            Some(stored) => {
                *stored = intent;
                true
            }
            None => {
                self.core.intents.push(intent);
                true
            }
        }
    }

    /// Closes every tab whose agent is gone (one `CloseCenterTab` each, in tab
    /// order), then, if the active tab was among them, focuses at most one
    /// surviving tab: the nearest before it, else the nearest after.
    fn drop_missing_tabs(&mut self, effects: &mut Vec<Effect>) {
        let old = std::mem::take(&mut self.core.tabs);
        let old_active = self
            .core
            .active_tab
            .and_then(|a| old.iter().position(|t| *t == a));
        let (kept, gone): (Vec<AgentId>, Vec<AgentId>) =
            old.iter().copied().partition(|id| self.has_agent(*id));
        effects.extend(gone.iter().map(|id| Effect::CloseCenterTab(*id)));
        if let Some(at) = old_active {
            if !kept.contains(&old[at]) {
                let survives = |id: &&AgentId| kept.contains(id);
                let next = old[..at]
                    .iter()
                    .rev()
                    .find(survives)
                    .or_else(|| old[at..].iter().find(survives))
                    .copied();
                self.core.active_tab = next;
                effects.extend(next.map(Effect::FocusCenterTab));
            }
        }
        self.core.tabs = kept;
    }

    fn has_agent(&self, id: AgentId) -> bool {
        self.core.agents.iter().any(|a| a.id == id)
    }

    /// Removes agent `id` and its tab; returns whether the model had it.
    fn remove_agent(&mut self, id: AgentId, effects: &mut Vec<Effect>) -> bool {
        let had = self.has_agent(id);
        self.core.agents.retain(|a| a.id != id);
        self.close_tab(id, effects);
        self.fix_selection();
        had
    }

    fn fix_selection(&mut self) {
        if self.core.selected.is_some_and(|id| !self.has_agent(id)) {
            self.core.selected = None;
        }
    }

    /// Closes `id`'s tab if open; returns whether it was. When it was
    /// active, the tab before it (else the one after) becomes active.
    fn close_tab(&mut self, id: AgentId, effects: &mut Vec<Effect>) -> bool {
        let Some(index) = self.core.tabs.iter().position(|t| *t == id) else {
            return false;
        };
        self.core.tabs.remove(index);
        effects.push(Effect::CloseCenterTab(id));
        if self.core.active_tab == Some(id) {
            let next = self.neighbour(index);
            self.core.active_tab = next;
            if let Some(next) = next {
                effects.push(Effect::FocusCenterTab(next));
            }
        }
        true
    }

    /// The tab that takes over from a removed one that sat at `index`: the
    /// one before it, else the one after.
    fn neighbour(&self, index: usize) -> Option<AgentId> {
        index
            .checked_sub(1)
            .and_then(|i| self.core.tabs.get(i))
            .or_else(|| self.core.tabs.get(index))
            .copied()
    }

    /// See [`Action::RevertOpen`]. The tab that was active is focused again
    /// (one `FocusCenterTab`), else the neighbour as for a close.
    fn revert_open(
        &mut self,
        id: AgentId,
        active: Option<AgentId>,
        selected: Option<AgentId>,
        effects: &mut Vec<Effect>,
    ) {
        if let Some(index) = self.core.tabs.iter().position(|t| *t == id) {
            self.core.tabs.remove(index);
            effects.push(Effect::CloseCenterTab(id));
            if self.core.active_tab == Some(id) {
                let back = active.filter(|tab| self.core.tabs.contains(tab));
                self.core.active_tab = back.or_else(|| self.neighbour(index));
                effects.extend(self.core.active_tab.map(Effect::FocusCenterTab));
            }
        }
        self.core.selected = selected.filter(|agent| self.has_agent(*agent));
    }
}
