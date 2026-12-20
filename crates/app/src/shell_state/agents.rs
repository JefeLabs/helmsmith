//! The open agents, their repositories and the runtime's agent defaults:
//! [`WorkspaceAgentsState`]. It tells the shell's tabs ([`TabsState`]) of
//! the agents a tab may show, in the step of its own action that changed
//! them.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::{App, AppContext as _, Context, Entity, EventEmitter, WeakEntity};
use helmsmith_protocol::agent::{Agent, AgentProgram, AgentState, ChatMessage, Repo};
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::ids::{AgentId, IntentId, RepoId};
use helmsmith_protocol::intent::{AgentDefaults, Intent};
use helmsmith_protocol::limits::LimitsStatus;
use helmsmith_protocol::program::ProgramsStatus;

use crate::agent_tools_vm::turn_ended;
use crate::app_state::AppStateKey;
use crate::model::{Action, ShellModel};
use crate::registry::{ActionTaker, EventSubscriber, Read, ViewWatch};
use crate::shell::Shell;
use crate::views::center::CenterPanel;

use super::domains::AppStateHolder;
use super::tabs::TabsState;
use super::{ShellServices, StateParts};

/// Events emitted by [`WorkspaceAgentsState`].
#[derive(Debug, Clone, PartialEq)]
pub enum WorkspaceAgentsEvent {
    /// A message an agent stored, as its event brought it: the chats domain
    /// takes it.
    MessageAppended(ChatMessage),
    /// A snapshot from the daemon replaced the agents and repositories.
    SnapshotApplied,
}

pub struct WorkspaceAgentsState {
    agents: Vec<Agent>,
    /// The runtime's agent defaults, once read.
    agent_defaults: Option<AgentDefaults>,
    /// How many of each agent's turns ended while the app watched ([`turn_ended`]).
    turns_ended: HashMap<AgentId, u64>,
    repos: Vec<Repo>,
    app_state: Rc<RefCell<AppStateHolder>>,
    /// The shell's tabs, told of the agents a tab may show.
    tabs: WeakEntity<TabsState>,
}

impl EventEmitter<WorkspaceAgentsEvent> for WorkspaceAgentsState {}

impl WorkspaceAgentsState {
    pub(crate) fn new(app_state: Rc<RefCell<AppStateHolder>>) -> Self {
        Self {
            agents: Vec::new(),
            agent_defaults: None,
            turns_ended: HashMap::new(),
            repos: Vec::new(),
            app_state,
            tabs: WeakEntity::new_invalid(),
        }
    }

    /// Wires the state to the shell's tabs, which it tells of the agents a
    /// tab may show.
    pub(crate) fn wire(&mut self, tabs: WeakEntity<TabsState>) {
        self.tabs = tabs;
    }

    /// The agents in the order the person gave the list: those the saved order names, in its
    /// order, then the rest by when they were created. An agent the order names twice comes
    /// where it is first named; an id of no present agent is passed over.
    pub fn agents(&self) -> Vec<&Agent> {
        let mut rest: Vec<&Agent> = self.agents.iter().collect();
        rest.sort_by_key(|a| (a.created_at, a.id.0));
        let holder = self.app_state.borrow();
        let Some(order) = &holder.state().agent_order else {
            return rest;
        };
        let mut agents = Vec::with_capacity(rest.len());
        for id in order {
            if let Some(at) = rest.iter().position(|a| a.id == *id) {
                agents.push(rest.remove(at));
            }
        }
        agents.extend(rest);
        agents
    }

    /// Moves `agent` to place `to` of the list (the last place at most), and saves the whole
    /// list as it then is, so an agent that has closed leaves the saved order. Nothing changes
    /// when the agent is not in the list or is already there. Only a move writes the order: a
    /// snapshot never does, since the list is empty before the first one.
    pub fn move_agent(&mut self, agent: AgentId, to: usize, cx: &mut Context<Self>) {
        let mut order: Vec<AgentId> = self.agents().into_iter().map(|a| a.id).collect();
        let Some(from) = order.iter().position(|id| *id == agent) else {
            return;
        };
        let to = to.min(order.len() - 1);
        if from == to {
            return;
        }
        order.remove(from);
        order.insert(to, agent);
        tracing::debug!(%agent, from, to, "agent moved in the list");
        {
            let mut holder = self.app_state.borrow_mut();
            holder.change(AppStateKey::AgentOrder, |state| {
                state.agent_order = Some(order)
            });
        }
        cx.notify();
    }

    pub fn agent(&self, id: AgentId) -> Option<&Agent> {
        self.agents.iter().find(|a| a.id == id)
    }

    pub fn has_agent(&self, id: AgentId) -> bool {
        self.agents.iter().any(|a| a.id == id)
    }

    pub fn repos(&self) -> &[Repo] {
        &self.repos
    }

    /// The open agents, in the order the daemon gave them: for a reader to
    /// whom the list's order means nothing.
    pub fn open_agents(&self) -> &[Agent] {
        &self.agents
    }

    pub fn agent_defaults(&self) -> Option<&AgentDefaults> {
        self.agent_defaults.as_ref()
    }

    /// [`ShellCore::default_program`](crate::desktop_model::shell_model::ShellCore::default_program)
    /// for this slice.
    pub fn default_program(&self) -> AgentProgram {
        self.agent_defaults()
            .map(|defaults| defaults.program)
            .unwrap_or_default()
    }

    /// How many of `agent`'s turns the app has seen end: its state left `Working` or
    /// `Quiet` ([`turn_ended`]). Counted as each change arrives, so a turn's end told
    /// together with the next turn's start still moves it.
    pub fn turns_ended(&self, agent: AgentId) -> u64 {
        self.turns_ended.get(&agent).copied().unwrap_or(0)
    }

    /// Counts a turn of `agent`'s ended when its state goes from `before` to `after`.
    fn count_turn(&mut self, agent: AgentId, before: AgentState, after: AgentState) {
        if turn_ended(before, after) {
            *self.turns_ended.entry(agent).or_insert(0) += 1;
        }
    }

    /// Counts the turns that ended between the agents held and `agents`, the whole list
    /// told again (a turn may end while the link is away), and forgets the agents gone.
    fn count_snapshot_turns(&mut self, agents: &[Agent]) {
        for agent in agents {
            if let Some(before) = self.agent(agent.id).map(|a| a.state) {
                self.count_turn(agent.id, before, agent.state);
            }
        }
        self.turns_ended
            .retain(|id, _| agents.iter().any(|a| a.id == *id));
    }

    pub fn last_repo_id(&self) -> Option<RepoId> {
        self.app_state.borrow().state().last_repo_id
    }

    pub fn set_last_repo_id(&mut self, id: RepoId) {
        let mut holder = self.app_state.borrow_mut();
        if holder.state().last_repo_id == Some(id) {
            return;
        }
        holder.change(AppStateKey::LastRepoId, |state| {
            state.last_repo_id = Some(id)
        });
    }

    /// The repository last chosen in New agent's menu on this runtime.
    pub fn last_agent_repo_id(&self) -> Option<RepoId> {
        self.app_state.borrow().state().last_agent_repo_id
    }

    /// Remembers `id` and saves `AppStateKey::LastAgentRepoId` alone, as `set_last_repo_id` does its key.
    pub fn set_last_agent_repo_id(&mut self, id: RepoId) {
        let mut holder = self.app_state.borrow_mut();
        if holder.state().last_agent_repo_id == Some(id) {
            return;
        }
        holder.change(AppStateKey::LastAgentRepoId, |state| {
            state.last_agent_repo_id = Some(id);
        });
    }

    pub(crate) fn apply_action(&mut self, action: Action, cx: &mut Context<Self>) -> bool {
        match action {
            Action::AgentDefaultsLoaded(defaults) => {
                let changed = self.agent_defaults.as_ref() != Some(&defaults);
                self.agent_defaults = Some(defaults);
                changed
            }
            Action::Snapshot { agents, repos, .. } => {
                let agents: Vec<Agent> = agents
                    .into_iter()
                    .filter(|a| a.closed_at.is_none())
                    .collect();
                self.count_snapshot_turns(&agents);
                self.agents = agents;
                self.repos = repos;
                let held: Vec<AgentId> = self.agents.iter().map(|a| a.id).collect();
                let _ = self.tabs.update(cx, |tabs, cx| {
                    tabs.agents_replaced(&|id| held.contains(&id), cx);
                });
                cx.emit(WorkspaceAgentsEvent::SnapshotApplied);
                true
            }
            Action::RepoAdded(repo) => {
                match self.repos.iter_mut().find(|r| r.id == repo.id) {
                    Some(existing) => *existing = repo,
                    None => self.repos.push(repo),
                }
                true
            }
            Action::RepoUpdated(repo) => match self.repos.iter_mut().find(|r| r.id == repo.id) {
                Some(existing) if *existing != repo => {
                    *existing = repo;
                    true
                }
                _ => false,
            },
            // Only the answer's model and thinking are taken: the rest may be older than an event that came first.
            Action::AgentAnswered(answered) => match self.agent(answered.id) {
                Some(held) => {
                    let agent = Agent {
                        model: answered.model,
                        effort: answered.effort,
                        ..held.clone()
                    };
                    self.agent_updated(agent, cx)
                }
                None => false,
            },
            Action::Event(event) => match event.kind {
                EventKind::AgentCreated(agent) => {
                    if agent.closed_at.is_some() {
                        self.remove_agent(agent.id, cx)
                    } else if !self.agents.iter().any(|a| a.id == agent.id) {
                        self.agents.push(agent);
                        true
                    } else {
                        false
                    }
                }
                EventKind::AgentUpdated(agent) => self.agent_updated(agent, cx),
                EventKind::MessageAppended(msg) => {
                    cx.emit(WorkspaceAgentsEvent::MessageAppended(msg.clone()));
                    let _ = self.tabs.update(cx, |tabs, _| tabs.message_appended(msg));
                    false
                }
                EventKind::AgentClosed { agent_id } => self.remove_agent(agent_id, cx),
                _ => false,
            },
            _ => false,
        }
    }

    /// An agent as the daemon sent it: a closed one leaves, and an open one is told to its tab and replaces the
    /// copy held (or is added). Whether what is held changed.
    fn agent_updated(&mut self, agent: Agent, cx: &mut Context<Self>) -> bool {
        if agent.closed_at.is_some() {
            return self.remove_agent(agent.id, cx);
        }
        let id = agent.id;
        if let Some(before) = self.agent(id).map(|a| a.state) {
            self.count_turn(id, before, agent.state);
        }
        let recolored = self
            .agent(id)
            .is_some_and(|existing| *existing != agent && existing.color != agent.color);
        let _ = self
            .tabs
            .update(cx, |tabs, cx| tabs.agent_updated(&agent, recolored, cx));
        match self.agents.iter_mut().find(|a| a.id == id) {
            Some(existing) if *existing == agent => false,
            Some(existing) => {
                *existing = agent;
                true
            }
            None => {
                self.agents.push(agent);
                true
            }
        }
    }

    fn remove_agent(&mut self, id: AgentId, cx: &mut Context<Self>) -> bool {
        let had = self.has_agent(id);
        self.agents.retain(|a| a.id != id);
        self.turns_ended.remove(&id);
        let _ = self.tabs.update(cx, |tabs, cx| tabs.agent_removed(id, cx));
        had
    }

    pub(crate) fn seed_from_model(&mut self, model: &ShellModel) {
        self.agents = model.agents().into_iter().cloned().collect();
        self.agent_defaults = model.agent_defaults().cloned();
        self.repos = model.repos().to_vec();
    }
}

/// The agents' subscriber to the daemon's events: an agent created, updated
/// or closed, and a message an agent stored (passed on to the chats).
pub fn event_subscriber(agents: &Entity<WorkspaceAgentsState>) -> EventSubscriber {
    let (apply, notify) = (agents.downgrade(), agents.downgrade());
    EventSubscriber {
        owner: agents.entity_id(),
        apply: Box::new(move |event, cx| {
            let ours = matches!(
                event.kind,
                EventKind::AgentCreated(_)
                    | EventKind::AgentUpdated(_)
                    | EventKind::AgentClosed { .. }
                    | EventKind::MessageAppended(_)
            );
            ours && apply
                .update(cx, |agents, cx| {
                    agents.apply_action(Action::Event(event.clone()), cx)
                })
                .unwrap_or(false)
        }),
        notify: Box::new(move |cx| {
            let _ = notify.update(cx, |_, cx| cx.notify());
        }),
    }
}

/// The open agents, their repositories, the runtime's agent defaults, their tabs and the selection as a shell's services hold them.
pub trait AgentsOf {
    /// The state.
    fn agents(&self) -> Entity<WorkspaceAgentsState>;
}

impl AgentsOf for ShellServices {
    fn agents(&self) -> Entity<WorkspaceAgentsState> {
        self.state::<WorkspaceAgentsState>()
    }
}

/// What the agents' views read of the other features' states: the intents and
/// whether they are loaded, the runtime's programs status and its limits
/// status. The composition root provides it as a part of the shell's
/// services ([`view_reads`]), so the views keep their constructors.
#[derive(Clone)]
pub struct AgentViewReads {
    pub intents: Read<[Intent]>,
    pub intents_loaded: IntentsLoaded,
    pub programs: Read<ProgramsStatus>,
    pub limits: Read<LimitsStatus>,
}

/// Whether the intents are loaded, as the app holds them now.
pub type IntentsLoaded = Rc<dyn Fn(&App) -> bool>;

impl AgentViewReads {
    /// The intent `id`, as the app holds it now.
    pub fn intent<'a>(&self, id: IntentId, cx: &'a App) -> Option<&'a Intent> {
        self.intents.get(cx)?.iter().find(|intent| intent.id == id)
    }

    /// Whether the intents are loaded.
    pub fn intents_loaded(&self, cx: &App) -> bool {
        (self.intents_loaded)(cx)
    }
}

/// The agents' views' reads the composition root provided `services`; a
/// missing one is the mistake [`ShellServices::expect_part`] reports.
pub fn view_reads(services: &ShellServices) -> Option<AgentViewReads> {
    services.expect_part::<AgentViewReads>()
}

/// What the agents watch for the shell: it is drawn anew on every change
/// of the agents.
pub fn shell_watch() -> ViewWatch<Shell> {
    Box::new(|services, _, cx| vec![cx.observe(&services.agents(), |_, _, cx| cx.notify())])
}

/// What the agents watch for the center: its tabs' area follows every
/// change of the agents, and the saved arrangement of the tabs comes back
/// after the first snapshot, once connected.
pub fn center_watch() -> ViewWatch<CenterPanel> {
    Box::new(|services, window, cx| {
        let agents = services.agents();
        vec![
            cx.observe_in(&agents, window, |center, _, window, cx| {
                center.follow_tabs(window, cx);
            }),
            cx.subscribe_in(&agents, window, |center, _, event, window, cx| {
                if *event == WorkspaceAgentsEvent::SnapshotApplied {
                    center.snapshot_applied(window, cx);
                }
            }),
        ]
    })
}

/// The agents' taker of the shell's own actions: a snapshot, an agent
/// answered, a repository added or updated, and the agent defaults.
pub fn action_taker(state: &Entity<WorkspaceAgentsState>) -> ActionTaker {
    let (take, notify) = (state.downgrade(), state.downgrade());
    ActionTaker {
        owner: state.entity_id(),
        owns: |action| {
            matches!(
                action,
                Action::Snapshot { .. }
                    | Action::AgentAnswered(_)
                    | Action::RepoAdded(_)
                    | Action::RepoUpdated(_)
                    | Action::AgentDefaultsLoaded(_)
            )
        },
        take: Box::new(move |action, cx| {
            take.update(cx, |agents, cx| agents.apply_action(action, cx))
                .unwrap_or(false)
        }),
        notify: Box::new(move |cx| {
            let _ = notify.update(cx, |_, cx| cx.notify());
        }),
    }
}

/// Makes the agents' state of a shell's state, wires it to the shell's
/// tabs (which it gives the reader of the agents they show), seeds it from
/// the model and provides it.
pub fn provide(parts: &StateParts<'_>, cx: &mut App) {
    let agents = cx.new(|_| WorkspaceAgentsState::new(parts.app_state().clone()));
    agents.update(cx, |agents, _| agents.wire(parts.tabs().downgrade()));
    agents.update(cx, |agents, _| agents.seed_from_model(parts.model()));
    let read = agents.downgrade();
    parts.tabs().update(cx, |tabs, _| {
        tabs.set_agents(Rc::new(move |id, cx| {
            read.upgrade()
                .and_then(|agents| agents.read(cx).agent(id).cloned())
        }));
    });
    parts.parts().provide(agents);
}
