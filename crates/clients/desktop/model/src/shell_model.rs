//! The part of the shell's state that view models read, without the
//! features' own models: the agent list, open tabs, selection, the
//! connection, the intents, the agent defaults, the limits status, the
//! daemon's machine and the path to it, and the daemon's overviews.
//! The shell's `ShellModel` holds it and changes it.

use std::any::Any;
use std::cmp::Reverse;
use std::fmt;

use helmsmith_protocol::agent::{Agent, AgentProgram, Repo};
use helmsmith_protocol::daemon::HostInfo;
use helmsmith_protocol::event::{Event, EventKind};
use helmsmith_protocol::feedback::FeedbackSettings;
use helmsmith_protocol::hosts::RepoHost;
use helmsmith_protocol::ids::{AgentId, IntentId};
use helmsmith_protocol::intent::{AgentDefaults, Intent};
use helmsmith_protocol::limits::LimitsStatus;
use helmsmith_protocol::program::ProgramsStatus;
use helmsmith_protocol::queue::QueueGroups;
use helmsmith_protocol::secrets::SecretsOverview;
use helmsmith_protocol::sign_ins::SignInsOverview;
use helmsmith_protocol::skill_packs::SkillPacks;
use helmsmith_runtime_ssh::PathInUse;

use super::center_tabs::{CenterTab, DocumentId};
use super::connection::Connection;

/// The shell's state that view models read. Holds open agents only.
#[derive(Debug, Default)]
pub struct ShellCore {
    agents: Vec<Agent>,
    repos: Vec<Repo>,
    selected: Option<AgentId>,
    tabs: Vec<CenterTab>,
    active_tab: Option<CenterTab>,
    connection: Connection,
    last_seq: Option<u64>,
    intents: Vec<Intent>,
    /// An `IntentsLoaded` was applied.
    intents_loaded: bool,
    agent_defaults: Option<AgentDefaults>,
    feedback_settings: Option<FeedbackSettings>,
    limits: Option<LimitsStatus>,
    daemon_host: Option<HostInfo>,
    data_path: Option<PathInUse>,
    secrets: Option<SecretsOverview>,
    sign_ins: Option<SignInsOverview>,
    repo_hosts: Option<Vec<RepoHost>>,
    programs: Option<ProgramsStatus>,
    /// The runtime's skill packs, as its daemon holds them.
    skill_packs: Option<SkillPacks>,
    /// The daemon answered that it has no skill packs (it is older).
    skill_packs_older: bool,
    /// The skill packs could not be read, and no read has answered since.
    skill_packs_unknown: bool,
    /// Why the daemon refused the list last pushed, until a push is taken.
    skill_packs_refused: Option<String>,
    /// The queue's groups and caps, as the daemon holds them; empty for a daemon
    /// older than them.
    queue_groups: Option<QueueGroups>,
}

/// The most characters of a refusal kept to show.
const REFUSAL_SHOWN: usize = 200;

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

    pub fn tabs(&self) -> &[CenterTab] {
        &self.tabs
    }

    pub fn active_tab(&self) -> Option<CenterTab> {
        self.active_tab
    }

    /// The agent of the active tab.
    pub fn active_agent(&self) -> Option<AgentId> {
        self.active_tab.map(CenterTab::agent)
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
    /// fails (the shell's `Action::LimitsUnknown`).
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
    /// fails (the shell's `Action::SecretsUnknown`).
    pub fn secrets(&self) -> Option<&SecretsOverview> {
        self.secrets.as_ref()
    }

    /// The queue's groups and caps, while they are known: none for a daemon older than
    /// them, which holds no intent by a group.
    pub fn queue_groups(&self) -> Option<&QueueGroups> {
        self.queue_groups.as_ref()
    }

    /// The runtime's skill packs, while they are known.
    pub fn skill_packs(&self) -> Option<&SkillPacks> {
        self.skill_packs.as_ref()
    }

    /// Whether the daemon is older than skill packs.
    pub fn skill_packs_older(&self) -> bool {
        self.skill_packs_older
    }

    /// Whether the skill packs could not be read, with no read answered
    /// since.
    pub fn skill_packs_unknown(&self) -> bool {
        self.skill_packs_unknown
    }

    /// Why the daemon refused the list last pushed, while no push since was
    /// taken; at most 200 characters.
    pub fn skill_packs_refused(&self) -> Option<&str> {
        self.skill_packs_refused.as_deref()
    }

    /// The daemon's sign-ins overview, once loaded; kept across a reconnect
    /// until the read at the next connect answers, and gone when that read
    /// fails (the shell's `Action::SignInsUnknown`).
    pub fn sign_ins(&self) -> Option<&SignInsOverview> {
        self.sign_ins.as_ref()
    }

    /// Each repository's host, once read; gone when a read fails or is not answered in time
    /// (the shell's `Action::RepoHostsUnknown`). A dropped
    /// connection keeps them until the next read.
    pub fn repo_hosts(&self) -> Option<&[RepoHost]> {
        self.repo_hosts.as_deref()
    }

    /// The daemon's programs status, once loaded; kept across a reconnect
    /// until the read at the next connect answers, and gone when that read
    /// fails (the shell's `Action::ProgramsUnknown`).
    pub fn programs(&self) -> Option<&ProgramsStatus> {
        self.programs.as_ref()
    }
}

/// Work for the view layer after an action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    OpenCenterTab(CenterTab),
    CloseCenterTab(CenterTab),
    FocusCenterTab(CenterTab),
    UpdateTabAccent(AgentId),
}

/// How the shell's actions change the core: one method for each, named for
/// what it does. Each returns whether anything the shell draws changed, and
/// adds the view layer's work to `effects` where it has any.
impl ShellCore {
    /// A snapshot: its open agents and its repositories replace the held
    /// ones, its seq becomes the last one, and the tabs and the selection of
    /// agents it no longer has go.
    pub fn apply_snapshot(
        &mut self,
        agents: Vec<Agent>,
        repos: Vec<Repo>,
        latest_seq: u64,
        effects: &mut Vec<Effect>,
    ) -> bool {
        self.agents = agents
            .into_iter()
            .filter(|a| a.closed_at.is_none())
            .collect();
        self.repos = repos;
        self.last_seq = Some(latest_seq);
        self.drop_missing_tabs(effects);
        self.fix_selection();
        true
    }

    /// The connection as it is now.
    pub fn change_connection(&mut self, connection: Connection) -> bool {
        std::mem::replace(&mut self.connection, connection) != connection
    }

    /// Selects agent `id`, if the model has it.
    pub fn select(&mut self, id: AgentId) -> bool {
        let changed = self.has_agent(id) && self.selected != Some(id);
        if changed {
            self.selected = Some(id);
        }
        changed
    }

    /// Opens agent `id`'s tab, or focuses it if it is open, and selects the
    /// agent; nothing for an agent the model does not have.
    pub fn open_tab(&mut self, id: AgentId, effects: &mut Vec<Effect>) -> bool {
        if self.has_agent(id) {
            self.selected = Some(id);
            let tab = CenterTab::Chat(id);
            if self.tabs.contains(&tab) {
                effects.push(Effect::FocusCenterTab(tab));
            } else {
                self.tabs.push(tab);
                effects.push(Effect::OpenCenterTab(tab));
            }
            self.active_tab = Some(tab);
        }
        self.has_agent(id)
    }

    /// Opens document tab `id` of agent `agent`, or shows it when it is open, and selects
    /// the agent, as the tabs opened it (`Action::DocumentOpened`); nothing for an agent the
    /// model does not have.
    pub fn open_document(
        &mut self,
        agent: AgentId,
        id: DocumentId,
        effects: &mut Vec<Effect>,
    ) -> bool {
        if !self.has_agent(agent) {
            return false;
        }
        self.selected = Some(agent);
        let tab = CenterTab::Document { agent, id };
        if self.tabs.contains(&tab) {
            effects.push(Effect::FocusCenterTab(tab));
        } else {
            self.tabs.push(tab);
            effects.push(Effect::OpenCenterTab(tab));
        }
        self.active_tab = Some(tab);
        true
    }

    /// The agent's open tabs, in tab order.
    pub fn tabs_of(&self, agent: AgentId) -> Vec<CenterTab> {
        self.tabs
            .iter()
            .copied()
            .filter(|tab| tab.agent() == agent)
            .collect()
    }

    /// Opens `CenterTab::Terminal { agent, slot }`, or focuses it when it is open, and selects
    /// the agent; nothing for an agent the model does not have.
    pub fn open_terminal(&mut self, agent: AgentId, slot: u8, effects: &mut Vec<Effect>) -> bool {
        if !self.has_agent(agent) {
            return false;
        }
        self.selected = Some(agent);
        let tab = CenterTab::Terminal { agent, slot };
        if self.tabs.contains(&tab) {
            effects.push(Effect::FocusCenterTab(tab));
        } else {
            self.tabs.push(tab);
            effects.push(Effect::OpenCenterTab(tab));
        }
        self.active_tab = Some(tab);
        true
    }

    /// Adds `repo`, or replaces the repository of its id.
    pub fn upsert_repo(&mut self, repo: Repo) -> bool {
        match self.repos.iter_mut().find(|r| r.id == repo.id) {
            Some(existing) => *existing = repo,
            None => self.repos.push(repo),
        }
        true
    }

    /// Replaces the repository of `repo`'s id; one the model does not have
    /// is not added.
    pub fn update_repo(&mut self, repo: Repo) -> bool {
        match self.repos.iter_mut().find(|r| r.id == repo.id) {
            Some(existing) if *existing != repo => {
                *existing = repo;
                true
            }
            _ => false,
        }
    }

    /// Every intent, as the link lists them at connect: replaces the list.
    pub fn load_intents(&mut self, intents: Vec<Intent>) -> bool {
        let changed = !self.intents_loaded || self.intents != intents;
        self.intents = intents;
        self.intents_loaded = true;
        changed
    }

    /// The agent defaults, as loaded or as a change answers them.
    pub fn load_agent_defaults(&mut self, defaults: AgentDefaults) -> bool {
        let changed = self.agent_defaults.as_ref() != Some(&defaults);
        self.agent_defaults = Some(defaults);
        changed
    }

    /// The feedback settings, as loaded or as a change answers them.
    pub fn load_feedback_settings(&mut self, settings: FeedbackSettings) -> bool {
        let changed = self.feedback_settings.as_ref() != Some(&settings);
        self.feedback_settings = Some(settings);
        changed
    }

    /// Drops the limits status.
    pub fn forget_limits(&mut self) -> bool {
        self.limits.take().is_some()
    }

    /// The machine the daemon runs on, as its health says.
    pub fn load_daemon_host(&mut self, host: Option<HostInfo>) -> bool {
        std::mem::replace(&mut self.daemon_host, host) != self.daemon_host
    }

    /// How the link reaches a daemon on another machine.
    pub fn change_data_path(&mut self, path: Option<PathInUse>) -> bool {
        std::mem::replace(&mut self.data_path, path) != self.data_path
    }

    /// The daemon's secrets overview: replaces the held one.
    pub fn load_secrets(&mut self, overview: SecretsOverview) -> bool {
        let changed = self.secrets.as_ref() != Some(&overview);
        self.secrets = Some(overview);
        changed
    }

    /// Drops the secrets overview.
    pub fn forget_secrets(&mut self) -> bool {
        self.secrets.take().is_some()
    }

    /// The runtime's skill packs as a read gives them: replaces the held
    /// list. A kept refusal stays: the daemon may still hold its old list.
    pub fn load_skill_packs(&mut self, packs: SkillPacks) -> bool {
        let changed = self.skill_packs.as_ref() != Some(&packs)
            || self.skill_packs_older
            || self.skill_packs_unknown;
        self.skill_packs = Some(packs);
        self.skill_packs_older = false;
        self.skill_packs_unknown = false;
        changed
    }

    /// The answer of a push the daemon took: the list, and no refusal.
    pub fn take_pushed_skill_packs(&mut self, packs: SkillPacks) -> bool {
        let refused = self.skill_packs_refused.take().is_some();
        self.load_skill_packs(packs) || refused
    }

    /// The queue's groups and caps as a read gives them.
    pub fn load_queue_groups(&mut self, groups: QueueGroups) -> bool {
        self.queue_groups.replace(groups.clone()) != Some(groups)
    }

    /// Drops the queue's groups, which could not be read.
    pub fn forget_queue_groups(&mut self) -> bool {
        self.queue_groups.take().is_some()
    }

    /// The daemon is older than the queue's groups: it holds none.
    pub fn queue_groups_are_older(&mut self) -> bool {
        self.load_queue_groups(QueueGroups::default())
    }

    /// Drops the skill packs, which could not be read, and keeps that they
    /// could not.
    pub fn forget_skill_packs(&mut self) -> bool {
        let changed = self.skill_packs.take().is_some() || !self.skill_packs_unknown;
        self.skill_packs_unknown = true;
        changed
    }

    /// The daemon is older than skill packs: drops the list.
    pub fn skill_packs_are_older(&mut self) -> bool {
        let changed = self.skill_packs.take().is_some()
            || !self.skill_packs_older
            || self.skill_packs_unknown;
        self.skill_packs_older = true;
        self.skill_packs_unknown = false;
        changed
    }

    /// The daemon refused the list pushed, with `sentence` (cut to 200
    /// characters).
    pub fn refuse_skill_packs(&mut self, sentence: &str) -> bool {
        let kept: String = sentence.chars().take(REFUSAL_SHOWN).collect();
        self.skill_packs_refused.replace(kept.clone()) != Some(kept)
    }

    /// The daemon's sign-ins overview: replaces the held one.
    pub fn load_sign_ins(&mut self, overview: SignInsOverview) -> bool {
        let changed = self.sign_ins.as_ref() != Some(&overview);
        self.sign_ins = Some(overview);
        changed
    }

    /// Drops the sign-ins overview.
    pub fn forget_sign_ins(&mut self) -> bool {
        self.sign_ins.take().is_some()
    }

    /// Each repository's host: replaces the list.
    pub fn load_repo_hosts(&mut self, hosts: Vec<RepoHost>) -> bool {
        let changed = self.repo_hosts.as_deref() != Some(hosts.as_slice());
        self.repo_hosts = Some(hosts);
        changed
    }

    /// Drops the list of repository hosts.
    pub fn forget_repo_hosts(&mut self) -> bool {
        self.repo_hosts.take().is_some()
    }

    /// The daemon's programs status: replaces the held one.
    pub fn load_programs(&mut self, status: ProgramsStatus) -> bool {
        let changed = self.programs.as_ref() != Some(&status);
        self.programs = Some(status);
        changed
    }

    /// Drops the programs status.
    pub fn forget_programs(&mut self) -> bool {
        self.programs.take().is_some()
    }

    /// Takes the model and thinking of an agent the daemon answered a choice
    /// with into the agent of that id held; whether they changed.
    pub fn take_answer(&mut self, answered: Agent) -> bool {
        match self.agents.iter_mut().find(|a| a.id == answered.id) {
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
    pub fn apply_event(&mut self, event: Event, effects: &mut Vec<Effect>) -> bool {
        if self.last_seq.is_some_and(|last| event.seq <= last) {
            return false;
        }
        self.last_seq = Some(event.seq);
        match event.kind {
            EventKind::AgentCreated(agent) | EventKind::AgentUpdated(agent) => {
                if agent.closed_at.is_some() {
                    return self.remove_agent(agent.id, effects);
                }
                let id = agent.id;
                match self.agents.iter_mut().find(|a| a.id == id) {
                    Some(existing) if *existing == agent => false,
                    Some(existing) => {
                        let recolored = existing.color != agent.color;
                        *existing = agent;
                        if recolored && self.tabs.iter().any(|tab| tab.agent() == id) {
                            effects.push(Effect::UpdateTabAccent(id));
                        }
                        true
                    }
                    None => {
                        self.agents.push(agent);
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
            // The skill packs' list and the artifacts are read again by
            // whoever shows them.
            EventKind::SkillPacksUpdated {} | EventKind::ArtifactAdded(_) => false,
            // The link reads the queue's groups again on it.
            EventKind::QueueGroupsUpdated {} => false,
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
            // The routines' events are read again by whoever shows them.
            EventKind::RoutinesChanged {} | EventKind::RoutineRunUpdated(_) => false,
        }
    }

    /// Stores `status` in place of the one the model has; returns whether
    /// it says something else. Its time (`at`) does not count: the daemon
    /// stamps every read with it, so a status read again every 15 seconds
    /// would otherwise always be a change.
    pub fn replace_limits(&mut self, status: LimitsStatus) -> bool {
        let changed = self.limits.as_ref().is_none_or(|old| {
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
        self.limits = Some(status);
        changed
    }

    /// Stores `intent`, or replaces the stored copy unless that one changed
    /// later (a command's answer can land after the event of a later change,
    /// and events replay after a reconnect). Returns whether the stored copy
    /// changed: an identical copy changes nothing.
    pub fn upsert_intent(&mut self, intent: Intent) -> bool {
        match self.intents.iter_mut().find(|i| i.id == intent.id) {
            Some(stored) if stored.updated_at > intent.updated_at || *stored == intent => false,
            Some(stored) => {
                *stored = intent;
                true
            }
            None => {
                self.intents.push(intent);
                true
            }
        }
    }

    /// Closes every tab whose agent is gone (one `CloseCenterTab` each, in tab
    /// order), then, if the active tab was among them, focuses at most one
    /// surviving tab: the nearest before it, else the nearest after.
    fn drop_missing_tabs(&mut self, effects: &mut Vec<Effect>) {
        let old = std::mem::take(&mut self.tabs);
        let old_active = self
            .active_tab
            .and_then(|a| old.iter().position(|t| *t == a));
        let (kept, gone): (Vec<CenterTab>, Vec<CenterTab>) = old
            .iter()
            .copied()
            .partition(|tab| self.has_agent(tab.agent()));
        effects.extend(gone.iter().map(|tab| Effect::CloseCenterTab(*tab)));
        if let Some(at) = old_active {
            if !kept.contains(&old[at]) {
                let survives = |tab: &&CenterTab| kept.contains(tab);
                let next = old[..at]
                    .iter()
                    .rev()
                    .find(survives)
                    .or_else(|| old[at..].iter().find(survives))
                    .copied();
                self.active_tab = next;
                effects.extend(next.map(Effect::FocusCenterTab));
            }
        }
        self.tabs = kept;
    }

    fn has_agent(&self, id: AgentId) -> bool {
        self.agents.iter().any(|a| a.id == id)
    }

    /// Removes agent `id` and every tab of it; returns whether the model had it.
    fn remove_agent(&mut self, id: AgentId, effects: &mut Vec<Effect>) -> bool {
        let had = self.has_agent(id);
        self.agents.retain(|a| a.id != id);
        let tabs: Vec<CenterTab> = self
            .tabs
            .iter()
            .copied()
            .filter(|tab| tab.agent() == id)
            .collect();
        for tab in tabs {
            self.close_tab(tab, effects);
        }
        self.fix_selection();
        had
    }

    fn fix_selection(&mut self) {
        if self.selected.is_some_and(|id| !self.has_agent(id)) {
            self.selected = None;
        }
    }

    /// Closes tab `id` if open; returns whether it was. When it was
    /// active, the tab before it (else the one after) becomes active.
    pub fn close_tab(&mut self, id: CenterTab, effects: &mut Vec<Effect>) -> bool {
        let Some(index) = self.tabs.iter().position(|t| *t == id) else {
            return false;
        };
        self.tabs.remove(index);
        effects.push(Effect::CloseCenterTab(id));
        if self.active_tab == Some(id) {
            let next = self.neighbour(index);
            self.active_tab = next;
            if let Some(next) = next {
                effects.push(Effect::FocusCenterTab(next));
            }
        }
        true
    }

    /// The tab that takes over from a removed one that sat at `index`: the
    /// one before it, else the one after.
    fn neighbour(&self, index: usize) -> Option<CenterTab> {
        index
            .checked_sub(1)
            .and_then(|i| self.tabs.get(i))
            .or_else(|| self.tabs.get(index))
            .copied()
    }

    /// Closes `id`'s tab again after the view layer could not open it, and
    /// puts the active tab and the selection back to `active` and `selected`
    /// as far as they still exist (the shell's `Action::RevertOpen`). The tab
    /// that was active is focused again (one `FocusCenterTab`), else the
    /// neighbour as for a close.
    pub fn revert_open(
        &mut self,
        id: CenterTab,
        active: Option<CenterTab>,
        selected: Option<AgentId>,
        effects: &mut Vec<Effect>,
    ) {
        if let Some(index) = self.tabs.iter().position(|t| *t == id) {
            self.tabs.remove(index);
            effects.push(Effect::CloseCenterTab(id));
            if self.active_tab == Some(id) {
                let back = active.filter(|tab| self.tabs.contains(tab));
                self.active_tab = back.or_else(|| self.neighbour(index));
                effects.extend(self.active_tab.map(Effect::FocusCenterTab));
            }
        }
        self.selected = selected.filter(|agent| self.has_agent(*agent));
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
