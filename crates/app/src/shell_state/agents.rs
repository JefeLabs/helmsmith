//! The open agents, their repositories, the runtime's agent defaults, their
//! tabs in the center and the selection: [`WorkspaceAgentsState`].

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

use gpui_kit::{App, AppContext as _, Context, Entity, EventEmitter, WeakEntity};
use helmsmith_center_host::{validated_origin, CenterTabHost, PixelRect, TabEvent, TabId};
use helmsmith_protocol::agent::{Agent, AgentProgram, AgentState, ChatMessage, Repo};
use helmsmith_protocol::daemon::DaemonToken;
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::ids::{AgentId, RepoId};
use helmsmith_protocol::intent::AgentDefaults;
use helmsmith_theme::state::ThemeState;
use raw_window_handle::HasWindowHandle;

use crate::agent_tools_vm::turn_ended;
use crate::app_state::AppStateKey;
use crate::model::{Action, Effect, ShellModel};
use crate::registry::{ActionTaker, EventSubscriber};
use crate::tabs::{PlaceholderHost, TabError, TabManager, DEFAULT_PAGE_ORIGIN};
use crate::view_models::{tab_error_text, StatusMessage, OPEN_CHAT_FAILED};

use super::domains::{AppStateHolder, ChromeState, ConnectionState, SharedHooks};
use super::facade::ShellState;
use super::tabs::{TabsCopy, TabsState};
use super::{CenterBoundsListener, ShellEvent, ShellServices, StateParts};

#[derive(Debug, Clone, Copy)]
struct PendingOpen {
    id: AgentId,
    active: Option<AgentId>,
    selected: Option<AgentId>,
}

/// Events emitted by [`WorkspaceAgentsState`].
#[derive(Debug, Clone, PartialEq)]
pub enum WorkspaceAgentsEvent {
    TabOpenFailed(String),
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
    selected: Option<AgentId>,
    tabs_list: Vec<AgentId>,
    active_tab: Option<AgentId>,
    effects: VecDeque<Effect>,
    pub(super) tabs: TabManager<Box<dyn CenterTabHost>>,
    opening: Option<PendingOpen>,
    center_rect: Option<PixelRect>,
    center_listener: Option<CenterBoundsListener>,
    app_state: Rc<RefCell<AppStateHolder>>,
    hooks: Rc<SharedHooks>,
    connection: WeakEntity<ConnectionState>,
    chrome: WeakEntity<ChromeState>,
    compat: Option<WeakEntity<ShellState>>,
    compat_actions: Vec<Action>,
    /// The shell's copy of the tabs, kept up to date after each change.
    tabs_copy: WeakEntity<TabsState>,
}

impl EventEmitter<WorkspaceAgentsEvent> for WorkspaceAgentsState {}

impl WorkspaceAgentsState {
    pub(crate) fn new(
        theme_state: ThemeState,
        app_state: Rc<RefCell<AppStateHolder>>,
        hooks: Rc<SharedHooks>,
    ) -> Self {
        let tabs = TabManager::new(
            Box::new(PlaceholderHost) as Box<dyn CenterTabHost>,
            DEFAULT_PAGE_ORIGIN.to_owned(),
            theme_state,
        );
        Self {
            agents: Vec::new(),
            agent_defaults: None,
            turns_ended: HashMap::new(),
            repos: Vec::new(),
            selected: None,
            tabs_list: Vec::new(),
            active_tab: None,
            effects: VecDeque::new(),
            tabs,
            opening: None,
            center_rect: None,
            center_listener: None,
            app_state,
            hooks,
            connection: WeakEntity::new_invalid(),
            chrome: WeakEntity::new_invalid(),
            compat: None,
            compat_actions: Vec::new(),
            tabs_copy: WeakEntity::new_invalid(),
        }
    }

    pub(crate) fn take_compat_actions(&mut self) -> Vec<Action> {
        std::mem::take(&mut self.compat_actions)
    }

    pub(crate) fn wire(
        &mut self,
        connection: WeakEntity<ConnectionState>,
        chrome: WeakEntity<ChromeState>,
        compat: WeakEntity<ShellState>,
        tabs_copy: WeakEntity<TabsState>,
    ) {
        self.connection = connection;
        self.chrome = chrome;
        self.compat = Some(compat);
        self.tabs_copy = tabs_copy;
    }

    /// Hands the shell's tabs a copy of what they now are.
    pub(crate) fn send_tabs_copy(&self, cx: &mut Context<Self>) {
        let copy = TabsCopy {
            selected: self.selected,
            tabs: self.tabs_list.clone(),
            active: self.active_tab,
            tab_ids: self.tab_ids_snapshot(),
            center_rect: self.center_rect,
        };
        let _ = self
            .tabs_copy
            .update(cx, |tabs, cx| tabs.take_copy(copy, cx));
    }

    /// The agents in the order the person gave the list: those the saved order names, in its
    /// order, then the rest by when they were created. An agent the order names twice comes
    /// where it is first named; an id of no present agent is passed over.
    pub fn agents(&self) -> Vec<&Agent> {
        let mut rest: Vec<&Agent> = self.agents.iter().collect();
        rest.sort_by_key(|a| (a.created_at, a.id.0));
        let holder = self.app_state.borrow();
        let Some(order) = &holder.state.agent_order else {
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
            holder.state.agent_order = Some(order);
            holder.save(AppStateKey::AgentOrder);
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

    pub fn selected(&self) -> Option<AgentId> {
        self.selected
    }

    pub fn tabs(&self) -> &[AgentId] {
        &self.tabs_list
    }

    /// The active agent: the shown tab of the group of tabs the person last used. The agent
    /// bar's actions, ⌘W, the tab cycling and the rail's agent tools act on it.
    pub fn active_agent(&self) -> Option<AgentId> {
        self.active_tab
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

    pub fn tab_id(&self, agent: AgentId) -> Option<TabId> {
        self.tabs.tab_id(agent)
    }

    pub fn center_rect(&self) -> Option<PixelRect> {
        self.center_rect
    }

    pub fn last_repo_id(&self) -> Option<RepoId> {
        self.app_state.borrow().state.last_repo_id
    }

    pub fn set_last_repo_id(&mut self, id: RepoId) {
        let mut holder = self.app_state.borrow_mut();
        if holder.state.last_repo_id == Some(id) {
            return;
        }
        holder.state.last_repo_id = Some(id);
        holder.save(AppStateKey::LastRepoId);
    }

    /// The repository last chosen in New agent's menu on this runtime.
    pub fn last_agent_repo_id(&self) -> Option<RepoId> {
        self.app_state.borrow().state.last_agent_repo_id
    }

    /// Remembers `id` and saves `AppStateKey::LastAgentRepoId` alone, as `set_last_repo_id` does its key.
    pub fn set_last_agent_repo_id(&mut self, id: RepoId) {
        let mut holder = self.app_state.borrow_mut();
        if holder.state.last_agent_repo_id == Some(id) {
            return;
        }
        holder.state.last_agent_repo_id = Some(id);
        holder.save(AppStateKey::LastAgentRepoId);
    }

    /// How this runtime's tabs were arranged when last saved, as the tabs' area saved it.
    pub fn tab_layout(&self) -> Option<serde_json::Value> {
        self.app_state.borrow().state.tab_layout.clone()
    }

    /// Keeps `layout` as this runtime's arrangement of tabs, and saves it when it changed.
    pub fn set_tab_layout(&mut self, layout: serde_json::Value) {
        let mut holder = self.app_state.borrow_mut();
        if holder.state.tab_layout.as_ref() == Some(&layout) {
            return;
        }
        holder.state.tab_layout = Some(layout);
        holder.save(AppStateKey::TabLayout);
    }

    pub fn set_center_bounds_listener(
        &mut self,
        listener: impl Fn(PixelRect, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) {
        let listener: CenterBoundsListener = Rc::new(listener);
        if let Some(rect) = self.center_rect {
            let first = listener.clone();
            cx.defer(move |cx| first(rect, cx));
        }
        self.center_listener = Some(listener);
    }

    fn record_center_rect(&mut self, rect: PixelRect) -> Option<Option<CenterBoundsListener>> {
        if self.center_rect == Some(rect) {
            return None;
        }
        tracing::trace!(?rect, "center bounds changed");
        self.center_rect = Some(rect);
        Some(self.center_listener.clone())
    }

    fn set_tab_bounds(&mut self, rect: PixelRect, cx: &mut Context<Self>) {
        self.tabs.on_bounds(rect);
        self.send_tabs_copy(cx);
        if !self.hooks.in_facade() {
            if let Some(compat) = &self.compat {
                let _ = compat.update(cx, |s, _| {
                    s.sync_center_rect_from_domain(Some(rect));
                });
            }
        }
    }

    pub(crate) fn set_tab_host(
        &mut self,
        host: Box<dyn CenterTabHost>,
        page_origin: String,
        theme_state: ThemeState,
        cx: &mut Context<Self>,
    ) {
        debug_assert!(
            self.tabs.open_agents().is_empty(),
            "the tab host is chosen before any tab opens"
        );
        tracing::debug!("chat page origin chosen");
        if let Err(e) = validated_origin(&page_origin) {
            tracing::error!("invalid chat page origin");
            let _ = self.chrome.update(cx, |chrome, cx| {
                chrome.set_lasting_status(
                    StatusMessage::error(format!(
                        "Chats cannot open: invalid page origin {page_origin:?} ({e})"
                    )),
                    cx,
                );
            });
        }
        self.tabs = TabManager::new(host, page_origin, theme_state);
        if let Some(rect) = self.center_rect {
            self.tabs.on_bounds(rect);
        }
    }

    pub(crate) fn attach_tab_host(&mut self, window: &dyn HasWindowHandle, cx: &mut Context<Self>) {
        if let Err(e) = self.tabs.attach(window) {
            tracing::error!("the chat view cannot attach to the window");
            let _ = self.chrome.update(cx, |chrome, cx| {
                chrome.set_lasting_status(
                    StatusMessage::error(format!("Chats cannot show: {e}")),
                    cx,
                );
            });
        }
    }

    pub(crate) fn shut_down_tabs(&mut self) {
        self.tabs.shutdown();
    }

    fn connection_info(&self, cx: &App) -> Option<(u16, DaemonToken)> {
        self.connection
            .upgrade()
            .and_then(|conn| conn.read(cx).connection_info())
    }

    pub(super) fn tab_ids_snapshot(&self) -> HashMap<AgentId, TabId> {
        self.tabs_list
            .iter()
            .filter_map(|id| self.tabs.tab_id(*id).map(|tab_id| (*id, tab_id)))
            .collect()
    }

    pub(crate) fn apply_action(&mut self, action: Action, cx: &mut Context<Self>) -> bool {
        let mut effects = Vec::new();
        let mut changed = false;
        match action {
            Action::AgentDefaultsLoaded(defaults) => {
                changed = self.agent_defaults.as_ref() != Some(&defaults);
                self.agent_defaults = Some(defaults);
            }
            Action::Snapshot { agents, repos, .. } => {
                let agents: Vec<Agent> = agents
                    .into_iter()
                    .filter(|a| a.closed_at.is_none())
                    .collect();
                self.count_snapshot_turns(&agents);
                self.agents = agents;
                self.repos = repos;
                self.drop_missing_tabs(&mut effects);
                self.fix_selection();
                cx.emit(WorkspaceAgentsEvent::SnapshotApplied);
                changed = true;
            }
            Action::SelectAgent(id) => {
                if self.has_agent(id) && self.selected != Some(id) {
                    self.selected = Some(id);
                    changed = true;
                }
            }
            Action::OpenTab(id) => {
                if self.has_agent(id) {
                    self.opening = (!self.tabs_list.contains(&id)).then_some(PendingOpen {
                        id,
                        active: self.active_tab,
                        selected: self.selected,
                    });
                    self.selected = Some(id);
                    if self.tabs_list.contains(&id) {
                        effects.push(Effect::FocusCenterTab(id));
                    } else {
                        self.tabs_list.push(id);
                        effects.push(Effect::OpenCenterTab(id));
                    }
                    self.active_tab = Some(id);
                    changed = true;
                }
            }
            Action::CloseTab(id) => {
                changed = self.close_tab(id, &mut effects);
            }
            Action::RevertOpen {
                id,
                active,
                selected,
            } => {
                self.revert_open(id, active, selected, &mut effects);
                changed = true;
            }
            Action::RepoAdded(repo) => {
                match self.repos.iter_mut().find(|r| r.id == repo.id) {
                    Some(existing) => *existing = repo,
                    None => self.repos.push(repo),
                }
                changed = true;
            }
            Action::RepoUpdated(repo) => {
                if let Some(existing) = self.repos.iter_mut().find(|r| r.id == repo.id) {
                    if *existing != repo {
                        *existing = repo;
                        changed = true;
                    }
                }
            }
            // Only the answer's model and thinking are taken: the rest may be older than an event that came first.
            Action::AgentAnswered(answered) => {
                if let Some(held) = self.agent(answered.id) {
                    let agent = Agent {
                        model: answered.model,
                        effort: answered.effort,
                        ..held.clone()
                    };
                    changed = self.agent_updated(agent, &mut effects);
                }
            }
            Action::Event(event) => match event.kind {
                EventKind::AgentCreated(agent) => {
                    if agent.closed_at.is_some() {
                        changed = self.remove_agent(agent.id, &mut effects);
                    } else if !self.agents.iter().any(|a| a.id == agent.id) {
                        self.agents.push(agent);
                        changed = true;
                    }
                }
                EventKind::AgentUpdated(agent) => {
                    changed = self.agent_updated(agent, &mut effects);
                }
                EventKind::MessageAppended(msg) => {
                    let agent_id = msg.agent_id;
                    cx.emit(WorkspaceAgentsEvent::MessageAppended(msg.clone()));
                    self.tabs
                        .push_event(agent_id, &TabEvent::MessageAppended(msg));
                }
                EventKind::AgentClosed { agent_id } => {
                    changed = self.remove_agent(agent_id, &mut effects);
                }
                _ => {}
            },
            _ => {}
        }
        self.effects.extend(effects);
        self.run_effects(cx);
        self.opening = None;
        self.send_tabs_copy(cx);
        changed
    }

    /// An agent as the daemon sent it: a closed one leaves, and an open one is told to its tab and replaces the
    /// copy held (or is added). Whether what is held changed.
    fn agent_updated(&mut self, agent: Agent, effects: &mut Vec<Effect>) -> bool {
        if agent.closed_at.is_some() {
            return self.remove_agent(agent.id, effects);
        }
        let tab_event = TabEvent::AgentUpdated(agent.clone());
        let id = agent.id;
        self.tabs.push_event(id, &tab_event);
        if let Some(before) = self.agent(id).map(|a| a.state) {
            self.count_turn(id, before, agent.state);
        }
        match self.agents.iter_mut().find(|a| a.id == id) {
            Some(existing) if *existing == agent => false,
            Some(existing) => {
                let recolored = existing.color != agent.color;
                *existing = agent;
                if recolored && self.tabs_list.contains(&id) {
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

    fn run_effects(&mut self, cx: &mut Context<Self>) {
        while let Some(effect) = self.effects.pop_front() {
            tracing::debug!(?effect, "shell effect");
            let opening = match effect {
                Effect::OpenCenterTab(id) => Some(id),
                _ => None,
            };
            let conn = opening.and_then(|_| self.connection_info(cx));
            let agent = opening.and_then(|id| self.agents.iter().find(|a| a.id == id));
            let conn = conn.as_ref().map(|(port, token)| (*port, token));
            if let Err(error) = self.tabs.handle(effect, agent, conn) {
                if let Some(id) = opening {
                    self.tab_failed(id, error, cx);
                }
            }
        }
    }

    pub(crate) fn refresh_tab_connections(&mut self, cx: &mut Context<Self>) {
        let conn = self.connection_info(cx);
        let agents = &self.agents;
        let failed = self
            .tabs
            .on_connection(conn.as_ref().map(|(port, token)| (*port, token)), &|id| {
                agents.iter().find(|a| a.id == id).cloned()
            });
        for (id, error) in failed {
            self.tab_failed(id, error, cx);
        }
        self.run_effects(cx);
        self.send_tabs_copy(cx);
    }

    fn tab_failed(&mut self, id: AgentId, error: TabError, cx: &mut Context<Self>) {
        // The host's error can name a path or a page address, so the log
        // says only which kind it is.
        let kind = match &error {
            TabError::NotConnected => "not connected to the daemon",
            TabError::UnknownAgent => "the agent is gone",
            TabError::Host(_) => "the host refused the tab",
        };
        tracing::warn!(agent = %id, kind, "a chat tab could not be opened");
        let offline = matches!(error, TabError::NotConnected);
        let msg = StatusMessage::error(format!("{OPEN_CHAT_FAILED}: {error}"));
        let _ = self.chrome.update(cx, |chrome, cx| {
            chrome.set_status(msg, offline, cx);
        });
        let text = tab_error_text(&error);
        cx.emit(WorkspaceAgentsEvent::TabOpenFailed(text.clone()));
        if !self.hooks.in_facade() {
            if let Some(compat) = &self.compat {
                let _ = compat.update(cx, |_, cx| {
                    cx.emit(ShellEvent::TabOpenFailed(text));
                });
            }
        }
        let mut effects = Vec::new();
        match self.opening.take() {
            Some(open) if open.id == id => {
                self.revert_open(id, open.active, open.selected, &mut effects);
                self.compat_actions.push(Action::RevertOpen {
                    id,
                    active: open.active,
                    selected: open.selected,
                });
            }
            _ => {
                self.close_tab(id, &mut effects);
                self.compat_actions.push(Action::CloseTab(id));
            }
        }
        self.effects.extend(effects);
    }

    fn drop_missing_tabs(&mut self, effects: &mut Vec<Effect>) {
        let old = std::mem::take(&mut self.tabs_list);
        let old_active = self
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
                self.active_tab = next;
                effects.extend(next.map(Effect::FocusCenterTab));
            }
        }
        self.tabs_list = kept;
    }

    fn remove_agent(&mut self, id: AgentId, effects: &mut Vec<Effect>) -> bool {
        let had = self.has_agent(id);
        self.agents.retain(|a| a.id != id);
        self.turns_ended.remove(&id);
        self.close_tab(id, effects);
        self.fix_selection();
        had
    }

    fn fix_selection(&mut self) {
        if self.selected.is_some_and(|id| !self.has_agent(id)) {
            self.selected = None;
        }
    }

    fn close_tab(&mut self, id: AgentId, effects: &mut Vec<Effect>) -> bool {
        let Some(index) = self.tabs_list.iter().position(|t| *t == id) else {
            return false;
        };
        self.tabs_list.remove(index);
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

    fn neighbour(&self, index: usize) -> Option<AgentId> {
        index
            .checked_sub(1)
            .and_then(|i| self.tabs_list.get(i))
            .or_else(|| self.tabs_list.get(index))
            .copied()
    }

    fn revert_open(
        &mut self,
        id: AgentId,
        active: Option<AgentId>,
        selected: Option<AgentId>,
        effects: &mut Vec<Effect>,
    ) {
        if let Some(index) = self.tabs_list.iter().position(|t| *t == id) {
            self.tabs_list.remove(index);
            effects.push(Effect::CloseCenterTab(id));
            if self.active_tab == Some(id) {
                let back = active.filter(|tab| self.tabs_list.contains(tab));
                self.active_tab = back.or_else(|| self.neighbour(index));
                effects.extend(self.active_tab.map(Effect::FocusCenterTab));
            }
        }
        self.selected = selected.filter(|agent| self.has_agent(*agent));
    }

    pub(crate) fn seed_from_model(&mut self, model: &ShellModel) {
        self.agents = model.agents().into_iter().cloned().collect();
        self.agent_defaults = model.agent_defaults().cloned();
        self.repos = model.repos().to_vec();
        self.selected = model.selected();
        self.tabs_list = model.tabs().to_vec();
        self.active_tab = model.active_tab();
    }
}

/// Reports center bounds from prepaint directly to [`WorkspaceAgentsState`].
pub(crate) fn report_agents_center_bounds(
    state: &WeakEntity<WorkspaceAgentsState>,
    rect: PixelRect,
    cx: &mut App,
) {
    let Ok(Some(listener)) = state.update(cx, |state, _| state.record_center_rect(rect)) else {
        return;
    };
    let state = state.clone();
    cx.defer(move |cx| {
        let _ = state.update(cx, |state, cx| state.set_tab_bounds(rect, cx));
        if let Some(listener) = listener {
            listener(rect, cx);
        }
    });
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
        self.agents_state.clone()
    }
}

/// The agents' taker of the shell's own actions: a snapshot, an agent
/// answered, the selection and the tabs, a repository added or updated, and
/// the agent defaults.
pub fn action_taker(state: &Entity<WorkspaceAgentsState>) -> ActionTaker {
    let (take, notify) = (state.downgrade(), state.downgrade());
    ActionTaker {
        owner: state.entity_id(),
        owns: |action| {
            matches!(
                action,
                Action::Snapshot { .. }
                    | Action::AgentAnswered(_)
                    | Action::SelectAgent(_)
                    | Action::OpenTab(_)
                    | Action::CloseTab(_)
                    | Action::RevertOpen { .. }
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

/// Makes the agents' state of a shell's state, wires it to the shell's own
/// (and the appearance to it, for the tabs' theme), seeds it from the model
/// and provides it.
pub fn provide(parts: &StateParts<'_>, cx: &mut App) {
    let agents = cx.new(|_| {
        WorkspaceAgentsState::new(
            parts.theme_state.clone(),
            parts.app_state.clone(),
            parts.hooks.clone(),
        )
    });
    parts.appearance.update(cx, |appearance, _| {
        appearance.wire(
            parts.chrome.downgrade(),
            agents.downgrade(),
            parts.compat.clone(),
        );
    });
    agents.update(cx, |agents, cx| {
        agents.wire(
            parts.connection.downgrade(),
            parts.chrome.downgrade(),
            parts.compat.clone(),
            parts.tabs.downgrade(),
        );
        agents.seed_from_model(parts.model);
        agents.send_tabs_copy(cx);
    });
    parts.parts.provide(agents);
}
