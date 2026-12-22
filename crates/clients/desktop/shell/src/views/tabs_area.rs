//! The tabs' area: the center's own dock area, whose groups hold the open chats, one panel per
//! tab. The model keeps which tabs are open and which agent is active; the area keeps how they
//! are arranged. `TabsArea::follow` makes the area agree with the model after every change of
//! the agents domain: a new tab opens in the group last used, a closed shown tab gives way to
//! the tab before it in its group, and the active agent is the shown tab of the group last used.
//! The other way, the model follows the area when the person drops a tab or splits a group:
//! the tab moved becomes the active one, so its group is the one last used.
//!
//! The arrangement is saved for the runtime the shell shows, a moment after each change, and
//! put back once, when the shell has its first snapshot from the daemon and is connected.
//! Nothing is saved before that.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::base::Placement;
use gpui_kit::component::dock::{
    DockArea, DockEvent, DockPlacement, InsertTarget, NodeId, PaneRef, PaneTree, PanelId,
    PanelState,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, FocusHandle, Focusable as _, Pixels, Size, Subscription,
    Task, WeakEntity, Window,
};
use helmsmith_protocol::ids::{AgentId, TerminalId};
use helmsmith_protocol::terminal::TerminalKind;

use crate::model::CenterTab;

use crate::model::{Action, Connection};
use crate::registry::{CenterTabs, CenterTabsFactory, DocumentTabs, TabPane, TerminalTabs};
use crate::shell_state::{ShellDispatcher, ShellServices};
use crate::views::center::CenterPanel;
use crate::views::tab_layout::{
    arrangement_of, first_shown, group_count, layout_of, nearest_before, prune_saved_in,
    saved_tab_count, saved_tabs, settle_drop, GroupTabs, SavedKinds, SavedNode, TabKindInfo,
};
use crate::views::tab_strip::{TabOf, TabStrip, TabStripActions, TabsAreaSkin, WindowAction};

/// Layout changes (a resize drag fires many) are written this long after the
/// last one.
pub(crate) const LAYOUT_SAVE_DELAY: Duration = Duration::from_millis(500);

/// The name the toolkit knows the tabs' area by.
const AREA_NAME: &str = "tabs-area";
/// The version of what the tabs' area saves.
const AREA_VERSION: usize = 1;

/// The agents toggle's click: the agents pane is compacted or expanded.
pub(crate) fn toggle_agents(services: &ShellServices) -> WindowAction {
    let chrome = services.chrome.downgrade();
    Rc::new(move |_, cx| {
        tracing::debug!(source = "strip", "left pane toggle");
        let _ = chrome.update(cx, |chrome, cx| chrome.toggle_left_pane(cx));
    })
}

/// What the strip's buttons ask: a tab's click opens its agent's tab, which shows it, and its
/// close button closes it; a split button splits its group in `center`'s tabs' area; and a tab
/// that starts to be dragged is noted in `dragged`.
fn strip_actions(
    services: &ShellServices,
    center: WeakEntity<CenterPanel>,
    dragged: Rc<Cell<Option<CenterTab>>>,
) -> TabStripActions {
    let (open, close) = (services.clone(), services.clone());
    TabStripActions {
        select: Rc::new(move |tab, _, cx| activate(&open, tab, cx)),
        close: Rc::new(move |tab, _, cx| {
            ShellDispatcher::dispatch(&close, Action::CloseTab(tab), cx);
        }),
        split: Rc::new(move |tab, group, window, cx| {
            let _ = center.update(cx, |center, cx| {
                center.tabs_mut().split(tab, group, window, cx);
            });
        }),
        toggle_agents: toggle_agents(services),
        drag_started: Rc::new(move |tab, _| dragged.set(Some(tab))),
    }
}

/// Makes `tab` the active tab: it is opened again, which shows it.
pub(crate) fn activate(services: &ShellServices, tab: CenterTab, cx: &mut App) {
    let kind = services.tabs.read(cx).terminal_kind(tab);
    activate_as(services, tab, kind, cx);
}

/// [`activate`]; a terminal tab not open yet opens running `kind`.
fn activate_as(services: &ShellServices, tab: CenterTab, kind: TerminalKind, cx: &mut App) {
    let action = match tab {
        CenterTab::Chat(agent) => Action::OpenTab(agent),
        CenterTab::Document { agent, id } => {
            let Some(document) = services.tabs.read(cx).document(id).cloned() else {
                return;
            };
            Action::OpenDocument { agent, document }
        }
        CenterTab::Terminal { agent, slot } => Action::OpenTerminal { agent, slot, kind },
    };
    ShellDispatcher::dispatch(services, action, cx);
}

/// The first group of `tree`, depth first, and the panel it shows.
fn first_group(tree: &PaneTree) -> Option<(NodeId, Option<PanelId>)> {
    let mut first = None;
    tree.root().walk(&mut |node| {
        if let (None, PaneRef::Tabs { panels, active_ix }) = (first, node.kind()) {
            first = Some((node.id(), panels.get(active_ix).copied()));
        }
    });
    first
}

pub(crate) struct TabsArea {
    area: Entity<DockArea>,
    services: ShellServices,
    /// The panel of each open tab.
    panels: HashMap<CenterTab, TabPane>,
    /// Each open tab, by its panel: what the strip reads.
    by_panel: Rc<RefCell<HashMap<PanelId, CenterTab>>>,
    /// The kind of tab saved and brought back, and what makes the tabs, as
    /// the feature registered them; none when no feature did.
    tabs: Option<(TabKindInfo, CenterTabs)>,
    /// What makes the document tabs, once a feature registered it. A document's tab is never
    /// saved to come back.
    documents: DocumentTabs,
    /// The terminal tabs, once a feature registered them: saved, and brought back with the
    /// terminal each had.
    terminals: TerminalTabs,
    /// The center's own focus, where the keyboard goes when the last tab closes.
    center_focus: FocusHandle,
    /// The active tab the area last agreed with: its group is the group last used.
    followed: Option<CenterTab>,
    /// The keyboard was in the tabs' area when a close made another tab the active one, so
    /// the next follow puts it in that tab.
    owes_focus: bool,
    /// The groups as the app last left them. A change of the area that is not in them was
    /// made by the person: a tab dropped.
    arranged: Vec<GroupTabs>,
    /// The tab the person last started to drag, until a drop settles it.
    dragged: Rc<Cell<Option<CenterTab>>>,
    /// The size the center was last painted at: the room the tabs' area has once connected,
    /// with no banner drawn above it.
    room: Rc<Cell<Option<Size<Pixels>>>>,
    /// A snapshot from the daemon has come.
    snapshot_seen: bool,
    /// The saved arrangement was put back (or there was nothing to put back): from then on
    /// each change is saved.
    restored: bool,
    /// The save waiting out its delay.
    pending_save: Option<Task<()>>,
    _layout_changed: Subscription,
}

impl TabsArea {
    /// An empty, unlocked tabs' area whose groups wear the app's strip. `center_focus` is the
    /// center's own focus.
    pub(crate) fn new(
        services: &ShellServices,
        center_focus: FocusHandle,
        tabs: Option<(TabKindInfo, &CenterTabsFactory)>,
        documents: DocumentTabs,
        terminals: TerminalTabs,
        window: &mut Window,
        cx: &mut Context<CenterPanel>,
    ) -> Self {
        let dragged = Rc::new(Cell::new(None));
        let actions = strip_actions(services, cx.weak_entity(), dragged.clone());
        let strip_services = services.clone();
        let by_panel: Rc<RefCell<HashMap<PanelId, CenterTab>>> = Rc::default();
        let read = by_panel.clone();
        let tab_of: TabOf = Rc::new(move |panel| read.borrow().get(&panel).copied());
        let area = cx.new(|cx| {
            let strip = TabStrip::reading(cx.weak_entity(), strip_services, actions, tab_of);
            DockArea::new(AREA_NAME, Some(AREA_VERSION), window, cx)
                .with_renderer(Rc::new(TabsAreaSkin::new(strip, cx)))
        });
        let layout_changed = cx.subscribe_in(&area, window, |center, _, event, window, cx| {
            if matches!(event, DockEvent::LayoutChanged) {
                let tabs = center.tabs_mut();
                tabs.settle(window, cx);
                tabs.schedule_save(cx);
            }
        });
        // Made where the agents' bar was made before the tabs were
        // registered.
        let tabs = tabs.map(|(kind, make)| (kind, make(cx)));
        Self {
            area,
            services: services.clone(),
            panels: HashMap::new(),
            by_panel,
            tabs,
            documents,
            terminals,
            center_focus,
            followed: None,
            owes_focus: false,
            arranged: Vec::new(),
            dragged,
            room: Rc::new(Cell::new(None)),
            snapshot_seen: false,
            restored: false,
            pending_save: None,
            _layout_changed: layout_changed,
        }
    }

    pub(crate) fn area(&self) -> &Entity<DockArea> {
        &self.area
    }

    /// Where the center keeps the size it was last painted at: the room the tabs' area has
    /// once no banner is drawn above it.
    pub(crate) fn room(&self) -> Rc<Cell<Option<Size<Pixels>>>> {
        self.room.clone()
    }

    /// A snapshot from the daemon has come: the saved arrangement may come back now.
    pub(crate) fn snapshot_applied(&mut self, window: &mut Window, cx: &mut Context<CenterPanel>) {
        self.snapshot_seen = true;
        self.try_restore(window, cx);
    }

    /// Puts back the arrangement saved for this runtime, once: at the first call after a
    /// snapshot from the daemon, while connected (a tab opened before cannot open). When a tab
    /// is open by then, nothing is put back. A layout that cannot be read is left alone.
    pub(crate) fn try_restore(&mut self, window: &mut Window, cx: &mut Context<CenterPanel>) {
        let connected = self.services.connection.read(cx).connection() == Connection::Connected;
        if self.restored || !self.snapshot_seen || !connected {
            return;
        }
        self.restored = true;
        let (open, saved) = {
            let tabs = self.services.tabs.read(cx);
            (!tabs.tabs().is_empty(), tabs.tab_layout())
        };
        let Some(saved) = saved.filter(|_| !open && self.panels.is_empty()) else {
            return;
        };
        // Its error is not logged: it quotes what the file holds.
        let Ok(state) = serde_json::from_value::<PanelState>(saved) else {
            tracing::warn!("ignoring a saved tab layout that cannot be read");
            return;
        };
        let Some((kind, _)) = &self.tabs else {
            return;
        };
        let node = {
            let tabs = self.services.tabs.read(cx);
            let terminals = self.terminals.borrow();
            let kinds = SavedKinds {
                chat: kind,
                terminal: terminals.as_ref().map(|(info, _)| info),
            };
            let app: &App = cx;
            prune_saved_in(kinds, &state, &|agent| tabs.agent(agent, app).is_some())
        };
        let tabs = node.as_ref().map_or(0, |node| saved_tabs(node).len());
        let left_out = saved_tab_count(&state).saturating_sub(tabs);
        let Some(node) = node else {
            tracing::info!(left_out, "no saved tab came back");
            return;
        };
        self.restore(&node, window, cx);
        let groups = group_count(&node);
        tracing::info!(groups, tabs, left_out, "restored the tab layout");
    }

    /// Makes `node` the area's arrangement in one pass: a panel for each tab, the layout (which
    /// says the tab each group shows), and an open of each tab in the model in the strips'
    /// order, so the model's list of open tabs is in the order they are drawn: the list the
    /// model picks from when it chooses a tab itself, as the neighbour it shows when the active
    /// tab closes. The first group's shown tab is then opened again, which makes it the active
    /// one and leaves its place in the model's tabs. Nothing may come between: a follow before
    /// the panels are known would close them.
    fn restore(&mut self, node: &SavedNode, window: &mut Window, cx: &mut Context<CenterPanel>) {
        let tabs = saved_tabs(node);
        let mut made = HashMap::new();
        for &(tab, terminal, kind) in &tabs {
            let Some(pane) = self.make_tab_with(tab, terminal, kind, window, cx) else {
                return;
            };
            made.insert(tab, pane.panel.clone());
            self.keep_tab(tab, pane);
        }
        let extent = self.room.get().unwrap_or_else(|| window.viewport_size());
        let mut make = |tab: CenterTab| match made.get(&tab) {
            Some(panel) => panel.clone(),
            None => unreachable!("a panel is made for every tab first"),
        };
        let layout = layout_of(node, extent, &mut make, cx);
        self.area
            .update(cx, |area, cx| area.set_center(layout, window, cx));
        for (tab, _, kind) in tabs {
            activate_as(&self.services, tab, kind, cx);
        }
        if let Some(tab) = first_shown(node) {
            activate(&self.services, tab, cx);
        }
        self.keep_arrangement(cx);
    }

    /// Saves the arrangement after the shell's delay, unless another change comes first; only
    /// once the saved one was put back.
    fn schedule_save(&mut self, cx: &mut Context<CenterPanel>) {
        if !self.restored {
            return;
        }
        // Replacing the task cancels the wait before: a debounce.
        self.pending_save = Some(cx.spawn(async move |center, cx| {
            cx.background_executor().timer(LAYOUT_SAVE_DELAY).await;
            let _ = center.update(cx, |center, cx| {
                let tabs = center.tabs_mut();
                // The wait is over: a shut-down from now on has nothing waiting to save.
                tabs.pending_save = None;
                tabs.save_layout(cx);
            });
        }));
    }

    /// Saves now a save that is waiting out its delay.
    pub(crate) fn save_pending(&mut self, cx: &mut App) {
        if self.pending_save.take().is_some() {
            self.save_layout(cx);
        }
    }

    /// Keeps the area's arrangement as this runtime's; the agents domain writes it when it
    /// changed.
    fn save_layout(&self, cx: &mut App) {
        let center = self.area.read(cx).dump(cx).center;
        match serde_json::to_value(center) {
            Ok(layout) => self
                .services
                .tabs
                .update(cx, |tabs, _| tabs.set_tab_layout(layout)),
            Err(_) => tracing::warn!("cannot save the tab layout"),
        }
    }

    /// Where the maker of document tabs is kept.
    pub(crate) fn documents(&self) -> DocumentTabs {
        Rc::clone(&self.documents)
    }

    /// Where the terminal tabs are kept.
    pub(crate) fn terminals(&self) -> TerminalTabs {
        Rc::clone(&self.terminals)
    }

    /// The panel of open tab `tab`.
    pub(crate) fn panel(&self, tab: CenterTab) -> Option<&TabPane> {
        self.panels.get(&tab)
    }

    /// Tab `tab`'s panel, made by the registered tabs: a chat's, a document's or a new
    /// terminal's; none when no feature registered them.
    fn make_tab(
        &self,
        tab: CenterTab,
        window: &mut Window,
        cx: &mut Context<CenterPanel>,
    ) -> Option<TabPane> {
        let kind = self.services.tabs.read(cx).terminal_kind(tab);
        self.make_tab_with(tab, None, kind, window, cx)
    }

    /// [`Self::make_tab`]; a terminal tab's runs `kind`, and attaches to `terminal` when it is
    /// given.
    fn make_tab_with(
        &self,
        tab: CenterTab,
        terminal: Option<TerminalId>,
        kind: TerminalKind,
        window: &mut Window,
        cx: &mut Context<CenterPanel>,
    ) -> Option<TabPane> {
        match tab {
            CenterTab::Chat(agent) => {
                let (_, tabs) = self.tabs.as_ref()?;
                Some((tabs.make)(agent, window, cx))
            }
            CenterTab::Document { agent, id } => {
                let document = self.services.tabs.read(cx).document(id)?.clone();
                let documents = self.documents.borrow();
                let make = documents.as_ref()?;
                Some(make(agent, id, document, window, cx))
            }
            CenterTab::Terminal { agent, slot } => {
                let terminals = self.terminals.borrow();
                let (_, make) = terminals.as_ref()?;
                Some(make(agent, slot, terminal, kind, window, cx))
            }
        }
    }

    /// Keeps `pane` as open tab `tab`'s.
    fn keep_tab(&mut self, tab: CenterTab, pane: TabPane) {
        self.by_panel.borrow_mut().insert(pane.id, tab);
        self.panels.insert(tab, pane);
    }

    /// Whether no tab is open.
    pub(crate) fn is_empty(&self) -> bool {
        self.panels.is_empty()
    }

    /// Makes the area agree with the model's open tabs and active agent. When the active
    /// agent's tab closed and its group now shows another tab than the model made active, that
    /// tab is opened instead, which makes it active, and the next follow finishes the work.
    pub(crate) fn follow(&mut self, window: &mut Window, cx: &mut Context<CenterPanel>) {
        let (tabs, active) = {
            let tabs = self.services.tabs.read(cx);
            (tabs.tabs().to_vec(), tabs.active_tab())
        };
        // Read before any change: the focus is judged by the frame last drawn.
        let owed = std::mem::take(&mut self.owes_focus);
        let ours = owed || self.holds_focus(window, cx);
        let (left, closed_held_keyboard) = self.close_gone(&tabs, window, cx);
        let wanted = left.and_then(|node| self.successor(node, cx));
        if let Some(wanted) = wanted.filter(|wanted| Some(*wanted) != active) {
            self.owes_focus = ours;
            self.keep_arrangement(cx);
            activate(&self.services, wanted, cx);
            return;
        }
        self.open_new(&tabs, window, cx);
        if let Some(active) = active.and_then(|agent| self.panel_id(agent)) {
            self.area
                .update(cx, |area, cx| area.select_panel(active, window, cx));
        }
        // The keyboard moves only with a change seen here: the tab that held it closed (the
        // toolkit then moves it by itself), another agent made active, or a hand-off the follow
        // before left owed. Else it stays where it is, as in a box of a group not last used
        // while the person types, when another tab closes.
        if ours && (owed || closed_held_keyboard || active != self.followed) {
            self.hand_focus(active, window, cx);
        }
        self.followed = active;
        self.keep_arrangement(cx);
        self.follow_zoom(window, cx);
        self.area.update(cx, |_, cx| cx.notify());
        let tabs: Vec<_> = self
            .panels
            .values()
            .map(|tab| tab.panel.view().entity_id())
            .collect();
        for tab in tabs {
            App::notify(cx, tab);
        }
    }

    /// Makes the area follow the tabs' zoom: zoomed on the group that shows the zoomed tab, so
    /// the other groups are not drawn, and as it was otherwise. The arrangement is never
    /// touched, so it comes back exactly.
    fn follow_zoom(&mut self, window: &mut Window, cx: &mut Context<CenterPanel>) {
        let zoomed = self.services.tabs.read(cx).zoomed();
        let panel = zoomed.and_then(|tab| self.panel_id(tab));
        let group = panel.and_then(|panel| {
            let tree = self.area.read(cx).layout(DockPlacement::Center)?;
            let mut found = None;
            tree.root().walk(&mut |node| {
                if let PaneRef::Tabs { panels, active_ix } = node.kind() {
                    if panels.get(active_ix) == Some(&panel) {
                        found = Some(node.id());
                    }
                }
            });
            found
        });
        let now = self.area.read(cx).zoomed_group();
        match group {
            Some(node) if now != Some(node) => self
                .area
                .update(cx, |area, cx| area.set_zoomed_in(node, window, cx)),
            None if self.area.read(cx).is_zoomed() => self
                .area
                .update(cx, |area, cx| area.set_zoomed_out(window, cx)),
            _ => {}
        }
    }

    /// Whether the keyboard is in the tabs' area or on the center itself.
    fn holds_focus(&self, window: &Window, cx: &App) -> bool {
        self.center_focus.is_focused(window)
            || self
                .area
                .read(cx)
                .focus_handle(cx)
                .contains_focused(window, cx)
    }

    /// The id the area knows `agent`'s panel by.
    fn panel_id(&self, agent: CenterTab) -> Option<PanelId> {
        self.panels.get(&agent).map(|tab| tab.id)
    }

    /// The open tabs in the order they are drawn: each group's strip, left to right, the groups
    /// depth first as the area nests them (left before right, top before bottom).
    pub(crate) fn tab_order(&self, cx: &App) -> Vec<CenterTab> {
        self.arrangement(cx)
            .into_iter()
            .flat_map(|group| group.tabs().to_vec())
            .collect()
    }

    /// Keeps the area's groups as they are now as the app's own, and tells the bar the agent
    /// each group shows, so each is read.
    fn keep_arrangement(&mut self, cx: &mut Context<CenterPanel>) {
        self.arranged = self.arrangement(cx);
        // A group showing a document or a terminal is not told.
        let shown: Vec<AgentId> = self
            .arranged
            .iter()
            .filter_map(GroupTabs::shown)
            .filter_map(|tab| match tab {
                CenterTab::Chat(agent) => Some(agent),
                CenterTab::Document { .. } | CenterTab::Terminal { .. } => None,
            })
            .collect();
        if let Some((_, tabs)) = &self.tabs {
            (tabs.shown)(shown, cx);
        }
    }

    /// The area's groups as they are now, each tab named by its agent.
    fn arrangement(&self, cx: &App) -> Vec<GroupTabs> {
        let agents: HashMap<PanelId, CenterTab> = self
            .panels
            .iter()
            .map(|(agent, tab)| (tab.id, *agent))
            .collect();
        let agent_of = |panel: PanelId| agents.get(&panel).copied();
        self.area
            .read(cx)
            .layout(DockPlacement::Center)
            .map(|tree| arrangement_of(tree, &agent_of))
            .unwrap_or_default()
    }

    /// Closes the tab of each agent the model no longer holds open, giving the chats domain
    /// what its box held. A group that showed a closed tab shows the nearest tab before it
    /// that stays, else its first. Returns the group the followed agent's tab was in, when
    /// that tab closed, and whether a tab it closed held the keyboard.
    fn close_gone(
        &mut self,
        tabs: &[CenterTab],
        window: &mut Window,
        cx: &mut Context<CenterPanel>,
    ) -> (Option<u64>, bool) {
        let gone: Vec<CenterTab> = self
            .panels
            .keys()
            .filter(|agent| !tabs.contains(agent))
            .copied()
            .collect();
        let before = if gone.is_empty() {
            Vec::new()
        } else {
            self.arrangement(cx)
        };
        let (mut left, mut held_keyboard) = (None, false);
        for agent in gone {
            let Some(tab) = self.panels.remove(&agent) else {
                continue;
            };
            self.by_panel.borrow_mut().remove(&tab.id);
            held_keyboard |= tab.panel.focus_handle(cx).contains_focused(window, cx);
            (tab.closing)(cx);
            let group = before.iter().find(|group| group.tabs().contains(&agent));
            if self.followed == Some(agent) {
                left = group.map(GroupTabs::node);
            }
            (tab.remove)(&self.area, window, cx);
            if let Some(group) = group.filter(|group| group.shown() == Some(agent)) {
                let still: Vec<CenterTab> = group
                    .tabs()
                    .iter()
                    .filter(|tab| tabs.contains(tab))
                    .copied()
                    .collect();
                self.show_before(group, agent, &still, window, cx);
            }
        }
        (left, held_keyboard)
    }

    /// Shows in `group`, which `left` was in, the nearest tab before `left` of those `still`
    /// there, else the first of them.
    fn show_before(
        &self,
        group: &GroupTabs,
        left: CenterTab,
        still: &[CenterTab],
        window: &mut Window,
        cx: &mut Context<CenterPanel>,
    ) {
        let shown = nearest_before(group.tabs(), left, still).or_else(|| still.first().copied());
        if let Some(shown) = shown.and_then(|agent| self.panel_id(agent)) {
            self.area
                .update(cx, |area, cx| area.select_panel(shown, window, cx));
        }
    }

    /// Moves `agent`'s tab, the tab `group` shows, into a new group to its right, which takes
    /// half the group's width. The group it left shows the tab before it, and the new group is
    /// the one last used.
    pub(crate) fn split(
        &mut self,
        agent: CenterTab,
        group: NodeId,
        window: &mut Window,
        cx: &mut Context<CenterPanel>,
    ) {
        let Some(moved) = self.panel_id(agent) else {
            return;
        };
        let ours = self.holds_focus(window, cx);
        let before = self.arrangement(cx);
        let into = InsertTarget::Split {
            node: group,
            placement: Placement::Right,
            size: None,
        };
        self.area
            .update(cx, |area, cx| area.move_panel(moved, into, window, cx));
        let source = before.iter().find(|source| source.shown() == Some(agent));
        if let Some(source) = source {
            let still: Vec<CenterTab> = source
                .tabs()
                .iter()
                .filter(|tab| **tab != agent)
                .copied()
                .collect();
            self.show_before(source, agent, &still, window, cx);
        }
        self.keep_arrangement(cx);
        self.make_active(agent, ours, window, cx);
    }

    /// Settles a change of the area the app did not make, which is a tab the person dropped:
    /// the group the tab left shows the tab before it, and the tab's agent becomes the active
    /// one, so its group is the one last used. The app's own changes are already in
    /// `arranged`, so they settle nothing.
    fn settle(&mut self, window: &mut Window, cx: &mut Context<CenterPanel>) {
        let now = self.arrangement(cx);
        if now == self.arranged {
            return;
        }
        let ours = self.holds_focus(window, cx);
        let dropped = self.dragged.take();
        let settled = dropped.and_then(|moved| settle_drop(&self.arranged, &now, moved));
        if let Some(settled) = settled {
            if let Some(shown) = settled
                .shown_in_source()
                .and_then(|agent| self.panel_id(agent))
            {
                self.area
                    .update(cx, |area, cx| area.select_panel(shown, window, cx));
            }
            self.make_active(settled.active(), ours, window, cx);
        }
        self.keep_arrangement(cx);
    }

    /// Makes `agent` the active agent, unless it is already. When the keyboard was in the tabs'
    /// area (`ours`), it goes to the active agent's tab.
    fn make_active(
        &mut self,
        tab: CenterTab,
        ours: bool,
        window: &mut Window,
        cx: &mut Context<CenterPanel>,
    ) {
        if self.services.tabs.read(cx).active_tab() != Some(tab) {
            activate(&self.services, tab, cx);
        }
        if ours {
            let active = self.services.tabs.read(cx).active_tab();
            self.hand_focus(active, window, cx);
        }
    }

    /// The agent to make active once the followed agent's tab closed in the group `node`: the
    /// tab that group shows now or, when the group closed with it, the first group's.
    fn successor(&self, node: u64, cx: &App) -> Option<CenterTab> {
        let now = self.arrangement(cx);
        now.iter()
            .find(|group| group.node() == node)
            .or(now.first())
            .and_then(GroupTabs::shown)
    }

    /// Opens a tab for each agent of `tabs` that has none, in order.
    fn open_new(&mut self, tabs: &[CenterTab], window: &mut Window, cx: &mut Context<CenterPanel>) {
        for &agent in tabs {
            if self.panels.contains_key(&agent) {
                continue;
            }
            let Some(tab) = self.make_tab(agent, window, cx) else {
                return;
            };
            self.place(&tab, window, cx);
            self.keep_tab(agent, tab);
        }
    }

    /// Puts a new tab's `panel` in the group last used, shown there; every other group keeps
    /// the tab it shows.
    fn place(&self, tab: &TabPane, window: &mut Window, cx: &mut Context<CenterPanel>) {
        let new = tab.id;
        let handle = tab.panel.clone();
        let followed = self.followed.and_then(|agent| self.panel_id(agent));
        self.area.update(cx, |area, cx| {
            let tree = area.layout(DockPlacement::Center);
            let target = tree
                .zip(followed)
                .and_then(|(tree, at)| tree.find_panel_node(at));
            let first = tree.and_then(first_group);
            // The area adds a panel to its first group, shown there.
            area.add_panel_view(handle, DockPlacement::Center, None, window, cx);
            let (Some(target), Some((first, shown))) = (target, first) else {
                return;
            };
            if target == first {
                return;
            }
            let into = InsertTarget::Tabs {
                node: target,
                ix: None,
                activate: true,
            };
            area.move_panel(new, into, window, cx);
            if let Some(shown) = shown {
                area.select_panel(shown, window, cx);
            }
        });
    }

    /// Puts the keyboard in `active`'s tab, unless it is there already, or on the center when
    /// no tab is open.
    fn hand_focus(&self, active: Option<CenterTab>, window: &mut Window, cx: &mut App) {
        match active.and_then(|agent| self.panels.get(&agent)) {
            Some(tab) => {
                let focus = tab.panel.focus_handle(cx);
                if !focus.contains_focused(window, cx) {
                    focus.focus(window, cx);
                }
            }
            None if self.panels.is_empty() => self.center_focus.focus(window, cx),
            None => {}
        }
    }
}
