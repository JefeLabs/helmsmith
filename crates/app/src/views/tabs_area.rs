//! The tabs' area: the center's own dock area, whose groups hold the open chats, one panel per
//! tab. The model keeps which tabs are open and which agent is active; the area keeps how they
//! are arranged. [`TabsArea::follow`] makes the area agree with the model after every change of
//! the agents domain: a new tab opens in the group last used, a closed shown tab gives way to
//! the tab before it in its group, and the active agent is the shown tab of the group last used.

use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::component::dock::{
    panel_handle, DockArea, DockPlacement, InsertTarget, NodeId, PaneRef, PaneTree, PanelId,
};
use gpui_kit::{App, AppContext as _, Context, Entity, FocusHandle, Focusable as _, Window};
use smithagents_core::ids::AgentId;

use crate::model::Action;
use crate::shell_state::{ShellDispatcher, ShellServices};
use crate::views::agent_bar::AgentBar;
use crate::views::center::CenterPanel;
use crate::views::chat_panel::ChatPanel;
use crate::views::tab_layout::{arrangement_of, nearest_before, GroupTabs};
use crate::views::tab_strip::{TabStrip, TabStripActions, TabsAreaSkin, WindowAction};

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

/// What the strip's buttons ask of the model: a tab's click opens its agent's tab, which shows
/// it, and its close button closes it. A split or a drag changes nothing yet.
fn strip_actions(services: &ShellServices) -> TabStripActions {
    let (open, close) = (services.clone(), services.clone());
    TabStripActions {
        select: Rc::new(move |agent, _, cx| {
            ShellDispatcher::dispatch(&open, Action::OpenTab(agent), cx);
        }),
        close: Rc::new(move |agent, _, cx| {
            ShellDispatcher::dispatch(&close, Action::CloseTab(agent), cx);
        }),
        split: Rc::new(|_, _, _, _| {}),
        toggle_agents: toggle_agents(services),
        drag_started: Rc::new(|_, _| {}),
    }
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
    /// The panel of each open tab, by its agent.
    panels: HashMap<AgentId, Entity<ChatPanel>>,
    /// The one agent bar every panel draws for its own agent.
    bar: Entity<AgentBar>,
    /// The center's own focus, where the keyboard goes when the last tab closes.
    center_focus: FocusHandle,
    /// The active agent the area last agreed with: its group is the group last used.
    followed: Option<AgentId>,
    /// The keyboard was in the tabs' area when a close made another tab the active one, so
    /// the next follow puts it in that tab.
    owes_focus: bool,
}

impl TabsArea {
    /// An empty, unlocked tabs' area whose groups wear the app's strip. `center_focus` is the
    /// center's own focus.
    pub(crate) fn new(
        services: &ShellServices,
        center_focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<CenterPanel>,
    ) -> Self {
        let actions = strip_actions(services);
        let strip_services = services.clone();
        let area = cx.new(|cx| {
            let strip = TabStrip::new(cx.weak_entity(), strip_services, actions);
            DockArea::new(AREA_NAME, Some(AREA_VERSION), window, cx)
                .with_renderer(Rc::new(TabsAreaSkin::new(strip, cx)))
        });
        let bar = cx.new(|cx| AgentBar::new(services.clone(), cx));
        Self {
            area,
            panels: HashMap::new(),
            bar,
            center_focus,
            followed: None,
            owes_focus: false,
        }
    }

    pub(crate) fn area(&self) -> &Entity<DockArea> {
        &self.area
    }

    /// The panel of `agent`'s open tab.
    pub(crate) fn panel(&self, agent: AgentId) -> Option<&Entity<ChatPanel>> {
        self.panels.get(&agent)
    }

    /// Whether no tab is open.
    pub(crate) fn is_empty(&self) -> bool {
        self.panels.is_empty()
    }

    /// Makes the area agree with the model's open tabs and active agent. When the active
    /// agent's tab closed and its group now shows another tab than the model made active, that
    /// tab is opened instead, which makes it active, and the next follow finishes the work.
    pub(crate) fn follow(
        &mut self,
        services: &ShellServices,
        window: &mut Window,
        cx: &mut Context<CenterPanel>,
    ) {
        let (tabs, active) = {
            let agents = services.agents.read(cx);
            (agents.tabs().to_vec(), agents.active_agent())
        };
        // Read before any change: the focus is judged by the frame last drawn.
        let ours = std::mem::take(&mut self.owes_focus) || self.holds_focus(window, cx);
        let left = self.close_gone(services, &tabs, window, cx);
        let wanted = left.and_then(|node| self.successor(node, cx));
        if let Some(wanted) = wanted.filter(|wanted| Some(*wanted) != active) {
            self.owes_focus = ours;
            ShellDispatcher::dispatch(services, Action::OpenTab(wanted), cx);
            return;
        }
        self.open_new(services, &tabs, window, cx);
        if let Some(active) = active.and_then(|agent| self.panel_id(agent)) {
            self.area
                .update(cx, |area, cx| area.select_panel(active, window, cx));
        }
        if ours {
            self.hand_focus(active, window, cx);
        }
        self.followed = active;
        self.area.update(cx, |_, cx| cx.notify());
        for panel in self.panels.values() {
            panel.update(cx, |_, cx| cx.notify());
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
    fn panel_id(&self, agent: AgentId) -> Option<PanelId> {
        self.panels
            .get(&agent)
            .map(|panel| PanelId::from(panel.entity_id()))
    }

    /// The area's groups as they are now, each tab named by its agent.
    fn arrangement(&self, cx: &App) -> Vec<GroupTabs> {
        let agents: HashMap<PanelId, AgentId> = self
            .panels
            .iter()
            .map(|(agent, panel)| (PanelId::from(panel.entity_id()), *agent))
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
    /// that tab closed.
    fn close_gone(
        &mut self,
        services: &ShellServices,
        tabs: &[AgentId],
        window: &mut Window,
        cx: &mut Context<CenterPanel>,
    ) -> Option<u64> {
        let gone: Vec<AgentId> = self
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
        let mut left = None;
        for agent in gone {
            let Some(panel) = self.panels.remove(&agent) else {
                continue;
            };
            let text = panel.read(cx).composer_text(cx);
            services
                .chats
                .update(cx, |chats, cx| chats.close_tab(agent, text, cx));
            let group = before.iter().find(|group| group.tabs.contains(&agent));
            if self.followed == Some(agent) {
                left = group.map(|group| group.node);
            }
            self.area
                .update(cx, |area, cx| area.remove_panel(panel, window, cx));
            if let Some(group) = group.filter(|group| group.shown == Some(agent)) {
                self.show_before(group, agent, tabs, window, cx);
            }
        }
        left
    }

    /// Shows in `group` the nearest tab before `left` that is still open, else the group's
    /// first one still open.
    fn show_before(
        &self,
        group: &GroupTabs,
        left: AgentId,
        tabs: &[AgentId],
        window: &mut Window,
        cx: &mut Context<CenterPanel>,
    ) {
        let still: Vec<AgentId> = group
            .tabs
            .iter()
            .filter(|tab| tabs.contains(tab))
            .copied()
            .collect();
        let shown = nearest_before(&group.tabs, left, &still).or_else(|| still.first().copied());
        if let Some(shown) = shown.and_then(|agent| self.panel_id(agent)) {
            self.area
                .update(cx, |area, cx| area.select_panel(shown, window, cx));
        }
    }

    /// The agent to make active once the followed agent's tab closed in the group `node`: the
    /// tab that group shows now or, when the group closed with it, the first group's.
    fn successor(&self, node: u64, cx: &App) -> Option<AgentId> {
        let now = self.arrangement(cx);
        now.iter()
            .find(|group| group.node == node)
            .or(now.first())
            .and_then(|group| group.shown)
    }

    /// Opens a tab for each agent of `tabs` that has none, in order.
    fn open_new(
        &mut self,
        services: &ShellServices,
        tabs: &[AgentId],
        window: &mut Window,
        cx: &mut Context<CenterPanel>,
    ) {
        for &agent in tabs {
            if self.panels.contains_key(&agent) {
                continue;
            }
            let (services, bar) = (services.clone(), self.bar.clone());
            let panel = cx.new(|cx| ChatPanel::new(agent, services, bar, window, cx));
            self.place(&panel, window, cx);
            self.panels.insert(agent, panel);
        }
    }

    /// Puts a new tab's `panel` in the group last used, shown there; every other group keeps
    /// the tab it shows.
    fn place(&self, panel: &Entity<ChatPanel>, window: &mut Window, cx: &mut Context<CenterPanel>) {
        let new = PanelId::from(panel.entity_id());
        let handle = panel_handle(panel.clone());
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
    fn hand_focus(&self, active: Option<AgentId>, window: &mut Window, cx: &mut App) {
        match active.and_then(|agent| self.panels.get(&agent)) {
            Some(panel) => {
                let focus = panel.read(cx).focus_handle(cx);
                if !focus.contains_focused(window, cx) {
                    focus.focus(window, cx);
                }
            }
            None if self.panels.is_empty() => self.center_focus.focus(window, cx),
            None => {}
        }
    }
}
