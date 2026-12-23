//! The center's tabs, the tab active and the agent selected: [`TabsState`],
//! the shell's own.
//!
//! The shell's own actions on them (a selection, a tab opened, closed or
//! its open undone) come to it from the dispatcher. The agents' state tells
//! it, in the step of its own action that changed them, of the agents a tab
//! may show: replaced by a snapshot, one gone, one updated. It reads an
//! agent back through the reader the agents' state gives it ([`TabAgents`]),
//! only outside those steps.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

use gpui_kit::{App, Context, EventEmitter, WeakEntity};
use helmsmith_center_host::{
    validated_origin, CenterTabHost, DocumentContent, FeaturePage, PixelRect, TabEvent, TabId,
    TabKind as HostTabKind,
};
use helmsmith_protocol::agent::{Agent, ChatMessage};
use helmsmith_protocol::agent_files::DocumentRef;
use helmsmith_protocol::daemon::DaemonToken;
use helmsmith_protocol::ids::AgentId;
use helmsmith_protocol::terminal::{TerminalKind, MAX_TERMINALS_PER_AGENT};
use helmsmith_theme::state::ThemeState;
use raw_window_handle::HasWindowHandle;

use crate::app_state::AppStateKey;
use crate::desktop_model::center_tabs::{sidekick_title, terminal_title};
use crate::model::{Action, CenterTab, DocumentId, Effect, ShellModel};
use crate::tabs::{PlaceholderHost, TabError, TabManager, DEFAULT_PAGE_ORIGIN};
use crate::view_models::{tab_error_text, StatusMessage, OPEN_CHAT_FAILED};

use super::domains::{AppStateHolder, ChromeState, ConnectionState, SharedHooks};
use super::facade::ShellState;
use super::{CenterBoundsListener, ShellEvent};

/// Reads the agent a tab shows, as the agents' state holds it: what the
/// agents' state gives the tabs.
pub type TabAgents = Rc<dyn Fn(AgentId, &App) -> Option<Agent>>;

/// What the tabs tell besides their state.
#[derive(Debug, Clone, PartialEq)]
pub enum TabsEvent {
    /// A tab could not be opened; the text says why.
    TabOpenFailed(String),
}

#[derive(Debug, Clone, Copy)]
struct PendingOpen {
    id: CenterTab,
    active: Option<CenterTab>,
    selected: Option<AgentId>,
}

/// The center's tabs, the tab active and the agent selected, the shell's
/// own, and the engine that draws the tabs.
pub struct TabsState {
    selected: Option<AgentId>,
    tabs_list: Vec<CenterTab>,
    active_tab: Option<CenterTab>,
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
    agents: Option<TabAgents>,
    /// Each open document tab's document. Never written to a log: a path is the person's own.
    documents: HashMap<DocumentId, DocumentRef>,
    /// The number the next document tab is given.
    next_document: u64,
    /// What each terminal tab runs, set as it opens; a tab not here is a shell.
    terminal_kinds: HashMap<CenterTab, TerminalKind>,
    /// The tab zoomed to fill the window: the active tab while a zoom is on. Never saved.
    zoomed: Option<CenterTab>,
    /// Whether what the agents' state told changed the tabs since the
    /// dispatcher last asked.
    changed: bool,
}

impl EventEmitter<TabsEvent> for TabsState {}

impl TabsState {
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
            agents: None,
            documents: HashMap::new(),
            next_document: 1,
            terminal_kinds: HashMap::new(),
            zoomed: None,
            changed: false,
        }
    }

    /// The tab zoomed to fill the window, while a zoom is on; never a tab that is not open.
    pub fn zoomed(&self) -> Option<CenterTab> {
        self.zoomed.filter(|tab| self.tabs_list.contains(tab))
    }

    /// Zooms the active tab to fill the window, or ends the zoom on; nothing without an
    /// active tab. The shell and the tabs' area follow.
    pub fn toggle_zoom(&mut self, cx: &mut Context<Self>) {
        self.zoomed = match self.zoomed {
            Some(_) => None,
            None => self.active_tab,
        };
        tracing::debug!(zoomed = self.zoomed.is_some(), "tab zoom");
        cx.notify();
    }

    /// Ends a zoom; whether one was on.
    pub fn unzoom(&mut self, cx: &mut Context<Self>) -> bool {
        let was = self.zoomed.take().is_some();
        if was {
            tracing::debug!(zoomed = false, "tab zoom");
            cx.notify();
        }
        was
    }

    /// What terminal tab `tab` runs: a shell unless it opened as a sidekick.
    pub fn terminal_kind(&self, tab: CenterTab) -> TerminalKind {
        self.terminal_kinds.get(&tab).copied().unwrap_or_default()
    }

    /// Terminal tab `tab`'s title, its agent's being `agent_title`: `Terminal 2 · Mercury`, or
    /// for a sidekick `Sidekick · Mercury`.
    pub fn terminal_title(&self, tab: CenterTab, agent_title: &str) -> String {
        match (tab, self.terminal_kind(tab)) {
            (CenterTab::Terminal { slot, .. }, TerminalKind::Shell) => {
                terminal_title(agent_title, slot)
            }
            (_, _) => sidekick_title(agent_title, self.sidekick_rank(tab)),
        }
    }

    /// The lowest terminal slot of agent `agent`'s with no open tab, below the most an agent
    /// has; `None` at that most. What a new terminal opens in, by the `+` menu or the chat's
    /// Sidekick button.
    pub fn next_terminal_slot(&self, agent: AgentId) -> Option<u8> {
        (0..MAX_TERMINALS_PER_AGENT)
            .filter_map(|slot| u8::try_from(slot).ok())
            .find(|&slot| {
                !self
                    .tabs_list
                    .contains(&CenterTab::Terminal { agent, slot })
            })
    }

    /// Whether one of agent `agent`'s open tabs is a sidekick.
    pub fn has_sidekick(&self, agent: AgentId) -> bool {
        self.sidekicks_of(agent).next().is_some()
    }

    /// Sidekick tab `tab`'s rank among its agent's open sidekicks, by slot, from 1.
    pub fn sidekick_rank(&self, tab: CenterTab) -> usize {
        let CenterTab::Terminal { agent, slot } = tab else {
            return 1;
        };
        1 + self
            .sidekicks_of(agent)
            .filter(|&other| other < slot)
            .count()
    }

    /// The slots of agent `agent`'s open sidekick tabs.
    fn sidekicks_of(&self, agent: AgentId) -> impl Iterator<Item = u8> + '_ {
        self.tabs_list.iter().filter_map(move |&tab| match tab {
            CenterTab::Terminal { agent: of, slot }
                if of == agent && self.terminal_kind(tab) == TerminalKind::Sidekick =>
            {
                Some(slot)
            }
            _ => None,
        })
    }

    /// The open tab the tab host knows by `id`.
    pub fn tab_for(&self, id: TabId) -> Option<CenterTab> {
        self.tabs.tab_for(id)
    }

    /// Tells the tab host whom to tell when a tab's page takes the pointer or the keyboard.
    pub(crate) fn on_page_activated(&mut self, activated: helmsmith_center_host::PageActivated) {
        self.tabs.on_page_activated(activated);
    }

    /// The document of open document tab `id`.
    pub fn document(&self, id: DocumentId) -> Option<&DocumentRef> {
        self.documents.get(&id)
    }

    /// Sends `content` to tab `tab`'s page, kept by the page's host until the page is ready.
    pub fn show_document(&mut self, tab: CenterTab, content: DocumentContent) {
        self.tabs.push_event(tab, &TabEvent::Document(content));
    }

    /// The number of the open document tab of `agent` showing `document`.
    fn open_document_tab(&self, agent: AgentId, document: &DocumentRef) -> Option<DocumentId> {
        self.tabs_list.iter().find_map(|tab| match tab {
            CenterTab::Document { agent: of, id }
                if *of == agent && self.documents.get(id) == Some(document) =>
            {
                Some(*id)
            }
            _ => None,
        })
    }

    pub(crate) fn wire(
        &mut self,
        connection: WeakEntity<ConnectionState>,
        chrome: WeakEntity<ChromeState>,
        compat: WeakEntity<ShellState>,
    ) {
        self.connection = connection;
        self.chrome = chrome;
        self.compat = Some(compat);
    }

    /// Takes `agents` as the reader of the agents the tabs show.
    pub fn set_agents(&mut self, agents: TabAgents) {
        self.agents = Some(agents);
    }

    /// The agent `id`, as the agents' state holds it; `None` when it holds
    /// none of that id (or gave no reader).
    pub fn agent(&self, id: AgentId, cx: &App) -> Option<Agent> {
        self.agents.as_ref().and_then(|agents| agents(id, cx))
    }

    fn has_agent(&self, id: AgentId, cx: &App) -> bool {
        self.agent(id, cx).is_some()
    }

    pub(crate) fn take_compat_actions(&mut self) -> Vec<Action> {
        std::mem::take(&mut self.compat_actions)
    }

    /// Whether what the agents' state told changed the tabs since the last
    /// time this was asked.
    pub(crate) fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    /// The agent selected in the list.
    pub fn selected(&self) -> Option<AgentId> {
        self.selected
    }

    /// The agent's open tabs, in the order they opened.
    pub fn tabs_of(&self, agent: AgentId) -> Vec<CenterTab> {
        self.tabs_list
            .iter()
            .copied()
            .filter(|tab| tab.agent() == agent)
            .collect()
    }

    /// The open tabs, in the order they opened.
    pub fn tabs(&self) -> &[CenterTab] {
        &self.tabs_list
    }

    /// The active tab: the shown tab of the group of tabs the person last used.
    pub fn active_tab(&self) -> Option<CenterTab> {
        self.active_tab
    }

    /// The active agent: the active tab's. The agent bar's actions, ⌘W, the tab cycling and
    /// the rail's agent tools act on it.
    pub fn active_agent(&self) -> Option<AgentId> {
        self.active_tab.map(CenterTab::agent)
    }

    pub fn tab_id(&self, tab: impl Into<CenterTab>) -> Option<TabId> {
        self.tabs.tab_id(tab.into())
    }

    pub fn center_rect(&self) -> Option<PixelRect> {
        self.center_rect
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
            self.tabs.open_tabs().is_empty(),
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

    /// Opens a page of `page` for a feature: no center tab, so it needs no agent and no
    /// connection, and a press in it makes no tab active. Its key is minted here (a UUID), so
    /// two pages of one thing, in two shells, are never one page. The feature draws it with
    /// [`center_page`](crate::pages::center_page) and closes it with [`Self::close_page`].
    ///
    /// # Errors
    ///
    /// What the host refused with.
    pub fn open_page(&mut self, page: FeaturePage) -> Result<HostTabKind, TabError> {
        self.tabs.open_page(page)
    }

    /// Tells the page of `kind` `event`; nothing for a page that has gone.
    pub fn send_to_page(&mut self, kind: &HostTabKind, event: &TabEvent) {
        self.tabs.send_to_page(kind, event);
    }

    /// Closes the page of `kind`; nothing for a page that has gone.
    pub fn close_page(&mut self, kind: &HostTabKind) {
        self.tabs.close_page(kind);
    }

    /// The pages features opened, in the order they were opened.
    pub fn open_pages(&self) -> Vec<HostTabKind> {
        self.tabs.open_pages()
    }

    fn connection_info(&self, cx: &App) -> Option<(u16, DaemonToken)> {
        self.connection
            .upgrade()
            .and_then(|conn| conn.read(cx).connection_info())
    }

    pub(super) fn tab_ids_snapshot(&self) -> HashMap<CenterTab, TabId> {
        self.tabs_list
            .iter()
            .filter_map(|id| self.tabs.tab_id(*id).map(|tab_id| (*id, tab_id)))
            .collect()
    }

    /// The shell's own actions on the tabs: a selection, a tab opened or
    /// closed, an open undone. Whether it is told as a change, as the
    /// agents' state told it before the tabs were the shell's.
    pub(crate) fn apply_action(&mut self, action: Action, cx: &mut Context<Self>) -> bool {
        let mut effects = Vec::new();
        let changed = match action {
            Action::SelectAgent(id) => {
                let select = self.has_agent(id, cx) && self.selected != Some(id);
                if select {
                    self.selected = Some(id);
                }
                select
            }
            Action::OpenTab(agent) => {
                let open = self.has_agent(agent, cx);
                if open {
                    self.open_or_show(CenterTab::Chat(agent), &mut effects);
                }
                open
            }
            Action::OpenTerminal { agent, slot, kind } => {
                let open = self.has_agent(agent, cx);
                if open {
                    let tab = CenterTab::Terminal { agent, slot };
                    // An open tab is shown as it is: its kind is the one it opened with.
                    if !self.tabs_list.contains(&tab) {
                        self.terminal_kinds.insert(tab, kind);
                    }
                    self.open_or_show(tab, &mut effects);
                }
                open
            }
            Action::OpenDocument { agent, document } => {
                let open = self.has_agent(agent, cx);
                if open {
                    let number = match self.open_document_tab(agent, &document) {
                        Some(number) => number,
                        None => {
                            let number = DocumentId(self.next_document);
                            self.next_document += 1;
                            self.documents.insert(number, document);
                            number
                        }
                    };
                    self.open_or_show(CenterTab::Document { agent, id: number }, &mut effects);
                    self.compat_actions
                        .push(Action::DocumentOpened { agent, id: number });
                }
                open
            }
            Action::CloseTab(id) => self.close_tab(id, &mut effects),
            Action::RevertOpen {
                id,
                active,
                selected,
            } => {
                let has = selected.is_some_and(|agent| self.has_agent(agent, cx));
                self.revert_open(id, active, selected, &|_| has, &mut effects);
                true
            }
            _ => false,
        };
        self.effects.extend(effects);
        self.run_effects(cx);
        self.opening = None;
        changed
    }

    /// Opens tab `id` of an agent the tabs hold, or shows it when it is open, and makes it the
    /// active tab and its agent the selected one. An open is noted, so a failed one is undone.
    fn open_or_show(&mut self, id: CenterTab, effects: &mut Vec<Effect>) {
        self.opening = (!self.tabs_list.contains(&id)).then_some(PendingOpen {
            id,
            active: self.active_tab,
            selected: self.selected,
        });
        self.selected = Some(id.agent());
        // A zoom follows the active tab.
        if self.zoomed.is_some() {
            self.zoomed = Some(id);
        }
        if self.tabs_list.contains(&id) {
            effects.push(Effect::FocusCenterTab(id));
        } else {
            self.tabs_list.push(id);
            effects.push(Effect::OpenCenterTab(id));
        }
        self.active_tab = Some(id);
    }

    /// The agents' state replaced the agents (a snapshot); `has` tells which
    /// it holds now. Tabs of agents gone close, the active one giving way to
    /// a neighbour, and the selection of one gone clears.
    pub fn agents_replaced(&mut self, has: &dyn Fn(AgentId) -> bool, cx: &mut Context<Self>) {
        let before = self.shown();
        let mut effects = Vec::new();
        self.drop_missing_tabs(has, &mut effects);
        self.fix_selection(has);
        self.effects.extend(effects);
        self.run_effects(cx);
        self.changed |= self.shown() != before;
    }

    /// The agents' state let go of agent `id`: every tab of it closes and it is no
    /// longer selected.
    pub fn agent_removed(&mut self, id: AgentId, cx: &mut Context<Self>) {
        let before = self.shown();
        let mut effects = Vec::new();
        let tabs: Vec<CenterTab> = self
            .tabs_list
            .iter()
            .copied()
            .filter(|tab| tab.agent() == id)
            .collect();
        for tab in tabs {
            self.close_tab(tab, &mut effects);
        }
        self.fix_selection(&|agent| agent != id);
        self.effects.extend(effects);
        self.run_effects(cx);
        self.changed |= self.shown() != before;
    }

    /// The agents' state took in `agent` as the daemon sent it: its tab is
    /// told, and its accent follows a new colour.
    pub fn agent_updated(&mut self, agent: &Agent, recolored: bool, cx: &mut Context<Self>) {
        self.tabs.push_event(
            CenterTab::Chat(agent.id),
            &TabEvent::AgentUpdated(agent.clone()),
        );
        if recolored && self.tabs_list.iter().any(|tab| tab.agent() == agent.id) {
            self.effects.push_back(Effect::UpdateTabAccent(agent.id));
            self.run_effects(cx);
        }
    }

    /// A message agent `message.agent_id` stored: its tab is told.
    pub fn message_appended(&mut self, message: ChatMessage) {
        let tab = CenterTab::Chat(message.agent_id);
        self.tabs
            .push_event(tab, &TabEvent::MessageAppended(message));
    }

    /// The tabs, the active one and the selection, for telling a change.
    fn shown(&self) -> (Vec<CenterTab>, Option<CenterTab>, Option<AgentId>) {
        (self.tabs_list.clone(), self.active_tab, self.selected)
    }

    fn run_effects(&mut self, cx: &mut Context<Self>) {
        while let Some(effect) = self.effects.pop_front() {
            tracing::debug!(?effect, "shell effect");
            let opening = match effect {
                Effect::OpenCenterTab(id) => Some(id),
                _ => None,
            };
            let conn = opening.and_then(|_| self.connection_info(cx));
            let agent = opening.and_then(|tab| self.agent(tab.agent(), cx));
            let conn = conn.as_ref().map(|(port, token)| (*port, token));
            let document = match opening {
                Some(CenterTab::Document { id, .. }) => self.documents.get(&id).cloned(),
                _ => None,
            };
            let closing = match effect {
                Effect::CloseCenterTab(CenterTab::Document { id, .. }) => Some(id),
                _ => None,
            };
            if let &Effect::CloseCenterTab(tab) = &effect {
                // A closed terminal tab's kind is forgotten, and a zoom on a closed tab ends,
                // however it closed: by the person, its agent leaving, or a failed open.
                self.terminal_kinds.remove(&tab);
                if self.zoomed == Some(tab) {
                    self.zoomed = None;
                }
            }
            let handled = self
                .tabs
                .handle(effect, agent.as_ref(), conn, document.as_ref());
            // A closed document tab's document is forgotten.
            if let Some(id) = closing {
                self.documents.remove(&id);
            }
            if let Err(error) = handled {
                if let Some(id) = opening {
                    self.tab_failed(id, error, cx);
                }
            }
        }
    }

    pub(crate) fn refresh_tab_connections(&mut self, cx: &mut Context<Self>) {
        let conn = self.connection_info(cx);
        let agents = self.agents.clone();
        let app: &App = cx;
        let failed = self
            .tabs
            .on_connection(conn.as_ref().map(|(port, token)| (*port, token)), &|id| {
                agents.as_ref().and_then(|agents| agents(id, app))
            });
        // A tab that could not be re-opened is closed: its watchers are
        // told, as of any tab closed. A reconnect that re-opens every tab
        // changes no tab and tells no one.
        let closed = !failed.is_empty();
        for (id, error) in failed {
            self.tab_failed(id, error, cx);
        }
        self.run_effects(cx);
        if closed {
            cx.notify();
        }
    }

    fn tab_failed(&mut self, id: CenterTab, error: TabError, cx: &mut Context<Self>) {
        // The host's error can name a path or a page address, so the log
        // says only which kind it is.
        let kind = match &error {
            TabError::NotConnected => "not connected to the daemon",
            TabError::UnknownAgent => "the agent is gone",
            TabError::Host(_) => "the host refused the tab",
        };
        tracing::warn!(agent = %id.agent(), kind, "a tab could not be opened");
        let offline = matches!(error, TabError::NotConnected);
        let msg = StatusMessage::error(format!("{OPEN_CHAT_FAILED}: {error}"));
        let _ = self.chrome.update(cx, |chrome, cx| {
            chrome.set_status(msg, offline, cx);
        });
        let text = tab_error_text(&error);
        cx.emit(TabsEvent::TabOpenFailed(text.clone()));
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
                let has = open.selected.is_some_and(|agent| self.has_agent(agent, cx));
                self.revert_open(id, open.active, open.selected, &|_| has, &mut effects);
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

    fn drop_missing_tabs(&mut self, has: &dyn Fn(AgentId) -> bool, effects: &mut Vec<Effect>) {
        let old = std::mem::take(&mut self.tabs_list);
        let old_active = self
            .active_tab
            .and_then(|a| old.iter().position(|t| *t == a));
        let (kept, gone): (Vec<CenterTab>, Vec<CenterTab>) =
            old.iter().copied().partition(|tab| has(tab.agent()));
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
        self.tabs_list = kept;
    }

    fn fix_selection(&mut self, has: &dyn Fn(AgentId) -> bool) {
        if self.selected.is_some_and(|id| !has(id)) {
            self.selected = None;
        }
    }

    fn close_tab(&mut self, id: CenterTab, effects: &mut Vec<Effect>) -> bool {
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

    fn neighbour(&self, index: usize) -> Option<CenterTab> {
        index
            .checked_sub(1)
            .and_then(|i| self.tabs_list.get(i))
            .or_else(|| self.tabs_list.get(index))
            .copied()
    }

    /// Undoes the open of `id`'s tab: the tab leaves, the active one comes
    /// back, and `selected` is selected again when `keeps_selected` says the
    /// agents' state still holds it.
    fn revert_open(
        &mut self,
        id: CenterTab,
        active: Option<CenterTab>,
        selected: Option<AgentId>,
        keeps_selected: &dyn Fn(AgentId) -> bool,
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
        self.selected = selected.filter(|agent| keeps_selected(*agent));
    }

    pub(crate) fn seed_from_model(&mut self, model: &ShellModel) {
        self.selected = model.selected();
        self.tabs_list = model.tabs().to_vec();
        self.active_tab = model.active_tab();
    }
}

/// Reports the center's bounds from prepaint directly to [`TabsState`].
pub fn report_center_bounds(state: &WeakEntity<TabsState>, rect: PixelRect, cx: &mut App) {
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
